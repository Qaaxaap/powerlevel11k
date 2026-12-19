//! A non-blocking pipe for signal and worker wakeups.

use std::os::fd::OwnedFd;

use rustix::fs::{OFlags, fcntl_setfl};

/// Create a pipe whose read and write ends are non-blocking.
///
/// `pipe2`/`rustix::pipe::pipe_with` is unavailable on Apple; `fcntl_setfl` works on both
/// platforms.
pub(crate) fn nonblocking_pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let (read, write) = rustix::pipe::pipe()?;
    fcntl_setfl(&read, OFlags::NONBLOCK)?;
    fcntl_setfl(&write, OFlags::NONBLOCK)?;
    Ok((read, write))
}
