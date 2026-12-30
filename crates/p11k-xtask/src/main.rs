//! Build and release tasks for p11k.
//!
//! `cargo xtask` reaches this crate through the alias in `.cargo/config.toml`. Every task the
//! CI runs has a matching recipe in `justfile`, so the same implementation runs on a developer
//! machine and on a runner.

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};

mod commit_msg;
mod dist;
mod i18n;
mod lint;
mod msrv;
mod release;
mod schema;
mod target;
mod test;
mod test_root;
mod workspace;

#[derive(Debug, Parser)]
#[command(version, about = "Build and release tasks for p11k")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Build one target's release artifacts into target/dist
    Dist(dist::DistArgs),
    /// Merge the checksums and dependency lists of every built target
    Assemble(dist::AssembleArgs),
    /// Check Conventional Commit subjects
    CommitMsg(commit_msg::Args),
    /// Lint the workspace with the test-only segments compiled in
    Lint,
    /// Check the workspace with the MSRV the manifest declares
    Msrv,
    /// Check a release tag against the manifest and CHANGELOG.md
    ReleaseCheck(release::Args),
    /// Write or check the generated configuration schema
    Schema(schema::Args),
    /// Run the workspace tests, then the root-required tests when elevation is available
    Test,
    /// Run the root-required tests with temporary privilege elevation
    TestRoot,
}

fn main() -> Result<()> {
    i18n::init();
    let command = Cli::parse().command;
    if matches!(command, Commands::Test | Commands::TestRoot)
        && rustix::process::geteuid().as_raw() == 0
    {
        bail!("{}", i18n::t("xtask-test-root-refuse-root"));
    }
    match command {
        Commands::Dist(args) => dist::run(args),
        Commands::Assemble(args) => dist::assemble(args),
        Commands::CommitMsg(args) => commit_msg::run(args),
        Commands::Lint => lint::run(),
        Commands::Msrv => msrv::run(),
        Commands::ReleaseCheck(args) => release::run(args),
        Commands::Schema(args) => schema::run(args),
        Commands::Test => {
            test::run()?;
            test_root::run()
        }
        Commands::TestRoot => test_root::run(),
    }
}
