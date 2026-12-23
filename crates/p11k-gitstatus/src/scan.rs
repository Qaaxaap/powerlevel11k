//! Worktree scan: tracked-file stat and content confirmation, plus untracked/ignored traversal.
//!
//! The scan runs in shards, one scoped thread per shard, and only looks at the index tree and the
//! filesystem. libgit2 is used per worker for ignore matching and filtered content hashing; the
//! status API is not used. Untracked directories are cached by their mtime/identity in the
//! directory node; ignored directories are pruned before descending.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use git2::{Oid, Repository};

use crate::error::{Error, Result};
use crate::index::PathAttrStamp;
use crate::index::{
    Caps, Dir, IndexEntry, IndexTree, Tracked, cmp_name, disk_stat_of, is_racy, mode_matches,
    stat_matches,
};
use crate::options::QueryOptions;
use crate::sys::{self, DiskStat};

/// Result of confirming one candidate's content against its index blob. The cache key is the
/// worktree-relative path; the value is valid only while both the index object id and the
/// on-disk stat are unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Verified {
    pub(crate) oid: Oid,
    pub(crate) disk: DiskStat,
    /// Worktree `.gitattributes` files along this path when the verdict was computed. Editing an
    /// untracked nested attributes file changes this stamp and forces a new hash.
    pub(crate) attrs: PathAttrStamp,
    pub(crate) dirty: bool,
}

pub(crate) struct ScanOutcome {
    pub(crate) unstaged: usize,
    pub(crate) unstaged_deleted: usize,
    pub(crate) untracked: usize,
    pub(crate) verified: Vec<(Vec<u8>, Verified)>,
}

struct ShardInput<'a> {
    workdir: &'a Path,
    gitdir: &'a Path,
    tracked: &'a [Tracked],
    entries: &'a [IndexEntry],
    index_mtime: Option<(i64, i64)>,
    caps: Caps,
    options: &'a QueryOptions,
    scan_tracked: bool,
    include_untracked: bool,
    verified: &'a HashMap<Vec<u8>, Verified>,
    cancel: &'a (dyn Fn() -> bool + Sync),
}

struct ShardOutcome {
    unstaged: usize,
    unstaged_deleted: usize,
    untracked: usize,
    verified: Vec<(Vec<u8>, Verified)>,
}

fn cap_remaining(count: usize, max: i64) -> bool {
    max >= 0 && count >= max as usize
}

/// Scan the worktree and return the uncapped-per-shard counts; the caller applies the global
/// caps. Each shard stops counting when it reaches the cap, which preserves the capped total: if
/// the total is below the cap every shard scanned everything, and if it is at least the cap the
/// aggregate reaches the cap.
#[allow(clippy::too_many_arguments)] // A scan request is a flat bundle of borrowed context.
pub(crate) fn scan_worktree(
    tree: &mut IndexTree,
    workdir: &Path,
    gitdir: &Path,
    caps: Caps,
    options: &QueryOptions,
    scan_tracked: bool,
    include_untracked: bool,
    verified: &HashMap<Vec<u8>, Verified>,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<ScanOutcome> {
    let ranges = tree.shard_ranges(options.threads());
    if ranges.is_empty() {
        return Ok(ScanOutcome {
            unstaged: 0,
            unstaged_deleted: 0,
            untracked: 0,
            verified: Vec::new(),
        });
    }
    let IndexTree {
        tracked,
        entries,
        dirs,
        index_mtime,
        ..
    } = tree;
    let input = ShardInput {
        workdir,
        gitdir,
        tracked,
        entries,
        index_mtime: *index_mtime,
        caps,
        options,
        scan_tracked,
        include_untracked,
        verified,
        cancel,
    };
    let mut shards: Vec<&mut [Dir]> = Vec::with_capacity(ranges.len());
    {
        let mut rest: &mut [Dir] = dirs;
        let mut cursor = 0usize;
        for (start, end) in &ranges {
            debug_assert_eq!(cursor, *start);
            let (head, tail) = rest.split_at_mut(end - start);
            shards.push(head);
            rest = tail;
            cursor = *end;
        }
        debug_assert!(rest.is_empty());
    }
    let outcomes: Vec<Result<ShardOutcome>> = if shards.len() == 1 {
        let shard = shards.pop().expect("one shard");
        vec![scan_shard(shard, &input)]
    } else {
        let input = &input;
        std::thread::scope(|scope| {
            let handles: Vec<_> = shards
                .into_iter()
                .map(|shard| scope.spawn(move || scan_shard(shard, input)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or(Err(Error::WorkerPanic)))
                .collect()
        })
    };
    let mut out = ScanOutcome {
        unstaged: 0,
        unstaged_deleted: 0,
        untracked: 0,
        verified: Vec::new(),
    };
    for outcome in outcomes {
        let outcome = outcome?;
        out.unstaged += outcome.unstaged;
        out.unstaged_deleted += outcome.unstaged_deleted;
        out.untracked += outcome.untracked;
        out.verified.extend(outcome.verified);
    }
    Ok(out)
}

fn open_repo(gitdir: &Path) -> Result<Repository> {
    Repository::open(gitdir).map_err(Error::Git)
}

fn scan_shard(dirs: &mut [Dir], input: &ShardInput<'_>) -> Result<ShardOutcome> {
    let root = sys::open_root(input.workdir).map_err(|e| Error::io(input.workdir, e))?;
    // Each shard has its own handle. When GIT_DIR/GIT_WORK_TREE overrides the work tree, the
    // handle must point at that work tree for content hashes and attribute lookup to agree with
    // the files the shard stats.
    let mut repo = open_repo(input.gitdir)?;
    if repo.workdir() != Some(input.workdir) {
        repo.set_workdir(input.workdir, false).map_err(Error::Git)?;
    }
    let mut out = ShardOutcome {
        unstaged: 0,
        unstaged_deleted: 0,
        untracked: 0,
        verified: Vec::new(),
    };
    let max_untracked = input.options.max_num_untracked;
    for dir in dirs.iter_mut() {
        if (input.cancel)() {
            return Err(Error::Cancelled);
        }
        // Tracked entries are scanned in full even when max_num_unstaged caps the reported
        // count: `unstaged_deleted` must not depend on how shards were split across threads.
        if input.scan_tracked {
            scan_tracked_dir(&root, &repo, input, dir, &mut out)?;
        }
        if input.include_untracked && !cap_remaining(out.untracked, max_untracked) {
            scan_untracked_dir(&root, &repo, input, dir, &mut out)?;
        }
    }
    Ok(out)
}

fn scan_tracked_dir(
    root: &std::os::fd::OwnedFd,
    repo: &Repository,
    input: &ShardInput<'_>,
    dir: &Dir,
    out: &mut ShardOutcome,
) -> Result<()> {
    // A tracked directory replaced by a symlink (or a file) must never be traversed through:
    // every path below it is missing from the worktree, and following the link could stat or
    // hash files outside the repository. Count the tracked entries as deletions and stop.
    if dir.depth > 0 && !sys::is_real_dir(root, dir.rel()) {
        for &ti in &dir.files {
            let tracked = &input.tracked[ti];
            let Some(ei) = tracked.entry else {
                continue;
            };
            let entry = &input.entries[ei];
            if entry.is_skip_worktree() || entry.is_assume_unchanged() {
                continue;
            }
            // A missing parent directory deletes every tracked entry below it, including a
            // gitlink (initialized, custom-named or uninitialized).
            out.unstaged += 1;
            out.unstaged_deleted += 1;
        }
        return Ok(());
    }
    for &ti in &dir.files {
        if (input.cancel)() {
            return Err(Error::Cancelled);
        }
        let tracked = &input.tracked[ti];
        let Some(ei) = tracked.entry else {
            continue;
        };
        let entry = &input.entries[ei];
        if entry.is_skip_worktree() || entry.is_assume_unchanged() {
            continue;
        }
        if entry.is_gitlink() {
            let rel = &entry.path[..entry.path.len() - 1];
            let cap_reached = cap_remaining(out.unstaged, input.options.max_num_unstaged);
            match sys::stat_at(root, &entry.path) {
                Ok(st) if st.st_mode & 0o170000 == 0o040000 => {
                    // Compare the submodule's HEAD with the gitlink oid. Dirty files inside the
                    // submodule are ignored (p10k/gitstatusd GIT_SUBMODULE_IGNORE_DIRTY); a new
                    // commit is an unstaged gitlink change. An uninitialized submodule has no
                    // repository to open and is not reported.
                    if !cap_reached {
                        let submodule = input.workdir.join(OsStr::from_bytes(rel));
                        if let Ok(sub) = Repository::open(&submodule)
                            && let Ok(head) = sub.head()
                            && let Ok(commit) = head.peel_to_commit()
                            && commit.id() != entry.oid
                        {
                            out.unstaged += 1;
                        }
                    }
                }
                Ok(_) => {
                    // A directory replaced by a file or symlink is a typechange.
                    if !cap_reached {
                        out.unstaged += 1;
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    // A missing gitlink path is a deleted submodule, including a custom module
                    // name (not under `.git/modules/<path>`) or a removed uninitialized empty
                    // directory. An uninitialized clone keeps its empty directory, so opening
                    // the submodule fails above and reports nothing.
                    // Deleted entries always count toward the raw deleted sub-count, even
                    // after the reported unstaged total reached its cap.
                    out.unstaged += 1;
                    out.unstaged_deleted += 1;
                }
                Err(_) => {
                    if !cap_reached {
                        out.unstaged += 1;
                    }
                }
            }
            continue;
        }
        let stat = match sys::stat_at(root, &entry.path) {
            Ok(st) => st,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                out.unstaged += 1;
                out.unstaged_deleted += 1;
                continue;
            }
            Err(e) => {
                log::debug!(
                    "stat failed for {}: {e}; treating it as modified",
                    display_path(&entry.path)
                );
                out.unstaged += 1;
                continue;
            }
        };
        let disk = disk_stat_of(&stat);
        // Once the reported unstaged total reached its cap, non-deleted entries cannot change
        // the capped total or the deleted sub-count; only stat'ing is still needed to count raw
        // deletions. This keeps `max_num_unstaged=1` from hashing every dirty file.
        let cap_reached = cap_remaining(out.unstaged, input.options.max_num_unstaged);
        // A tracked path replaced by a FIFO, socket or device is a typechange; gitstatusd counts
        // it as an unstaged deletion as well. Checking the type before hashing also prevents
        // `git_repository_hashfile` from blocking in `open` on a FIFO. The raw deleted sub-count
        // is unconditional so it cannot depend on which shard reached the unstaged cap first;
        // this check precedes intent-to-add because an ITA path replaced by a FIFO is the same
        // typechange.
        let disk_kind = stat.st_mode & 0o170000;
        if disk_kind != 0o100000 && disk_kind != 0o120000 && disk_kind != 0o040000 {
            if !cap_reached {
                out.unstaged += 1;
            }
            out.unstaged_deleted += 1;
            continue;
        }
        // An intent-to-add entry is never staged; its worktree content is always an unstaged
        // addition, even when the file is empty and its hash equals the empty blob in the index.
        if entry.is_intent_to_add() {
            if !cap_reached {
                out.unstaged += 1;
            }
            continue;
        }
        // A mode or type change is dirty even when the blob content would match. Do not hash in
        // that case: a tracked path replaced by a FIFO would block `git_repository_hashfile` in
        // `open`, and a typechange never has a meaningful content verdict.
        if !mode_matches(entry, &disk, &input.caps) {
            if !cap_reached {
                out.unstaged += 1;
            }
            continue;
        }
        if cap_reached {
            continue;
        }
        let mut candidate = !stat_matches(entry, &disk, &input.caps);
        if !candidate && is_racy(entry, input.index_mtime) {
            candidate = true;
        }
        if !candidate {
            continue;
        }
        let content_dirty = verify_candidate(repo, input, entry, &disk, out)?;
        if content_dirty {
            out.unstaged += 1;
        }
    }
    Ok(())
}

/// Confirm a stat candidate by comparing the filtered content hash with the index object id.
/// The result is cached under the path and reused while both the index oid and the on-disk stat
/// are unchanged.
fn verify_candidate(
    repo: &Repository,
    input: &ShardInput<'_>,
    entry: &IndexEntry,
    disk: &DiskStat,
    out: &mut ShardOutcome,
) -> Result<bool> {
    let rel = &entry.path[..entry.path.len() - 1];
    let attrs = crate::git::path_attr_stamp(input.workdir, rel);
    if let Some(cached) = input.verified.get(rel)
        && cached.oid == entry.oid
        && cached.disk == *disk
        && cached.attrs == attrs
    {
        return Ok(cached.dirty);
    }
    // Compare a real symlink by its link target even under core.symlinks=false: git accepts the
    // link in the worktree, and only a changed target makes it dirty. A regular file is hashed
    // through the checked-out content instead.
    let hash = if disk.mode & 0o170000 == 0o120000 {
        sys::hash_symlink(repo, input.workdir, rel)
    } else {
        sys::hash_worktree_file(repo, rel)
    };
    match hash {
        Ok(oid) => {
            let dirty = oid != entry.oid;
            out.verified.push((
                rel.to_vec(),
                Verified {
                    oid: entry.oid,
                    disk: *disk,
                    attrs,
                    dirty,
                },
            ));
            Ok(dirty)
        }
        Err(error) => {
            log::warn!(
                "content hash failed for {}: {error}; reporting it as modified",
                display_path(&entry.path)
            );
            Ok(true)
        }
    }
}

fn scan_untracked_dir(
    root: &std::os::fd::OwnedFd,
    repo: &Repository,
    input: &ShardInput<'_>,
    dir: &mut Dir,
    out: &mut ShardOutcome,
) -> Result<()> {
    // Do not list a tracked directory that was replaced by a symlink or file; its contents are
    // not part of the worktree and may point outside it.
    if dir.depth > 0 && !sys::is_real_dir(root, dir.rel()) {
        dir.stamp = None;
        dir.untracked_all.clear();
        dir.untracked.clear();
        dir.ignore_stamp = None;
        dir.untracked_ready = false;
        return Ok(());
    }
    let stamp = if dir.depth == 0 {
        sys::stat_root(root)
    } else {
        sys::stat_at(root, &dir.path_nul).map(|st| sys::dir_stamp(&st))
    };
    let Ok(stamp) = stamp else {
        dir.stamp = None;
        dir.untracked_all.clear();
        dir.untracked.clear();
        dir.ignore_stamp = None;
        dir.untracked_ready = false;
        return Ok(());
    };
    if dir.stamp != Some(stamp) {
        dir.untracked_all.clear();
        dir.untracked.clear();
        dir.ignore_stamp = None;
        dir.stamp = Some(stamp);
        dir.untracked_ready = false;
        let listed = match list_dir(input, dir) {
            Ok(listed) => listed,
            Err(error) => {
                // A failed readdir must not be cached as an empty directory. Clearing the stamp
                // makes the next query retry; the mode/ctime in DirStamp also notices chmod.
                log::warn!(
                    "cannot read directory {}: {error}",
                    dir.abs_path(input.workdir).display()
                );
                dir.stamp = None;
                dir.untracked_all.clear();
                dir.untracked.clear();
                return Ok(());
            }
        };
        let mut fi = 0usize;
        let mut si = 0usize;
        for (name, is_dir) in listed {
            while fi < dir.files.len()
                && cmp_name(
                    &input.tracked[dir.files[fi]].name,
                    &name,
                    input.caps.case_sensitive,
                    input.caps.precompose_unicode,
                ) == std::cmp::Ordering::Less
            {
                fi += 1;
            }
            if fi < dir.files.len()
                && cmp_name(
                    &input.tracked[dir.files[fi]].name,
                    &name,
                    input.caps.case_sensitive,
                    input.caps.precompose_unicode,
                ) == std::cmp::Ordering::Equal
            {
                fi += 1;
                continue;
            }
            while si < dir.subdirs.len()
                && cmp_name(
                    &dir.subdirs[si],
                    &name,
                    input.caps.case_sensitive,
                    input.caps.precompose_unicode,
                ) == std::cmp::Ordering::Less
            {
                si += 1;
            }
            if si < dir.subdirs.len()
                && cmp_name(
                    &dir.subdirs[si],
                    &name,
                    input.caps.case_sensitive,
                    input.caps.precompose_unicode,
                ) == std::cmp::Ordering::Equal
            {
                si += 1;
                continue;
            }
            if dir.depth == 0 && name == b".git" {
                continue;
            }
            let mut rel = dir.rel().to_vec();
            if !rel.is_empty() {
                rel.push(b'/');
            }
            rel.extend_from_slice(&name);
            if is_dir {
                rel.push(b'/');
            }
            // Keep ignored names too. Whether a name is ignored depends on worktree `.gitignore`
            // files that can be edited in place without changing this directory's mtime.
            dir.untracked_all.push(rel);
        }
    }
    // Re-filter only when an ignore rule on this directory's ancestor chain changed. The readdir
    // cache stays valid across in-place `.gitignore` edits, while the warm common case (no
    // ignore-rule changes) skips is_ignored for every cached name.
    let ignore_stamp = crate::git::path_ignore_stamp(input.workdir, dir.rel());
    if !dir.untracked_ready || dir.ignore_stamp.as_ref() != Some(&ignore_stamp) {
        dir.untracked.clear();
        for candidate in &dir.untracked_all {
            if !is_ignored(repo, candidate) {
                dir.untracked.push(candidate.clone());
            }
        }
        dir.ignore_stamp = Some(ignore_stamp);
        dir.untracked_ready = true;
    }
    let candidates = dir.untracked.clone();
    for candidate in candidates {
        if (input.cancel)() {
            return Err(Error::Cancelled);
        }
        if cap_remaining(out.untracked, input.options.max_num_untracked) {
            break;
        }
        if candidate.last() == Some(&b'/') {
            let rel = &candidate[..candidate.len() - 1];
            count_untracked_dir(repo, input, rel, &mut out.untracked)?;
        } else {
            out.untracked += 1;
        }
    }
    Ok(())
}

/// Read and sort the direct entries of one directory. `.git` is skipped at the worktree root;
/// symlinks are not followed and are treated as files.
fn list_dir(input: &ShardInput<'_>, dir: &Dir) -> Result<Vec<(Vec<u8>, bool)>> {
    let abs = dir.abs_path(input.workdir);
    let read = std::fs::read_dir(&abs).map_err(|error| Error::io(&abs, error))?;
    let mut entries: Vec<(Vec<u8>, bool)> = Vec::new();
    for entry in read {
        let entry = entry.map_err(|error| Error::io(&abs, error))?;
        let name = entry.file_name();
        let name_bytes = name.as_bytes().to_vec();
        if dir.depth == 0 && name_bytes == b".git" {
            continue;
        }
        let file_type = entry.file_type().ok();
        let is_dir = file_type.is_some_and(|t| t.is_dir());
        // FIFOs, sockets and devices are neither tracked files nor untracked content for git.
        let reportable = is_dir || file_type.is_some_and(|t| t.is_file() || t.is_symlink());
        if reportable {
            entries.push((name_bytes, is_dir));
        }
    }
    entries.sort_by(|a, b| {
        cmp_name(
            &a.0,
            &b.0,
            input.caps.case_sensitive,
            input.caps.precompose_unicode,
        )
    });
    Ok(entries)
}

fn is_ignored(repo: &Repository, rel: &[u8]) -> bool {
    match repo.status_should_ignore(Path::new(OsStr::from_bytes(rel))) {
        Ok(ignored) => ignored,
        Err(error) => {
            log::warn!("ignore check failed for {}: {error}", display_path(rel));
            false
        }
    }
}

/// Whether `abs` is a real nested repository. An empty or invalid `.git` directory is not: git
/// and gitstatusd skip such a directory when looking for untracked content, so it must not be
/// counted as a nested repository.
fn has_git_dir(abs: &Path) -> bool {
    if std::fs::symlink_metadata(abs.join(".git")).is_err() {
        return false;
    }
    Repository::open(abs).is_ok()
}

/// Count the entries of an untracked directory. Folded mode (`recurse=false`) counts the
/// directory once if it has any unignored content; recursive mode counts every unignored file
/// and nested repository.
fn count_untracked_dir(
    repo: &Repository,
    input: &ShardInput<'_>,
    rel: &[u8],
    count: &mut usize,
) -> Result<()> {
    if (input.cancel)() {
        return Err(Error::Cancelled);
    }
    let abs = input.workdir.join(OsStr::from_bytes(rel));
    if has_git_dir(&abs) {
        *count += 1;
        return Ok(());
    }
    let read = match std::fs::read_dir(&abs) {
        Ok(read) => read,
        Err(e) => {
            log::warn!("cannot read untracked directory {}: {e}", abs.display());
            return Ok(());
        }
    };
    let recurse = input.options.recurse_untracked_dirs;
    let mut children: Vec<(Vec<u8>, bool)> = Vec::new();
    for entry in read {
        if (input.cancel)() {
            return Err(Error::Cancelled);
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                log::warn!("cannot read entry in {}: {e}", abs.display());
                continue;
            }
        };
        let name = entry.file_name();
        if name.as_bytes() == b".git" {
            continue;
        }
        let file_type = entry.file_type().ok();
        let is_dir = file_type.is_some_and(|t| t.is_dir());
        let reportable = is_dir || file_type.is_some_and(|t| t.is_file() || t.is_symlink());
        if reportable {
            children.push((name.as_bytes().to_vec(), is_dir));
        }
    }
    children.sort_by(|a, b| {
        cmp_name(
            &a.0,
            &b.0,
            input.caps.case_sensitive,
            input.caps.precompose_unicode,
        )
    });
    for (name, is_dir) in children {
        if (input.cancel)() {
            return Err(Error::Cancelled);
        }
        let mut child = rel.to_vec();
        child.push(b'/');
        child.extend_from_slice(&name);
        if is_ignored(repo, &child) {
            continue;
        }
        if is_dir {
            let child_abs = input.workdir.join(OsStr::from_bytes(&child));
            if has_git_dir(&child_abs) {
                *count += 1;
                if !recurse || cap_remaining(*count, input.options.max_num_untracked) {
                    return Ok(());
                }
                continue;
            }
            if recurse {
                count_untracked_dir(repo, input, &child, count)?;
                if cap_remaining(*count, input.options.max_num_untracked) {
                    return Ok(());
                }
            } else if dir_has_unignored_content(repo, input, &child)? {
                *count += 1;
                return Ok(());
            }
        } else {
            *count += 1;
            if !recurse || cap_remaining(*count, input.options.max_num_untracked) {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// Whether an untracked directory contains any unignored file or nested repository. Used by
/// folded untracked-directory counting; ignored directories are pruned before recursion.
fn dir_has_unignored_content(
    repo: &Repository,
    input: &ShardInput<'_>,
    rel: &[u8],
) -> Result<bool> {
    if (input.cancel)() {
        return Err(Error::Cancelled);
    }
    let abs = input.workdir.join(OsStr::from_bytes(rel));
    if has_git_dir(&abs) {
        return Ok(true);
    }
    let read = match std::fs::read_dir(&abs) {
        Ok(read) => read,
        Err(e) => {
            log::warn!("cannot read untracked directory {}: {e}", abs.display());
            return Ok(false);
        }
    };
    let mut children: Vec<(Vec<u8>, bool)> = Vec::new();
    for entry in read {
        if (input.cancel)() {
            return Err(Error::Cancelled);
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                log::warn!("cannot read entry in {}: {e}", abs.display());
                continue;
            }
        };
        let name = entry.file_name();
        if name.as_bytes() == b".git" {
            continue;
        }
        let file_type = entry.file_type().ok();
        let is_dir = file_type.is_some_and(|t| t.is_dir());
        let reportable = is_dir || file_type.is_some_and(|t| t.is_file() || t.is_symlink());
        if reportable {
            children.push((name.as_bytes().to_vec(), is_dir));
        }
    }
    children.sort_by(|a, b| {
        cmp_name(
            &a.0,
            &b.0,
            input.caps.case_sensitive,
            input.caps.precompose_unicode,
        )
    });
    for (name, is_dir) in children {
        let mut child = rel.to_vec();
        child.push(b'/');
        child.extend_from_slice(&name);
        if is_ignored(repo, &child) {
            continue;
        }
        if !is_dir {
            return Ok(true);
        }
        let child_abs = input.workdir.join(OsStr::from_bytes(&child));
        if has_git_dir(&child_abs) || dir_has_unignored_content(repo, input, &child)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn display_path(path: &[u8]) -> String {
    let path = path.strip_suffix(&[0]).unwrap_or(path);
    String::from_utf8_lossy(path).into_owned()
}
