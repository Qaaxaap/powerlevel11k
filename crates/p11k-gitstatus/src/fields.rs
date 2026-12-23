//! The repository status and metadata returned by one query.

use std::path::PathBuf;

/// Hash algorithm used by the repository's object database.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ObjectFormat {
    /// SHA-1 object ids (40 hex characters).
    #[default]
    Sha1,
    /// SHA-256 object ids (64 hex characters).
    Sha256,
}

/// Reference storage used by the repository.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RefFormat {
    /// Loose and packed refs under `refs/` and `packed-refs`.
    #[default]
    Files,
    /// Reftable tables (`extensions.refStorage = reftable`).
    Reftable,
}

/// Whether a category is known to be absent, known to be present, or unknown.
///
/// `Unknown` is reported only when `dirty_max_index_size` is exceeded. p10k maps it to `-1` in
/// `VCS_STATUS_HAS_*`; a count hidden by a zero cap or by `bash.showDirtyState=false` is reported
/// as `Absent` because the user asked not to report it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Presence {
    /// The category is known to be empty.
    #[default]
    Absent,
    /// The category is known to contain at least one entry.
    Present,
    /// The index was too large to report the category within the configured limit.
    Unknown,
}

impl Presence {
    /// Derive presence from a reported count.
    pub fn from_count(count: usize) -> Self {
        if count == 0 {
            Self::Absent
        } else {
            Self::Present
        }
    }
}

/// All fields of one git repository status.
///
/// Field names follow p11k's own vocabulary; the mapping to p10k's `VCS_STATUS_*` variables is
/// documented in `docs/design/config.md`. Counts are reported after the limits in
/// [`crate::QueryOptions`], matching p10k's observable values.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VcsStatus {
    /// Absolute path of the repository worktree, without a trailing slash.
    pub workdir: PathBuf,
    /// Object hash algorithm of the repository.
    pub object_format: ObjectFormat,
    /// Reference storage of the repository.
    pub ref_format: RefFormat,
    /// True when the repository is a linked worktree rather than the main worktree.
    pub linked_worktree: bool,
    /// Current local branch short name. Empty on a detached HEAD; an unborn repository reports
    /// the branch its symbolic HEAD names.
    pub branch: Option<String>,
    /// Full HEAD commit id, 40 hex characters for SHA-1 or 64 for SHA-256. `None` on an unborn
    /// branch.
    pub commit: Option<String>,
    /// First line of the HEAD commit message, truncated to the configured byte bound. `None`
    /// when there is no HEAD commit or its summary is empty.
    pub commit_summary: Option<String>,
    /// Encoding declared by the HEAD commit, if any. `None` means UTF-8/unspecified.
    pub commit_encoding: Option<String>,
    /// Exact tag pointing at HEAD, selecting the lexicographically largest name when several
    /// tags point at the same commit (the p10k/gitstatusd rule, not nearest-tag describe).
    pub tag: Option<String>,
    /// Raw action string, e.g. `merge`, `rebase-i 1/3`, `cherry-seq` or `am`.
    pub action: Option<String>,
    /// Upstream remote name.
    pub remote_name: Option<String>,
    /// Upstream branch short name (without the remote prefix).
    pub remote_branch: Option<String>,
    /// Upstream fetch URL with URL credentials removed.
    pub remote_url: Option<String>,
    /// Push remote name selected from `branch.<name>.pushRemote` or `remote.pushDefault`.
    pub push_remote_name: Option<String>,
    /// Push remote URL with URL credentials removed.
    pub push_remote_url: Option<String>,
    /// Commits the current branch is ahead of its upstream.
    pub ahead: usize,
    /// Commits the current branch is behind its upstream.
    pub behind: usize,
    /// Commits the current branch is ahead of its push remote tracking ref.
    pub push_ahead: usize,
    /// Commits the current branch is behind its push remote tracking ref.
    pub push_behind: usize,
    /// Number of stash entries.
    pub stash: usize,
    /// Number of entries in the index, including conflict stages.
    pub index_size: usize,
    /// Staged changes (delete plus add for a rename, conflicts excluded), capped by `max_num_staged`.
    pub staged: usize,
    /// Staged new files, capped by the reported staged count. gitstatusd may report a different
    /// sub-count under an active cap because it stops its diff early; this crate counts both
    /// directions over the complete staged scan and caps by the reported total.
    pub staged_new: usize,
    /// Staged deleted files, capped by the reported staged count.
    pub staged_deleted: usize,
    /// Unstaged tracked changes (modified, deleted, type-changed), capped by `max_num_unstaged`.
    pub unstaged: usize,
    /// Unstaged deleted files, capped by the reported unstaged count. The deleted count is
    /// computed over the full tracked scan and does not depend on worker thread count; upstream
    /// gitstatusd may report a smaller sub-count when a cap is active.
    pub unstaged_deleted: usize,
    /// Untracked entries, capped by `max_num_untracked`. Default counts an untracked directory as
    /// one entry when it has unignored content; `recurse_untracked_dirs` counts files instead.
    pub untracked: usize,
    /// Conflicted index entries, capped by `max_num_conflicted`. Conflicts are not counted as
    /// staged or unstaged, matching p10k/gitstatusd.
    pub conflicted: usize,
    /// Index entries carrying the skip-worktree flag.
    pub skip_worktree: usize,
    /// Index entries carrying the assume-unchanged flag.
    pub assume_unchanged: usize,
    /// Presence of staged changes, after the staged cap.
    pub has_staged: Presence,
    /// Presence of unstaged changes; `Unknown` when the index exceeds `dirty_max_index_size`.
    pub has_unstaged: Presence,
    /// Presence of conflicts; `Unknown` when the index exceeds `dirty_max_index_size`.
    pub has_conflicted: Presence,
    /// Presence of untracked entries; `Unknown` when the index exceeds `dirty_max_index_size`.
    pub has_untracked: Presence,
}
