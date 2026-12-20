//! Instruction-count benchmark of `VcsCache::query`, measured with Callgrind.
//!
//! Callgrind counts user-space instructions under deterministic emulation, so the counts do not
//! move with CPU load, frequency or cache pressure. Use this harness to judge whether a change
//! made the call faster or slower, and the criterion harness for wall-clock milliseconds.
//!
//! The fixture is pinned (`git init -b main`, fixed author and committer dates), so repeated runs
//! measure the same commit. The 50-file cases repeat exactly; the 5000-file case moves slightly
//! between runs because `readdir` order depends on the file system. Treat differences below 0.1%
//! as noise.
//!
//! The devShell provides both Valgrind and the runner (`just bench-iai`). Outside Nix:
//!
//! ```text
//! cargo install iai-callgrind-runner --version 0.16.2   # must match iai-callgrind in Cargo.toml
//! # plus your distribution's valgrind package
//! ```

mod common;

use std::hint::black_box;

use iai_callgrind::{library_benchmark, library_benchmark_group, main};

use common::Prepared;

#[library_benchmark]
#[bench::clean_small(Prepared::new("clean-small", 50, false))]
#[bench::dirty_small(Prepared::new("dirty-small", 50, true))]
#[bench::clean_large(Prepared::new("clean-large", 5000, false))]
fn query(mut prepared: Prepared) -> p11k_gitstatus::VcsStatus {
    black_box(prepared.query())
}

library_benchmark_group!(
    name = query_group;
    benchmarks = query
);

main!(library_benchmark_groups = query_group);
