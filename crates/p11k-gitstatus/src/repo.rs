//! Repository state cache and query orchestration.
//!
//! One [`VcsCache`] holds resident per-repository state for one worker: the libgit2 handle, the
//! parsed index tree with its untracked-directory cache, the staged-diff cache and the verified
//! content cache. Nothing is written to the repository; `.git/index` is only read.

use std::collections::HashMap;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use git2::{Oid, Repository};

use crate::error::{Error, Result};
use crate::fields::{Presence, VcsStatus};
use crate::git;
use crate::index::{AttrStamp, Caps, IndexTree, index_fingerprint, read_caps};
use crate::options::QueryOptions;
use crate::scan::{Verified, scan_worktree};
use crate::staged::{HeadEntry, StagedKey, StagedStats, compute_staged, head_entries};

const REPO_TTL: Duration = Duration::from_secs(3600);
/// Bound the resident cache. Eight large repositories already keep several tens of megabytes of
/// parsed index/tree/HEAD-tree data; the engine shares one cache per worker.
const MAX_REPOS: usize = 8;
const MAX_AHEAD_CACHE: usize = 256;

/// One status query. The engine supplies the prompt's working directory, the data options and a
/// cancellation predicate checked between directories and files.
#[derive(Clone, Copy)]
pub struct Query<'a> {
    /// Directory to discover the repository from.
    pub cwd: &'a Path,
    /// Limits and policy that affect the returned data.
    pub options: &'a QueryOptions,
    /// Callback polled during the scan; returning true aborts the query with
    /// [`Error::Cancelled`].
    pub cancel: &'a (dyn Fn() -> bool + Sync),
}

/// Outcome of a status query.
///
/// A directory outside a git worktree (or a bare repository) is [`QueryOutcome::NotRepository`],
/// not an error. The engine hides the segment in that case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryOutcome {
    /// No worktree was found.
    NotRepository,
    /// The worktree status.
    Status(Box<VcsStatus>),
}

struct RepoState {
    git: Repository,
    workdir: PathBuf,
    /// Device/inode of the git directory. A removed and recreated repository can reuse the same
    /// path; the identity check drops the stale handle instead of answering from it.
    identity: Option<(u64, u64)>,
    last_used: Instant,
    index: Option<IndexTree>,
    staged: Option<(StagedKey, StagedStats)>,
    head_tree: Option<(Oid, Vec<HeadEntry>)>,
    verified: HashMap<Vec<u8>, Verified>,
    attr_stamp: Option<AttrStamp>,
    ahead_cache: HashMap<(Oid, Oid), (usize, usize)>,
    stash_cache: Option<(Option<Oid>, usize)>,
}

/// Resident cache for one worker. It is not shared between threads; the caller owns it behind a
/// mutex if needed.
pub struct VcsCache {
    repos: HashMap<PathBuf, RepoState>,
}

impl Default for VcsCache {
    fn default() -> Self {
        Self::new()
    }
}

impl VcsCache {
    /// Create an empty cache.
    pub fn new() -> Self {
        Self {
            repos: HashMap::new(),
        }
    }

    /// Drop cached repositories idle for longer than the TTL (one hour) and keep the cache
    /// bounded.
    pub fn evict_expired(&mut self) {
        let now = Instant::now();
        self.repos
            .retain(|_, repo| now.duration_since(repo.last_used) < REPO_TTL);
        while self.repos.len() > MAX_REPOS {
            let Some(oldest) = self
                .repos
                .iter()
                .min_by_key(|(_, repo)| repo.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.repos.remove(&oldest);
        }
    }

    /// Forget every cached repository. Useful when the engine changes a theme or tests the cold
    /// path.
    pub fn clear(&mut self) {
        self.repos.clear();
    }

    /// Number of resident repositories.
    pub fn len(&self) -> usize {
        self.repos.len()
    }

    /// Whether the cache has no resident repositories.
    pub fn is_empty(&self) -> bool {
        self.repos.is_empty()
    }

    /// Query the repository containing `query.cwd`.
    pub fn query(&mut self, query: &Query<'_>) -> Result<QueryOutcome> {
        if (query.cancel)() {
            return Err(Error::Cancelled);
        }
        let Some(repo) = open_repository(query.cwd, query.options) else {
            return Ok(QueryOutcome::NotRepository);
        };
        let Some(workdir) = repo.workdir().map(Path::to_path_buf) else {
            return Ok(QueryOutcome::NotRepository);
        };
        let key = repo.path().to_path_buf();
        let identity = repo_identity(repo.path());
        let replace = self
            .repos
            .get(&key)
            .is_some_and(|state| state.identity != identity || state.workdir != workdir);
        if replace {
            self.repos.remove(&key);
        }
        let state = match self.repos.get_mut(&key) {
            Some(state) => {
                state.last_used = Instant::now();
                state
            }
            None => {
                self.repos
                    .insert(key.clone(), RepoState::new(repo, workdir, identity));
                self.repos.get_mut(&key).expect("just inserted")
            }
        };
        let outcome = state.query(query)?;
        self.evict_expired();
        Ok(outcome)
    }
}

fn resolve(cwd: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

/// Open the repository and work tree selected by the prompt environment. `GIT_DIR` opens that
/// path directly (no upward search); `GIT_WORK_TREE` overrides the work tree, including for a
/// discovered repository. Without `GIT_WORK_TREE`, git treats `cwd` as the work tree when
/// `GIT_DIR` is set; a bare repository has no work tree and is reported as not a repository.
/// Without either variable this is the normal upward search from `cwd`.
fn open_repository(cwd: &Path, options: &crate::QueryOptions) -> Option<Repository> {
    let mut repo = match &options.git_dir {
        Some(git_dir) => Repository::open(resolve(cwd, git_dir)).ok()?,
        None => Repository::discover(cwd).ok()?,
    };
    let worktree = match (&options.work_tree, &options.git_dir) {
        (Some(work_tree), _) => Some(resolve(cwd, work_tree)),
        (None, Some(_)) if repo.is_bare() => None,
        (None, Some(_)) => Some(cwd.to_path_buf()),
        (None, None) => repo.workdir().map(Path::to_path_buf),
    }?;
    if repo.is_bare() || repo.workdir() != Some(worktree.as_path()) {
        repo.set_workdir(&worktree, false).ok()?;
    }
    repo.workdir()?;
    Some(repo)
}

fn repo_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::symlink_metadata(path).ok()?;
    Some((md.dev(), md.ino()))
}

impl RepoState {
    fn new(git: Repository, workdir: PathBuf, identity: Option<(u64, u64)>) -> Self {
        let mut workdir = workdir;
        if workdir.as_os_str().as_bytes().len() > 1
            && workdir.as_os_str().as_bytes().last() == Some(&b'/')
        {
            let bytes = &workdir.as_os_str().as_bytes()[..workdir.as_os_str().as_bytes().len() - 1];
            workdir = PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
        }
        Self {
            git,
            workdir,
            identity,
            last_used: Instant::now(),
            index: None,
            staged: None,
            head_tree: None,
            verified: HashMap::new(),
            attr_stamp: None,
            ahead_cache: HashMap::new(),
            stash_cache: None,
        }
    }

    fn query(&mut self, query: &Query<'_>) -> Result<QueryOutcome> {
        if (query.cancel)() {
            return Err(Error::Cancelled);
        }
        let options = query.options;
        let switches = git::config_switches(&self.git);
        let caps = match self.git.config() {
            Ok(cfg) => read_caps(&cfg),
            Err(error) => {
                log::warn!("cannot read repository config: {error}");
                Caps::default()
            }
        };
        let ignore_stamp = git::ignore_stamp(&self.git, &self.workdir);

        let mut git_index = self.git.index()?;
        // Refresh from disk without writing: libgit2's read path must not rewrite `.git/index`
        // (a cached Index object can make it write racy stat data back).
        let _ = git_index.read(false);
        let (fingerprint, index_mtime) = index_fingerprint(self.git.path());

        let tree_matches = self.index.as_ref().is_some_and(|tree| {
            tree.fingerprint == fingerprint && tree.ignore_stamp == ignore_stamp
        });
        if !tree_matches {
            self.index = Some(IndexTree::build(
                &git_index,
                fingerprint,
                index_mtime,
                ignore_stamp,
            ));
            self.verified.clear();
            self.staged = None;
            self.attr_stamp = None;
        }

        let tracked_attr_paths: Vec<Vec<u8>> = self
            .index
            .as_ref()
            .expect("index built")
            .tracked
            .iter()
            .filter(|tracked| tracked.name == b".gitattributes")
            .map(|tracked| tracked.path.clone())
            .collect();
        let attr_stamp = git::attr_stamp(&self.git, &self.workdir, &tracked_attr_paths);
        if self.attr_stamp.as_ref() != Some(&attr_stamp) {
            self.verified.clear();
            self.attr_stamp = Some(attr_stamp);
        }

        let head = git::head_oid(&self.git);
        let branch = git::local_branch(&self.git);
        let (summary, encoding) =
            git::commit_info(&self.git, head, options.max_commit_summary_length)?;
        let action = git::action(&self.git);
        let tag = git::tag_at_head(&self.git, head)?;
        let stash = self.stash_count();

        let (upstream, push) = match &branch {
            Some(branch) => (
                git::upstream_remote(&self.git, branch),
                git::push_remote(&self.git, branch),
            ),
            None => (None, None),
        };
        let (ahead, behind) = match (head, &upstream) {
            (Some(head), Some(info)) => match git::upstream_oid(&self.git, info) {
                Some(upstream) => self.ahead_behind(head, upstream),
                None => (0, 0),
            },
            _ => (0, 0),
        };
        let (push_ahead, push_behind) = match (head, &push) {
            (Some(head), Some(info)) => match git::upstream_oid(&self.git, info) {
                Some(target) => self.ahead_behind(head, target),
                None => (0, 0),
            },
            _ => (0, 0),
        };

        let mut max_staged = options.max_num_staged;
        let mut max_unstaged = options.max_num_unstaged;
        let mut max_untracked = options.max_num_untracked;
        let mut max_conflicted = options.max_num_conflicted;
        if options.honor_bash_show_dirty_state && !switches.bash_show_dirty {
            max_staged = 0;
            max_unstaged = 0;
            max_conflicted = 0;
        }
        let mut include_untracked = max_untracked != 0;
        if options.honor_status_show_untracked_files && !switches.status_show_untracked {
            max_untracked = 0;
            include_untracked = false;
        }
        if options.honor_bash_show_untracked_files && !switches.bash_show_untracked {
            max_untracked = 0;
            include_untracked = false;
        }

        let summary_fields = self.index.as_ref().expect("index built").summary;
        let index_size = summary_fields.index_size;
        let dirty_allowed =
            options.dirty_max_index_size < 0 || index_size <= options.dirty_max_index_size as usize;
        if !dirty_allowed {
            max_unstaged = 0;
            max_untracked = 0;
            max_conflicted = 0;
            include_untracked = false;
        }

        let conflict_cap = if dirty_allowed { max_conflicted } else { 0 };
        let raw_staged = {
            let tree = self.index.as_ref().expect("index built");
            let key = StagedKey {
                head,
                index_fingerprint: fingerprint,
            };
            staged_stats_cached(
                tree,
                &self.git,
                key,
                &mut self.staged,
                &mut self.head_tree,
                options.threads(),
                query.cancel,
            )?
        };
        let staged = cap_count(raw_staged.staged, max_staged);
        let staged_new = raw_staged.staged_new.min(staged);
        let staged_deleted = raw_staged.staged_deleted.min(staged);
        let (unstaged, unstaged_deleted, untracked, conflicted) = if dirty_allowed {
            let scan_options = QueryOptions {
                max_num_staged: max_staged,
                max_num_unstaged: max_unstaged,
                max_num_untracked: max_untracked,
                max_num_conflicted: max_conflicted,
                ..options.clone()
            };
            let tree = self.index.as_mut().expect("index built");
            let raw = scan_worktree(
                tree,
                &self.workdir,
                self.git.path(),
                caps,
                &scan_options,
                max_unstaged != 0,
                include_untracked,
                &self.verified,
                query.cancel,
            )?;
            for (path, value) in raw.verified {
                self.verified.insert(path, value);
            }
            let unstaged = cap_count(raw.unstaged, max_unstaged);
            let unstaged_deleted = raw.unstaged_deleted.min(unstaged);
            let untracked = cap_count(raw.untracked, max_untracked);
            let conflicted = cap_count(raw_staged.conflicted, conflict_cap);
            (unstaged, unstaged_deleted, untracked, conflicted)
        } else {
            (0, 0, 0, 0)
        };
        let has_staged = Presence::from_count(staged);
        let (has_unstaged, has_conflicted, has_untracked) = if !dirty_allowed {
            (Presence::Unknown, Presence::Unknown, Presence::Unknown)
        } else {
            (
                Presence::from_count(unstaged),
                Presence::from_count(conflicted),
                Presence::from_count(untracked),
            )
        };

        let status = VcsStatus {
            workdir: self.workdir.clone(),
            object_format: git::object_format(&self.git),
            ref_format: git::ref_format(&self.git),
            linked_worktree: self.git.is_worktree(),
            branch,
            commit: head.map(|oid| oid.to_string()),
            commit_summary: summary,
            commit_encoding: encoding,
            tag,
            action,
            remote_name: upstream.as_ref().map(|r| r.name.clone()),
            remote_branch: upstream.as_ref().map(|r| r.branch.clone()),
            remote_url: upstream.as_ref().map(|r| r.url.clone()),
            push_remote_name: push.as_ref().map(|r| r.name.clone()),
            push_remote_url: push.as_ref().map(|r| r.url.clone()),
            ahead,
            behind,
            push_ahead,
            push_behind,
            stash,
            index_size,
            staged,
            staged_new,
            staged_deleted,
            unstaged,
            unstaged_deleted,
            untracked,
            conflicted,
            skip_worktree: summary_fields.skip_worktree,
            assume_unchanged: summary_fields.assume_unchanged,
            has_staged,
            has_unstaged,
            has_conflicted,
            has_untracked,
        };
        Ok(QueryOutcome::Status(Box::new(status)))
    }

    fn ahead_behind(&mut self, local: Oid, upstream: Oid) -> (usize, usize) {
        if let Some(counts) = self.ahead_cache.get(&(local, upstream)) {
            return *counts;
        }
        if self.ahead_cache.len() >= MAX_AHEAD_CACHE {
            self.ahead_cache.clear();
        }
        let counts = git::ahead_behind(&self.git, local, upstream);
        self.ahead_cache.insert((local, upstream), counts);
        counts
    }

    fn stash_count(&mut self) -> usize {
        let latest = self
            .git
            .find_reference("refs/stash")
            .ok()
            .and_then(|r| r.resolve().ok())
            .and_then(|r| r.target());
        if let Some((cached_latest, count)) = self.stash_cache
            && cached_latest == latest
        {
            return count;
        }
        let count = git::stash_count(&mut self.git);
        self.stash_cache = Some((latest, count));
        count
    }
}

fn staged_stats_cached(
    tree: &IndexTree,
    repo: &Repository,
    key: StagedKey,
    cache: &mut Option<(StagedKey, StagedStats)>,
    head_cache: &mut Option<(Oid, Vec<HeadEntry>)>,
    threads: usize,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<StagedStats> {
    if let Some((cached_key, stats)) = cache
        && *cached_key == key
    {
        return Ok(*stats);
    }
    let head = key.head;
    let head_entries = match head {
        Some(oid) => {
            let matches = head_cache
                .as_ref()
                .is_some_and(|(cached, _)| *cached == oid);
            if !matches {
                let entries = head_entries(repo, oid, threads, cancel)?;
                *head_cache = Some((oid, entries));
            }
            head_cache
                .as_ref()
                .map(|(_, entries)| entries.as_slice())
                .unwrap_or(&[])
        }
        None => {
            *head_cache = None;
            &[]
        }
    };
    let stats = compute_staged(tree, head.is_some(), head_entries);
    *cache = Some((key, stats));
    Ok(stats)
}

fn cap_count(count: usize, max: i64) -> usize {
    if max < 0 {
        count
    } else {
        count.min(max as usize)
    }
}
