//! Run the workspace test suite with the test-only segments available.

use anyhow::{Context, Result};
use xshell::{Shell, cmd};

use crate::workspace;

pub fn run() -> Result<()> {
    let root = workspace::root();
    let sh = Shell::new()?;
    let _dir = sh.push_dir(&root);
    let mut command = cmd!(
        sh,
        "cargo test --workspace --locked --features p11k-engine/test-segments"
    );
    // The gitstatus crate is a placeholder for the VCS rewrite and does not build on macOS yet.
    if cfg!(target_os = "macos") {
        command = command.arg("--exclude").arg("p11k-gitstatus");
    }
    command
        .run()
        .context("cannot run the workspace tests with test-segments enabled")?;
    Ok(())
}
