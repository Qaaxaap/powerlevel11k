//! Test fixture helpers: create real git repositories with the git CLI (the same oracle the
//! engine's users run) and query them through the public API.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

use p11k_gitstatus::{Query, QueryOptions, QueryOutcome, VcsCache, VcsStatus};
use tempfile::TempDir;

pub struct Fixture {
    pub dir: TempDir,
}

impl Fixture {
    pub fn new() -> Self {
        Self::with_init(&[])
    }

    /// Create a fixture whose repository was initialized with extra `git init` arguments, such as
    /// `--object-format=sha256` or `--ref-format=reftable`.
    pub fn with_init(init_args: &[&str]) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path();
        let mut args = vec!["init", "-q", "-b", "main"];
        args.extend_from_slice(init_args);
        git(path, &args);
        git(path, &["config", "user.email", "test@example.com"]);
        git(path, &["config", "user.name", "Test"]);
        git(path, &["config", "commit.gpgsign", "false"]);
        git(path, &["config", "tag.gpgsign", "false"]);
        Self { dir }
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn write(&self, rel: &str, contents: &str) {
        let path = self.dir.path().join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("mkdir");
        }
        std::fs::write(path, contents).expect("write");
    }

    pub fn commit(&self, message: &str) {
        git(self.path(), &["add", "-A"]);
        git(self.path(), &["commit", "-q", "-m", message]);
    }

    pub fn commit_files(&self, files: &[(&str, &str)], message: &str) {
        for (name, contents) in files {
            self.write(name, contents);
        }
        self.commit(message);
    }

    pub fn git(&self, args: &[&str]) -> String {
        git(self.path(), args)
    }
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap_or_else(|e| panic!("git {args:?}: {e}"));
    assert!(
        output.status.success(),
        "git {args:?} failed: {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub fn query(cache: &mut VcsCache, cwd: &Path, options: &QueryOptions) -> Option<VcsStatus> {
    match cache
        .query(&Query {
            cwd,
            options,
            cancel: &|| false,
        })
        .expect("query")
    {
        QueryOutcome::Status(status) => Some(*status),
        QueryOutcome::NotRepository => None,
    }
}

pub fn query_default(cache: &mut VcsCache, cwd: &Path) -> Option<VcsStatus> {
    query(cache, cwd, &QueryOptions::default())
}

/// p10k's generated configurations use unlimited count caps for custom formatters; field tests
/// use the same mode so counts are not truncated at the default cap of one.
pub fn unlimited() -> QueryOptions {
    QueryOptions {
        max_num_staged: -1,
        max_num_unstaged: -1,
        max_num_untracked: -1,
        max_num_conflicted: -1,
        ..QueryOptions::default()
    }
}

pub fn run_git(dir: &Path, args: &[&str]) -> String {
    git(dir, args)
}

pub fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

pub fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}
