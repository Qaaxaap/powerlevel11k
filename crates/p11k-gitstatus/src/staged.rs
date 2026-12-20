//! Staged and conflicted counts: HEAD tree compared with the index.
//!
//! The comparison is a linear merge of two path-sorted lists (the flattened HEAD tree and the
//! index's tracked paths), which avoids the cost of libgit2's tree-to-index diff construction on
//! large repositories (about 250ms on nixpkgs/Linux). Rename detection is intentionally off,
//! matching p10k/gitstatusd: a staged rename counts as one delete plus one add. A conflicted path
//! counts only as conflicted, never as staged.

use git2::{ObjectType, Oid, Repository};

use crate::error::Result;
use crate::index::IndexTree;

/// One entry of the flattened HEAD tree, with a plain (non-NUL) path.
#[derive(Clone, Debug)]
pub(crate) struct HeadEntry {
    pub(crate) path: Vec<u8>,
    pub(crate) oid: Oid,
    pub(crate) mode: u32,
}

/// Raw, uncapped staged counts and the total number of conflicted paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StagedStats {
    pub(crate) staged: usize,
    pub(crate) staged_new: usize,
    pub(crate) staged_deleted: usize,
    pub(crate) conflicted: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StagedKey {
    pub(crate) head: Option<Oid>,
    pub(crate) index_fingerprint: Option<crate::index::IndexFingerprint>,
}

/// Flatten a commit's tree into path-sorted blob/gitlink entries.
///
/// Large repositories have a few very deep trees (`nixpkgs/pkgs`, `linux/drivers`), so splitting
/// only the top-level subtrees leaves one worker with almost all of the work. The tree is split
/// into tasks two levels down; workers flatten each task recursively with their own repository
/// handle, and the results are merged and sorted.
pub(crate) fn head_entries(
    repo: &Repository,
    head: Oid,
    threads: usize,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<Vec<HeadEntry>> {
    let commit = repo.find_commit(head)?;
    let tree = commit.tree()?;
    let mut direct: Vec<HeadEntry> = Vec::new();
    let mut tasks: Vec<(Vec<u8>, Oid)> = Vec::new();
    split_tree(
        repo,
        &tree,
        &mut Vec::new(),
        0,
        &mut direct,
        &mut tasks,
        cancel,
    )?;
    if tasks.is_empty() {
        direct.sort_by(|a, b| a.path.cmp(&b.path));
        return Ok(direct);
    }
    let threads = threads.max(1).min(tasks.len());
    let gitdir = repo.path().to_path_buf();
    if threads == 1 {
        let mut out = direct;
        for (prefix, oid) in tasks {
            let subtree = repo.find_tree(oid)?;
            let mut prefix = prefix;
            flatten(repo, &subtree, &mut prefix, &mut out, cancel)?;
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        return Ok(out);
    }
    let mut chunks: Vec<Vec<(Vec<u8>, Oid)>> = (0..threads).map(|_| Vec::new()).collect();
    for (i, task) in tasks.into_iter().enumerate() {
        chunks[i % threads].push(task);
    }
    let results: Vec<Result<Vec<HeadEntry>>> = std::thread::scope(|scope| {
        let handles: Vec<_> = chunks
            .into_iter()
            .map(|chunk| {
                let gitdir = gitdir.clone();
                scope.spawn(move || -> Result<Vec<HeadEntry>> {
                    let repo = Repository::open(&gitdir)?;
                    let mut out = Vec::new();
                    for (prefix, oid) in chunk {
                        let subtree = repo.find_tree(oid)?;
                        let mut prefix = prefix;
                        flatten(&repo, &subtree, &mut prefix, &mut out, cancel)?;
                    }
                    Ok(out)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or(Err(crate::error::Error::WorkerPanic))
            })
            .collect()
    });
    let mut out = direct;
    for result in results {
        out.extend(result?);
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// Collect direct entries and subtree tasks down to `SPLIT_DEPTH` levels below the root.
fn split_tree(
    repo: &Repository,
    tree: &git2::Tree<'_>,
    prefix: &mut Vec<u8>,
    depth: usize,
    direct: &mut Vec<HeadEntry>,
    tasks: &mut Vec<(Vec<u8>, Oid)>,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<()> {
    const SPLIT_DEPTH: usize = 2;
    for entry in tree.iter() {
        if cancel() {
            return Err(crate::error::Error::Cancelled);
        }
        let prefix_len = prefix.len();
        if !prefix.is_empty() {
            prefix.push(b'/');
        }
        prefix.extend_from_slice(entry.name_bytes());
        match entry.kind() {
            Some(ObjectType::Tree) => {
                if depth >= SPLIT_DEPTH {
                    tasks.push((prefix.clone(), entry.id()));
                } else {
                    let subtree = repo.find_tree(entry.id())?;
                    split_tree(repo, &subtree, prefix, depth + 1, direct, tasks, cancel)?;
                }
            }
            Some(ObjectType::Commit) => direct.push(HeadEntry {
                path: prefix.clone(),
                oid: entry.id(),
                mode: 0o160000,
            }),
            Some(ObjectType::Blob) => direct.push(HeadEntry {
                path: prefix.clone(),
                oid: entry.id(),
                mode: entry.filemode() as u32,
            }),
            _ => {}
        }
        prefix.truncate(prefix_len);
    }
    Ok(())
}

fn flatten(
    repo: &Repository,
    tree: &git2::Tree<'_>,
    prefix: &mut Vec<u8>,
    out: &mut Vec<HeadEntry>,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<()> {
    for entry in tree.iter() {
        if cancel() {
            return Err(crate::error::Error::Cancelled);
        }
        let prefix_len = prefix.len();
        if !prefix.is_empty() {
            prefix.push(b'/');
        }
        prefix.extend_from_slice(entry.name_bytes());
        match entry.kind() {
            Some(ObjectType::Tree) => {
                let subtree = repo.find_tree(entry.id())?;
                flatten(repo, &subtree, prefix, out, cancel)?;
            }
            Some(ObjectType::Commit) => out.push(HeadEntry {
                path: prefix.clone(),
                oid: entry.id(),
                mode: 0o160000,
            }),
            Some(ObjectType::Blob) => out.push(HeadEntry {
                path: prefix.clone(),
                oid: entry.id(),
                mode: entry.filemode() as u32,
            }),
            _ => {}
        }
        prefix.truncate(prefix_len);
    }
    Ok(())
}

/// Compare the flattened HEAD tree with the index. `head_present` distinguishes an unborn branch
/// (all non-intent-to-add index entries are new) from a normal commit.
pub(crate) fn compute_staged(
    tree: &IndexTree,
    head_present: bool,
    head: &[HeadEntry],
) -> StagedStats {
    let mut stats = StagedStats::default();
    if !head_present {
        for tracked in &tree.tracked {
            let Some(ei) = tracked.entry else { continue };
            let entry = &tree.entries[ei];
            if !entry.is_intent_to_add() {
                stats.staged += 1;
                stats.staged_new += 1;
            }
        }
        return stats;
    }
    let mut i = 0usize; // tracked paths, including conflicted paths (entry == None)
    let mut j = 0usize; // HEAD tree paths
    let mut conflicted = 0usize;
    while i < tree.tracked.len() || j < head.len() {
        let tracked = tree.tracked.get(i);
        let head_entry = head.get(j);
        let ordering = match (tracked, head_entry) {
            (Some(t), Some(h)) => t.path.cmp(&h.path),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => unreachable!(),
        };
        match ordering {
            std::cmp::Ordering::Less => {
                let t = tracked.expect("tracked path");
                if let Some(ei) = t.entry {
                    let entry = &tree.entries[ei];
                    if !entry.is_intent_to_add() {
                        stats.staged += 1;
                        stats.staged_new += 1;
                    }
                }
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                // A HEAD path that is absent from the index is a staged delete.
                stats.staged += 1;
                stats.staged_deleted += 1;
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                let t = tracked.expect("tracked path");
                let h = head_entry.expect("head entry");
                if let Some(ei) = t.entry {
                    let entry = &tree.entries[ei];
                    if entry.is_intent_to_add() {
                        // `git add -N` records an intent-to-add entry that is not staged.
                    } else if entry.oid != h.oid || entry.mode != h.mode {
                        stats.staged += 1;
                    }
                } else {
                    conflicted += 1;
                }
                i += 1;
                j += 1;
            }
        }
    }
    // Conflicted paths are those without a stage-0 entry; count every one, including a path
    // that might not appear in HEAD (which the merge above would otherwise ignore).
    if conflicted == 0 {
        conflicted = tree.tracked.iter().filter(|t| t.entry.is_none()).count();
    } else {
        conflicted = tree.tracked.iter().filter(|t| t.entry.is_none()).count();
    }
    stats.conflicted = conflicted;
    stats
}
