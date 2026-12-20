//! Per-query limits and repository-config policy.
//!
//! The count limits use the p10k/gitstatusd encoding: `-1` is unlimited, `0` hides the count and
//! skips its scan, `1` reports presence only, and a larger value caps the count. The defaults
//! match p10k's core defaults. p10k's generated configurations usually use unlimited counts for
//! custom formatters; the engine maps its own `max-num-*` behavior fields onto these values.

use std::path::PathBuf;

/// Limits and policy that affect the data a query computes.
///
/// Display-only choices (icons, roles, hide-tags, changeset length, shortening and the
/// p10k-compatible state selection) stay in the engine. Values here only change which fields are
/// scanned, capped or reported as unknown, and are therefore part of the scanner cache key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryOptions {
    /// Staged change cap: `-1` unlimited, `0` hidden, `1` presence, `>1` cap (`p10k -s`).
    pub max_num_staged: i64,
    /// Unstaged change cap (`p10k -u`).
    pub max_num_unstaged: i64,
    /// Untracked entry cap (`p10k -d`). `0` skips the untracked scan.
    pub max_num_untracked: i64,
    /// Conflicted entry cap (`p10k -c`).
    pub max_num_conflicted: i64,
    /// Report unstaged, untracked and conflicted counts as unknown when the index has more than
    /// this many entries. `-1` disables the limit (`p10k -m`).
    pub dirty_max_index_size: i64,
    /// Count each file inside an untracked directory instead of counting the directory as one
    /// (`p10k -e`). Defaults to `false`, matching p10k's default.
    pub recurse_untracked_dirs: bool,
    /// Commit summary is truncated to this many bytes (gitstatusd `-z`, default 256).
    pub max_commit_summary_length: usize,
    /// Honour `status.showUntrackedFiles` (default true; gitstatusd `-U` disables it).
    pub honor_status_show_untracked_files: bool,
    /// Honour `bash.showUntrackedFiles` (default true; gitstatusd `-W` disables it).
    pub honor_bash_show_untracked_files: bool,
    /// Honour `bash.showDirtyState` (default true; gitstatusd `-D` disables it).
    pub honor_bash_show_dirty_state: bool,
    /// Worker threads used for the tracked-file scan. Zero is treated as one. The default is
    /// `2 * available_parallelism`, capped at 32, the same default the gitstatus zsh plugin uses.
    pub num_threads: usize,
    /// `GIT_DIR` from the shell's prompt-time environment. A relative path is resolved against
    /// `cwd`; the repository is opened at this path without an upward search. The shell environment
    /// is announced by the engine, not read from the engine process.
    pub git_dir: Option<PathBuf>,
    /// `GIT_WORK_TREE` from the shell's prompt-time environment, resolved against `cwd`. With
    /// `GIT_DIR` unset it overrides the work tree of the repository discovered from `cwd`, matching
    /// git's `GIT_WORK_TREE` handling.
    pub work_tree: Option<PathBuf>,
}

impl Default for QueryOptions {
    fn default() -> Self {
        Self {
            max_num_staged: 1,
            max_num_unstaged: 1,
            max_num_untracked: 1,
            max_num_conflicted: 1,
            dirty_max_index_size: -1,
            recurse_untracked_dirs: false,
            max_commit_summary_length: 256,
            honor_status_show_untracked_files: true,
            honor_bash_show_untracked_files: true,
            honor_bash_show_dirty_state: true,
            num_threads: default_threads(),
            git_dir: None,
            work_tree: None,
        }
    }
}

fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().saturating_mul(2).min(32))
        .unwrap_or(1)
}

impl QueryOptions {
    /// The thread count actually used, with zero normalised to one.
    pub(crate) fn threads(&self) -> usize {
        self.num_threads.max(1)
    }
}
