//! Run the workspace test suite with the test-only segments available.

use anyhow::{Context, Result};
use xshell::{Shell, cmd};

use crate::workspace;

pub fn run() -> Result<()> {
    let root = workspace::root();
    let sh = Shell::new()?;
    let _dir = sh.push_dir(&root);
    cmd!(
        sh,
        "cargo test --workspace --locked --features p11k-engine/test-segments"
    )
    .run()
    .context("cannot run the workspace tests with test-segments enabled")?;
    cmd!(sh, "cargo test -p p11k-engine --lib --locked")
        .run()
        .context("cannot run the release-config tests without test-segments")?;
    Ok(())
}
