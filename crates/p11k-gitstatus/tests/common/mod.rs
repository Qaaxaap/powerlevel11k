//! Test-only environment isolation for the git child process.

use std::path::Path;
use std::process::{Command, Output};

/// Run git with only the repository's own configuration. The developer's global/system config
/// (`commit.gpgsign`, `status.showUntrackedFiles`, hooks, aliases, etc.) must not change test
/// repositories or their commit metadata.
pub(crate) fn git(dir: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").expect("PATH is set"))
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .output()
        .expect("git runs")
}
