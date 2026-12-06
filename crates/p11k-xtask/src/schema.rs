//! Write the generated configuration schema.

use std::fs;

use anyhow::{Context, Result};
use clap::Args as ClapArgs;

use crate::workspace;

const PATH: &str = "docs/reference/config.schema.json";

#[derive(Debug, ClapArgs)]
pub struct Args {
    /// Compare with the committed file instead of writing it.
    #[arg(long)]
    pub check: bool,
}

pub fn run(args: Args) -> Result<()> {
    let schema = p11k_engine::config::schema::config_schema();
    let mut text =
        serde_json::to_string_pretty(&schema).context("serialize the configuration schema")?;
    text.push('\n');
    let path = workspace::root().join(PATH);
    let path = path.as_path();
    if args.check {
        let committed =
            fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        anyhow::ensure!(
            committed == text,
            "{} is out of date; run `just schema`",
            path.display()
        );
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("create the schema directory {}", parent.display()))?;
    }
    fs::write(path, text).with_context(|| format!("write {}", path.display()))?;
    Ok(())
}
