//! Repository-level fields read through libgit2: HEAD, branch, remotes, action, tag, stash,
//! commit summary and config switches. Worktree counts live in `scan`/`staged`; this module does
//! not call libgit2's status API.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use git2::{BranchType, Oid, Repository, RepositoryState};

use crate::error::Result;
use crate::fields::{ObjectFormat, RefFormat};
use crate::sys::strip_url_credentials;

/// Config switches that change the reported counts. They are read on every query because a
/// prompt must notice `git config` changes without restarting the engine.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ConfigSwitches {
    pub(crate) status_show_untracked: bool,
    pub(crate) bash_show_untracked: bool,
    pub(crate) bash_show_dirty: bool,
}

pub(crate) fn config_switches(repo: &Repository) -> ConfigSwitches {
    let cfg = repo.config();
    let get_bool = |name: &str| -> bool {
        let Ok(cfg) = &cfg else { return true };
        match cfg.get_string(name) {
            Ok(value) => !matches!(
                value.to_ascii_lowercase().as_str(),
                "no" | "false" | "0" | ""
            ),
            Err(_) => cfg.get_bool(name).unwrap_or(true),
        }
    };
    let get_bool_direct = |name: &str| -> bool {
        let Ok(cfg) = &cfg else { return true };
        cfg.get_bool(name).unwrap_or(true)
    };
    ConfigSwitches {
        status_show_untracked: get_bool("status.showuntrackedfiles"),
        bash_show_untracked: get_bool_direct("bash.showuntrackedfiles"),
        bash_show_dirty: get_bool_direct("bash.showdirtystate"),
    }
}

/// Shared ignore files whose changes invalidate every cached untracked directory.
pub(crate) fn ignore_stamp(
    repo: &Repository,
    workdir: &std::path::Path,
) -> crate::index::IgnoreStamp {
    use crate::index::IgnoreStamp;
    let info_exclude = IgnoreStamp::of_path(&repo.commondir().join("info/exclude"));
    let global = repo
        .config()
        .ok()
        .and_then(|cfg| cfg.get_string("core.excludesfile").ok())
        .map(|s| expand_home(&s));
    let global_exclude = if let Some(path) = global {
        let path = if path.is_absolute() {
            path
        } else {
            workdir.join(path)
        };
        IgnoreStamp::of_path(&path)
    } else {
        let xdg = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
        xdg.and_then(|dir| IgnoreStamp::of_path(&dir.join("git/ignore")))
    };
    IgnoreStamp {
        info_exclude,
        global_exclude,
    }
}

/// Attribute files that affect `git_repository_hashfile`. Root and tracked nested
/// `.gitattributes` files are stat'ed, plus `.git/info/attributes`.
pub(crate) fn attr_stamp(
    repo: &Repository,
    workdir: &std::path::Path,
    tracked_attr_paths: &[Vec<u8>],
) -> crate::index::AttrStamp {
    use crate::index::{AttrStamp, FileStamp, IgnoreStamp};
    let mut files: Vec<(Vec<u8>, Option<FileStamp>)> = Vec::new();
    let mut paths: Vec<&[u8]> = vec![b".gitattributes"];
    for path in tracked_attr_paths {
        if path.as_slice() != b".gitattributes" {
            paths.push(path);
        }
    }
    for path in paths {
        let stat = IgnoreStamp::of_path(&workdir.join(OsStr::from_bytes(path)));
        files.push((path.to_vec(), stat));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    AttrStamp {
        files,
        info_attributes: IgnoreStamp::of_path(&repo.commondir().join("info/attributes")),
    }
}

fn expand_home(value: &str) -> PathBuf {
    if let Some(rest) = value.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(value)
}

pub(crate) fn object_format(repo: &Repository) -> ObjectFormat {
    match repo.object_format() {
        git2::ObjectFormat::Sha1 => ObjectFormat::Sha1,
        git2::ObjectFormat::Sha256 => ObjectFormat::Sha256,
        _ => ObjectFormat::Sha1,
    }
}

pub(crate) fn ref_format(repo: &Repository) -> RefFormat {
    let configured = repo
        .config()
        .ok()
        .and_then(|cfg| cfg.get_string("extensions.refstorage").ok());
    if configured
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("reftable"))
        || repo.path().join("reftable").is_dir()
    {
        RefFormat::Reftable
    } else {
        RefFormat::Files
    }
}

/// Resolve HEAD to a commit id. An unborn branch has a symbolic HEAD and no target; that is not
/// an error.
pub(crate) fn head_oid(repo: &Repository) -> Option<Oid> {
    repo.find_reference("HEAD").ok()?.resolve().ok()?.target()
}

/// Local branch short name. Returns `None` for a detached HEAD; an unborn branch returns the
/// branch its symbolic HEAD names.
pub(crate) fn local_branch(repo: &Repository) -> Option<String> {
    let head = repo.find_reference("HEAD").ok()?;
    match head.resolve() {
        Ok(direct) => {
            if direct.is_branch() {
                direct.shorthand().ok().map(str::to_string)
            } else {
                None
            }
        }
        Err(_) => head
            .symbolic_target()
            .ok()
            .flatten()
            .and_then(|target| target.strip_prefix("refs/heads/"))
            .map(str::to_string),
    }
}

/// Commit summary (first line) and declared message encoding.
pub(crate) fn commit_info(
    repo: &Repository,
    head: Option<Oid>,
    max_summary: usize,
) -> Result<(Option<String>, Option<String>)> {
    let Some(head) = head else {
        return Ok((None, None));
    };
    let commit = repo.find_commit(head)?;
    let summary = commit
        .summary()
        .ok()
        .flatten()
        .map(|s| truncate_bytes(s, max_summary))
        .filter(|s| !s.is_empty());
    let encoding = commit
        .message_encoding()
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok((summary, encoding))
}

fn truncate_bytes(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    // Truncate at a UTF-8 boundary no larger than `max`; p10k's byte bound is the limit, and
    // replacing a split character keeps the value valid UTF-8 for p11k's string model.
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Action string, matching p10k/gitstatusd: libgit2's repository state plus the rebase/am
/// progress suffix when both numbers are readable.
pub(crate) fn action(repo: &Repository) -> Option<String> {
    let state = match repo.state() {
        RepositoryState::Clean => return None,
        RepositoryState::Merge => "merge",
        RepositoryState::Revert => "revert",
        RepositoryState::RevertSequence => "revert-seq",
        RepositoryState::CherryPick => "cherry",
        RepositoryState::CherryPickSequence => "cherry-seq",
        RepositoryState::Bisect => "bisect",
        RepositoryState::Rebase => "rebase",
        RepositoryState::RebaseInteractive => "rebase-i",
        RepositoryState::RebaseMerge => "rebase-m",
        RepositoryState::ApplyMailbox => "am",
        RepositoryState::ApplyMailboxOrRebase => "am/rebase",
    };
    let gitdir = repo.path();
    let (next_file, last_file) = if gitdir.join("rebase-merge").is_dir() {
        ("rebase-merge/msgnum", "rebase-merge/end")
    } else if gitdir.join("rebase-apply").is_dir() {
        ("rebase-apply/next", "rebase-apply/last")
    } else {
        return Some(state.to_string());
    };
    let read = |file: &str| {
        std::fs::read_to_string(gitdir.join(file))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    match (read(next_file), read(last_file)) {
        (Some(next), Some(last)) => Some(format!("{state} {next}/{last}")),
        _ => Some(state.to_string()),
    }
}

/// The tag at HEAD with the lexicographically largest name. Lightweight and annotated tags are
/// both peeled to their commit. This mirrors p10k/gitstatusd, which is not `git describe`'s
/// nearest tag.
pub(crate) fn tag_at_head(repo: &Repository, head: Option<Oid>) -> Result<Option<String>> {
    let Some(head) = head else {
        return Ok(None);
    };
    let mut best: Option<String> = None;
    for reference in repo.references_glob("refs/tags/*")? {
        let reference = reference?;
        let Ok(commit) = reference.peel_to_commit() else {
            continue;
        };
        if commit.id() != head {
            continue;
        }
        let name = reference.shorthand().unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        if best.as_ref().is_none_or(|current| name > *current) {
            best = Some(name);
        }
    }
    Ok(best)
}

pub(crate) fn stash_count(repo: &mut Repository) -> usize {
    let mut count = 0usize;
    let _ = repo.stash_foreach(|_, _, _| {
        count += 1;
        true
    });
    count
}

#[derive(Clone, Debug)]
pub(crate) struct RemoteInfo {
    pub(crate) name: String,
    pub(crate) branch: String,
    pub(crate) url: String,
    pub(crate) ref_name: String,
}

/// Upstream tracking remote, following p10k/gitstatusd's preconditions: a configured branch
/// remote and merge ref, a remote with at least one fetch refspec, and an existing tracking ref.
pub(crate) fn upstream_remote(repo: &Repository, branch: &str) -> Option<RemoteInfo> {
    let cfg = repo.config().ok()?;
    let remote_name = cfg.get_string(&format!("branch.{branch}.remote")).ok()?;
    if remote_name == "." {
        return None;
    }
    let url = remote_url(repo, &remote_name)?;
    let merge = cfg.get_string(&format!("branch.{branch}.merge")).ok()?;
    let short = merge.strip_prefix("refs/heads/")?;
    let ref_name = format!("refs/remotes/{remote_name}/{short}");
    repo.find_reference(&ref_name).ok()?;
    Some(RemoteInfo {
        name: remote_name,
        branch: short.to_string(),
        url,
        ref_name,
    })
}

/// Push remote, following p10k/gitstatusd: `branch.<name>.pushRemote` then
/// `remote.pushDefault`, and the push tracking ref derived from the branch's merge ref.
pub(crate) fn push_remote(repo: &Repository, branch: &str) -> Option<RemoteInfo> {
    let cfg = repo.config().ok()?;
    let remote_name = cfg
        .get_string(&format!("branch.{branch}.pushremote"))
        .or_else(|_| cfg.get_string("remote.pushdefault"))
        .ok()?;
    if remote_name == "." {
        return None;
    }
    let url = remote_url(repo, &remote_name)?;
    let merge = cfg.get_string(&format!("branch.{branch}.merge")).ok()?;
    let short = merge.strip_prefix("refs/heads/")?;
    let ref_name = format!("refs/remotes/{remote_name}/{short}");
    repo.find_reference(&ref_name).ok()?;
    Some(RemoteInfo {
        name: remote_name,
        branch: short.to_string(),
        url,
        ref_name,
    })
}

/// Resolve a remote URL under the same fetch-refspec precondition as p10k/gitstatusd. An empty
/// URL is allowed; missing fetch refspecs make the remote absent.
fn remote_url(repo: &Repository, name: &str) -> Option<String> {
    let remote = repo.find_remote(name).ok()?;
    let has_fetch = remote
        .fetch_refspecs()
        .ok()?
        .iter()
        .any(|r| matches!(r, Ok(s) if !s.is_empty()));
    if !has_fetch {
        return None;
    }
    Some(strip_url_credentials(remote.url().unwrap_or("")))
}

pub(crate) fn ahead_behind(repo: &Repository, local: Oid, upstream: Oid) -> (usize, usize) {
    repo.graph_ahead_behind(local, upstream).unwrap_or((0, 0))
}

/// Resolve a branch's upstream commit if a tracking remote exists.
pub(crate) fn upstream_oid(repo: &Repository, info: &RemoteInfo) -> Option<Oid> {
    let reference = repo.find_reference(&info.ref_name).ok()?;
    reference.peel_to_commit().ok().map(|c| c.id())
}

/// Keep the `BranchType` import meaningful for callers that inspect branch kinds.
#[allow(dead_code)]
pub(crate) fn is_local_branch(repo: &Repository, name: &str) -> bool {
    repo.find_branch(name, BranchType::Local).is_ok()
}
