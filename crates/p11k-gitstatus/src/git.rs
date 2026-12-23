//! Repository-level fields read through libgit2: HEAD, branch, remotes, action, tag, stash,
//! commit summary and config switches. Worktree counts live in `scan`/`staged`; this module does
//! not call libgit2's status API.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use git2::{BranchType, Oid, Repository, RepositoryState};

use crate::error::{Error, Result};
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
                "no" | "off" | "false" | "0" | ""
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

/// Global attribute files and eol configuration that affect `git_repository_hashfile`. Worktree
/// `.gitattributes` files below the root are checked per candidate by [`path_attr_stamp`];
/// changing any of these globals clears the verified-content cache.
pub(crate) fn attr_stamp(repo: &Repository, workdir: &std::path::Path) -> crate::index::AttrStamp {
    use crate::index::{AttrStamp, FileStamp};
    let cfg = repo.config().ok();
    let get = |name: &str| -> Option<String> {
        cfg.as_ref()
            .and_then(|cfg| cfg.get_string(name).ok())
            .filter(|value| !value.is_empty())
    };
    let attributes_file = get("core.attributesfile").map(|value| {
        let path = expand_home(&value);
        if path.is_absolute() {
            path
        } else {
            workdir.join(path)
        }
    });
    let xdg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    let global = xdg.map(|dir| dir.join("git/attributes"));
    let mut files: Vec<(Vec<u8>, Option<FileStamp>)> = vec![
        (
            b"info/attributes".to_vec(),
            FileStamp::of_path(&repo.commondir().join("info/attributes")),
        ),
        (
            b"core.attributesfile".to_vec(),
            attributes_file.as_deref().and_then(FileStamp::of_path),
        ),
        (
            b"global/attributes".to_vec(),
            global.as_deref().and_then(FileStamp::of_path),
        ),
        (
            b"system/attributes".to_vec(),
            FileStamp::of_path(std::path::Path::new("/etc/gitattributes")),
        ),
    ];
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let config = [
        "core.autocrlf",
        "core.eol",
        "core.safecrlf",
        "core.attributesfile",
    ]
    .into_iter()
    .map(|name| (name.to_owned(), get(name).unwrap_or_default()))
    .collect();
    AttrStamp { files, config }
}

/// Worktree `.gitattributes` files that affect one path: the root file plus one in every ancestor
/// directory of `rel` (including the file's own directory). Untracked nested attribute files are
/// included here even though they are not in the index.
pub(crate) fn path_attr_stamp(
    workdir: &std::path::Path,
    rel: &[u8],
) -> crate::index::PathAttrStamp {
    use crate::index::{FileStamp, PathAttrStamp};
    let mut files = Vec::new();
    files.push((
        b".gitattributes".to_vec(),
        FileStamp::of_path(&workdir.join(".gitattributes")),
    ));
    let components: Vec<&[u8]> = rel
        .split(|&byte| byte == b'/')
        .filter(|component| !component.is_empty())
        .collect();
    let mut prefix: Vec<u8> = Vec::new();
    // Only ancestor directories of the file carry attributes for it; the last component is the
    // file itself and must not be treated as a directory.
    for component in components.iter().take(components.len().saturating_sub(1)) {
        if !prefix.is_empty() {
            prefix.push(b'/');
        }
        prefix.extend_from_slice(component);
        let mut path = prefix.clone();
        path.extend_from_slice(b"/.gitattributes");
        files.push((
            path.clone(),
            FileStamp::of_path(&workdir.join(OsStr::from_bytes(&path))),
        ));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files.dedup_by(|a, b| a.0 == b.0);
    PathAttrStamp { files }
}

/// `.gitignore` files that affect direct entries of one directory: the root file and one in every
/// ancestor directory, including `rel` itself. Cached per directory so a warm query can reuse the
/// filtered untracked list until an ignore rule changes.
pub(crate) fn path_ignore_stamp(
    workdir: &std::path::Path,
    rel: &[u8],
) -> crate::index::PathAttrStamp {
    use crate::index::{FileStamp, PathAttrStamp};
    let mut files = vec![(
        b".gitignore".to_vec(),
        FileStamp::of_path(&workdir.join(".gitignore")),
    )];
    let mut prefix: Vec<u8> = Vec::new();
    for component in rel.split(|&byte| byte == b'/') {
        if component.is_empty() {
            continue;
        }
        if !prefix.is_empty() {
            prefix.push(b'/');
        }
        prefix.extend_from_slice(component);
        let mut path = prefix.clone();
        path.extend_from_slice(b"/.gitignore");
        files.push((
            path.clone(),
            FileStamp::of_path(&workdir.join(OsStr::from_bytes(&path))),
        ));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files.dedup_by(|a, b| a.0 == b.0);
    PathAttrStamp { files }
}

/// Fingerprint of `.git/shallow` in the common directory. The ahead/behind graph walk depends on
/// the shallow boundary even when both endpoint object ids stay the same.
pub(crate) fn shallow_stamp(repo: &Repository) -> Option<crate::index::FileStamp> {
    crate::index::FileStamp::of_path(&repo.commondir().join("shallow"))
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

/// Resolve HEAD to its commit id and local branch name.
///
/// An unborn branch is a symbolic HEAD whose target does not exist yet: it yields `(None,
/// Some(branch))`. A detached HEAD yields `(Some(commit), None)`. A HEAD that is neither a
/// resolvable reference nor an unborn symbolic branch (for example a corrupt `.git/HEAD`) is an
/// error; treating it as an empty/unborn repository would invent staged additions.
pub(crate) fn head_info(repo: &Repository) -> Result<(Option<Oid>, Option<String>)> {
    let head = match repo.find_reference("HEAD") {
        Ok(head) => head,
        Err(error) if error.code() == git2::ErrorCode::NotFound => {
            return Err(Error::Git(git2::Error::from_str(
                "HEAD is missing or unreadable",
            )));
        }
        Err(error) => return Err(Error::Git(error)),
    };
    match head.resolve() {
        Ok(direct) => {
            let target = direct.target().ok_or_else(|| {
                Error::Git(git2::Error::from_str("HEAD does not resolve to a commit"))
            })?;
            let branch = direct.is_branch().then(|| {
                String::from_utf8_lossy(
                    direct
                        .name_bytes()
                        .strip_prefix(b"refs/heads/")
                        .unwrap_or(direct.name_bytes()),
                )
                .into_owned()
            });
            Ok((Some(target), branch))
        }
        Err(error) => {
            let target_name = match head.symbolic_target() {
                Ok(Some(target_name)) => target_name,
                Ok(None) | Err(_) => return Err(Error::Git(error)),
            };
            // A symbolic target that does not exist yet is an unborn branch. Any other failure
            // (for example an unreadable target) keeps the original error.
            match repo.find_reference(target_name) {
                Err(target_error) if target_error.code() == git2::ErrorCode::NotFound => {
                    let branch = target_name.strip_prefix("refs/heads/").map(str::to_string);
                    Ok((None, branch))
                }
                _ => Err(Error::Git(error)),
            }
        }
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
/// nearest tag. Nested names such as `release/v9` are included; upstream gitstatusd currently
/// ignores them (tag_db TODO), while git itself accepts them.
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

/// Upstream tracking remote for `branch`. The tracking ref is resolved through the configured
/// remote's fetch refspec (not by assuming `refs/remotes/<remote>/<merge-short>`), and a local
/// upstream (`branch.<name>.remote = "."`) is kept with an empty URL instead of being dropped.
pub(crate) fn upstream_remote(repo: &Repository, branch: &str) -> Option<RemoteInfo> {
    let cfg = repo.config().ok()?;
    let remote_name = cfg.get_string(&format!("branch.{branch}.remote")).ok()?;
    let merge = cfg.get_string(&format!("branch.{branch}.merge")).ok()?;
    let short = merge.strip_prefix("refs/heads/")?.to_string();
    let (url, ref_name, remote_branch) = if remote_name == "." {
        repo.find_reference(&merge).ok()?;
        (String::new(), merge.clone(), short)
    } else {
        let url = remote_url(repo, &remote_name)?;
        let branch_object = repo.find_branch(branch, BranchType::Local).ok()?;
        let upstream = branch_object.upstream().ok()?;
        let name = upstream.get().name().ok()?.to_string();
        repo.find_reference(&name).ok()?;
        // The tracking ref can live under a custom fetch-refspec namespace. p10k/gitstatusd
        // reports the remote branch name from the resolved tracking ref (for
        // refs/remotes/<remote>/<name> that is <name>); fall back to the merge short name.
        let remote_branch = name
            .strip_prefix(&format!("refs/remotes/{remote_name}/"))
            .map(str::to_owned)
            .unwrap_or(short);
        (url, name, remote_branch)
    };
    Some(RemoteInfo {
        name: remote_name,
        branch: remote_branch,
        url,
        ref_name,
    })
}

/// Push remote, following p10k/gitstatusd's observable rule: `branch.<name>.pushRemote` then
/// `remote.pushDefault`, and the push tracking ref named after the *local* branch (the merge ref
/// is not used and does not have to exist). A local push remote keeps `push_remote_name = "."`
/// with an empty URL.
pub(crate) fn push_remote(repo: &Repository, branch: &str) -> Option<RemoteInfo> {
    let cfg = repo.config().ok()?;
    let remote_name = cfg
        .get_string(&format!("branch.{branch}.pushremote"))
        .or_else(|_| cfg.get_string("remote.pushdefault"))
        .ok()?;
    if remote_name == "." {
        // A local push remote only exists for an existing local branch; an unborn branch has
        // none.
        repo.find_branch(branch, BranchType::Local).ok()?;
        return Some(RemoteInfo {
            name: ".".to_owned(),
            branch: branch.to_owned(),
            url: String::new(),
            ref_name: format!("refs/heads/{branch}"),
        });
    }
    let url = remote_url(repo, &remote_name)?;
    let ref_name = format!("refs/remotes/{remote_name}/{branch}");
    repo.find_reference(&ref_name).ok()?;
    Some(RemoteInfo {
        name: remote_name,
        branch: branch.to_owned(),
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
