//! In-process git status and repository fields for p11k's VCS segment.
//!
//! This crate replaces the old gitstatusd-compatible daemon: it has no protocol, no daemon and no
//! command-line options. One [`VcsCache`] lives in the engine worker and answers blocking
//! [`VcsCache::query`] calls from the prompt's working directory. The returned [`VcsStatus`]
//! carries the full data set behind p10k's git VCS segment (including action, tags, stash, push
//! remote and index flags) plus p11k's extras such as object/ref format and unknown-count
//! presence. The crate supports SHA-256 and reftable through libgit2 2.0.
//!
//! Discovery follows the shell's prompt-time environment when the engine passes `GIT_DIR` or
//! `GIT_WORK_TREE` in [`QueryOptions`]; otherwise it searches upward from the prompt directory.
//! The scan is read-only: it reads `.git/index` and the worktree, never writes the index or the
//! worktree. Worktree counts are computed by a custom stat/readdir scanner with per-directory
//! untracked caches and content confirmation; libgit2 is used for repository plumbing and for
//! content hashes with its built-in eol/ident filters, not for its status API. External clean
//! filters (`filter.<name>.clean`) are not executed, matching p10k/gitstatusd's libgit2
//! limitation. Split indexes (`link` extension) and sparse indexes (`sdir` extension) are
//! rejected with an error by libgit2; the engine hides the segment rather than reporting a
//! partial status.
//!
//! ```no_run
//! use p11k_gitstatus::{Query, QueryOptions, VcsCache};
//!
//! let mut cache = VcsCache::new();
//! let options = QueryOptions::default();
//! let query = Query {
//!     cwd: std::path::Path::new("."),
//!     options: &options,
//!     cancel: &|| false,
//! };
//! if let Ok(p11k_gitstatus::QueryOutcome::Status(status)) = cache.query(&query) {
//!     println!("{}", status.branch.unwrap_or_default());
//! }
//! ```

mod error;
mod fields;
mod git;
mod index;
mod options;
mod repo;
mod scan;
mod staged;
mod sys;

pub use error::{Error, Result};
pub use fields::{ObjectFormat, Presence, RefFormat, VcsStatus};
pub use options::QueryOptions;
pub use repo::{Query, QueryOutcome, VcsCache};
