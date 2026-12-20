//! Errors returned by the status layer.

use std::path::{Path, PathBuf};

/// A failure that prevented a repository status from being produced.
///
/// A directory that is not inside a working tree is not an error; it is reported as
/// [`crate::QueryOutcome::NotRepository`]. Errors are reserved for an existing repository whose
/// state could not be read, so the engine can hide the segment and retry on the next prompt.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The caller cancelled the query through its cancel callback.
    #[error("cancelled")]
    Cancelled,
    /// A libgit2 operation failed.
    #[error("git error: {0}")]
    Git(#[from] git2::Error),
    /// A filesystem operation failed.
    #[error("i/o error at {}: {source}", path.display())]
    Io {
        /// Path that was being accessed.
        path: PathBuf,
        /// Underlying error.
        source: std::io::Error,
    },
    /// A worker thread panicked. The scan code does not panic on repository contents, so this
    /// only indicates an internal defect.
    #[error("status worker panicked")]
    WorkerPanic,
}

impl Error {
    pub(crate) fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.as_ref().to_path_buf(),
            source,
        }
    }
}

/// Result alias used by this crate.
pub type Result<T> = std::result::Result<T, Error>;
