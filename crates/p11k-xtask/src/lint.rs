//! Run clippy with the test-only segments compiled in.
//!
//! `test-segments` is additive, so the enabled build lints every default target and the test
//! segments; one pass is a superset of a plain workspace clippy run.

use anyhow::{Context, Result};
use xshell::{Shell, cmd};

use crate::workspace;

pub fn run() -> Result<()> {
    let root = workspace::root();
    let sh = Shell::new()?;
    let _dir = sh.push_dir(&root);
    cmd!(
        sh,
        "cargo clippy --workspace --all-targets --locked --features p11k-engine/test-segments"
    )
    .args(["--", "-D", "warnings"])
    .run()
    .context("clippy failed with test-segments enabled")?;
    Ok(())
}
