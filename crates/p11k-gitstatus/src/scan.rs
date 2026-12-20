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
use crate::index::{
    Caps, Dir, IndexEntry, IndexTree, Tracked, cmp_name, disk_stat_of, is_racy, mode_matches,
    stat_matches,
};
use crate::options::QueryOptions;
use crate::sys::{self, DiskStat};

/// Result of confirming one candidate's content against its index blob. The cache key is the
/// worktree-relative path; the value is valid only while both the index object id and the
/// on-disk stat are unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Verified {
    pub(crate) oid: Oid,
    pub(crate) disk: DiskStat,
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
    let max_unstaged = input.options.max_num_unstaged;
    let max_untracked = input.options.max_num_untracked;
    for dir in dirs.iter_mut() {
        if (input.cancel)() {
            return Err(Error::Cancelled);
        }
        if input.scan_tracked && !cap_remaining(out.unstaged, max_unstaged) {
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
    for &ti in &dir.files {
        if (input.cancel)() {
            return Err(Error::Cancelled);
        }
        if cap_remaining(out.unstaged, input.options.max_num_unstaged) {
            break;
        }
        let tracked = &input.tracked[ti];
        let Some(ei) = tracked.entry else {
            continue;
        };
        let entry = &input.entries[ei];
        if entry.is_gitlink() || entry.is_skip_worktree() || entry.is_assume_unchanged() {
            continue;
        }
        let stat = match sys::stat_at(root, &entry.path) {
            Ok(st) => st,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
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
        // A mode-only change (for example chmod +x) is dirty even when the blob content is
        // unchanged; the content hash alone would call it clean.
        let mode_dirty = !mode_matches(entry, &disk, &input.caps);
        let mut candidate = !stat_matches(entry, &disk, &input.caps);
        if !candidate && is_racy(entry, input.index_mtime) {
            candidate = true;
        }
        if !candidate {
            continue;
        }
        let content_dirty = verify_candidate(repo, input, entry, &disk, out)?;
        if mode_dirty || content_dirty {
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
    if let Some(cached) = input.verified.get(rel)
        && cached.oid == entry.oid
        && cached.disk == *disk
    {
        return Ok(cached.dirty);
    }
    let hash = if entry.is_symlink() && input.caps.has_symlinks {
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
    let stamp = if dir.depth == 0 {
        sys::stat_root(root)
    } else {
        sys::stat_at(root, &dir.path_nul).map(|st| sys::dir_stamp(&st))
    };
    let Ok(stamp) = stamp else {
        dir.stamp = None;
        dir.untracked.clear();
        dir.untracked_ready = false;
        return Ok(());
    };
    if !(dir.untracked_ready && dir.stamp == Some(stamp)) {
        dir.untracked.clear();
        dir.stamp = Some(stamp);
        dir.untracked_ready = true;
        let listed = list_dir(input, dir)?;
        let mut fi = 0usize;
        let mut si = 0usize;
        for (name, is_dir) in listed {
            while fi < dir.files.len()
                && cmp_name(
                    &input.tracked[dir.files[fi]].name,
                    &name,
                    input.caps.case_sensitive,
                ) == std::cmp::Ordering::Less
            {
                fi += 1;
            }
            if fi < dir.files.len()
                && cmp_name(
                    &input.tracked[dir.files[fi]].name,
                    &name,
                    input.caps.case_sensitive,
                ) == std::cmp::Ordering::Equal
            {
                fi += 1;
                continue;
            }
            while si < dir.subdirs.len()
                && cmp_name(&dir.subdirs[si], &name, input.caps.case_sensitive)
                    == std::cmp::Ordering::Less
            {
                si += 1;
            }
            if si < dir.subdirs.len()
                && cmp_name(&dir.subdirs[si], &name, input.caps.case_sensitive)
                    == std::cmp::Ordering::Equal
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
            if is_ignored(repo, &rel) {
                continue;
            }
            if is_dir {
                rel.push(b'/');
            }
            dir.untracked.push(rel);
        }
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
        } else if !is_ignored(repo, &candidate) {
            out.untracked += 1;
        }
    }
    Ok(())
}

/// Read and sort the direct entries of one directory. `.git` is skipped at the worktree root;
/// symlinks are not followed and are treated as files.
fn list_dir(input: &ShardInput<'_>, dir: &Dir) -> Result<Vec<(Vec<u8>, bool)>> {
    let abs = dir.abs_path(input.workdir);
    let read = match std::fs::read_dir(&abs) {
        Ok(read) => read,
        Err(e) => {
            log::warn!("cannot read directory {}: {e}", abs.display());
            return Ok(Vec::new());
        }
    };
    let mut entries: Vec<(Vec<u8>, bool)> = Vec::new();
    for entry in read {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                log::warn!("cannot read entry in {}: {e}", abs.display());
                continue;
            }
        };
        let name = entry.file_name();
        let name_bytes = name.as_bytes().to_vec();
        if dir.depth == 0 && name_bytes == b".git" {
            continue;
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        entries.push((name_bytes, is_dir));
    }
    entries.sort_by(|a, b| cmp_name(&a.0, &b.0, input.caps.case_sensitive));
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

fn has_git_dir(abs: &Path) -> bool {
    std::fs::symlink_metadata(abs.join(".git")).is_ok()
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
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        children.push((name.as_bytes().to_vec(), is_dir));
    }
    children.sort_by(|a, b| cmp_name(&a.0, &b.0, input.caps.case_sensitive));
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
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        children.push((name.as_bytes().to_vec(), is_dir));
    }
    children.sort_by(|a, b| cmp_name(&a.0, &b.0, input.caps.case_sensitive));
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
