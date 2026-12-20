//! Repository discovery from the prompt environment: `GIT_DIR` and `GIT_WORK_TREE`.
//!
//! The expectations follow git's own setup rules: `GIT_DIR` opens that directory without an
//! upward search, `GIT_WORK_TREE` overrides the work tree, and with `GIT_DIR` alone the current
//! directory is the work tree root (including when it is a subdirectory of the repository). A
//! bare repository has no work tree and is not a repository unless `GIT_WORK_TREE` names one.

mod common;

use std::path::Path;

use common::{Fixture, git, query};
use p11k_gitstatus::{QueryOptions, VcsCache};

fn env_options(git_dir: Option<&Path>, work_tree: Option<&Path>) -> QueryOptions {
    QueryOptions {
        git_dir: git_dir.map(Path::to_path_buf),
        work_tree: work_tree.map(Path::to_path_buf),
        ..common::unlimited()
    }
}

fn status(cache: &mut VcsCache, cwd: &Path, options: &QueryOptions) -> p11k_gitstatus::VcsStatus {
    query(cache, cwd, options).expect("status")
}

#[test]
fn git_dir_absolute_uses_cwd_as_worktree() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    let other = tempfile::tempdir().unwrap();
    // Same content in the new work tree: the repository is clean.
    std::fs::write(other.path().join("a.txt"), "a\n").unwrap();
    let git_dir = f.path().join(".git");
    let opts = env_options(Some(&git_dir), None);
    let mut cache = VcsCache::new();
    let s = status(&mut cache, other.path(), &opts);
    assert_eq!(s.branch.as_deref(), Some("main"));
    assert_eq!(s.index_size, 1);
    assert_eq!(s.unstaged, 0);
    assert_eq!(s.untracked, 0);
    assert_eq!(
        s.workdir,
        other.path().canonicalize().expect("canonical cwd"),
        "GIT_DIR without GIT_WORK_TREE makes cwd the work tree"
    );
    std::fs::write(other.path().join("new.txt"), "new\n").unwrap();
    std::fs::write(other.path().join("a.txt"), "changed\n").unwrap();
    let s = status(&mut cache, other.path(), &opts);
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.unstaged_deleted, 0);
    assert_eq!(s.untracked, 1);
}

#[test]
fn git_dir_relative_to_cwd() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    std::fs::rename(f.path(), &repo).unwrap();
    let work = root.path().join("work");
    std::fs::create_dir(&work).unwrap();
    std::fs::write(work.join("a.txt"), "a\n").unwrap();
    let relative = Path::new("../repo/.git");
    let opts = env_options(Some(relative), None);
    let mut cache = VcsCache::new();
    // The relative GIT_DIR is resolved against cwd, not the engine or process directory.
    let s = status(&mut cache, &work, &opts);
    assert_eq!(s.branch.as_deref(), Some("main"));
    assert_eq!(s.unstaged, 0);
    assert_eq!(s.workdir, work.canonicalize().unwrap());
}

#[test]
fn git_work_tree_overrides_the_worktree() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n"), ("b.txt", "b\n")], "init");
    let other = tempfile::tempdir().unwrap();
    let git_dir = f.path().join(".git");
    let opts = env_options(Some(&git_dir), Some(f.path()));
    let mut cache = VcsCache::new();
    let s = status(&mut cache, other.path(), &opts);
    assert_eq!(s.workdir, f.path().canonicalize().unwrap());
    assert_eq!(s.branch.as_deref(), Some("main"));
    assert_eq!(s.staged, 0);
    assert_eq!(s.unstaged, 0);
    assert_eq!(s.untracked, 0);
    // The override is honoured even though cwd is empty.
    std::fs::write(f.path().join("a.txt"), "changed\n").unwrap();
    let s = status(&mut cache, other.path(), &opts);
    assert_eq!(s.unstaged, 1);
    // And the explicit work tree is what gets scanned.
    std::fs::write(other.path().join("a.txt"), "a\n").unwrap();
    let s = status(&mut cache, other.path(), &opts);
    assert_eq!(s.unstaged, 1);
}

#[test]
fn git_work_tree_without_git_dir_overrides_the_discovered_worktree() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    let other = tempfile::tempdir().unwrap();
    // Discovery starts at cwd inside the repository; GIT_WORK_TREE then replaces its work tree.
    let opts = env_options(None, Some(other.path()));
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &opts);
    assert_eq!(s.workdir, other.path().canonicalize().unwrap());
    assert_eq!(
        s.unstaged, 1,
        "a.txt is missing from the overridden work tree"
    );
    assert_eq!(s.unstaged_deleted, 1);
    // Outside a repository, GIT_WORK_TREE alone does not make a repository discoverable.
    let opts = env_options(None, Some(f.path()));
    assert!(query(&mut cache, other.path(), &opts).is_none());
}

#[test]
fn git_dir_with_cwd_subdirectory_uses_cwd_as_worktree_like_git() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n"), ("sub/b.txt", "b\n")], "init");
    let sub = f.path().join("sub");
    let opts = env_options(Some(Path::new("../.git")), None);
    let mut cache = VcsCache::new();
    let s = status(&mut cache, &sub, &opts);
    assert_eq!(s.workdir, sub.canonicalize().unwrap());
    // Index paths a.txt and sub/b.txt are both outside this work tree; b.txt is untracked here.
    assert_eq!(s.unstaged, 2);
    assert_eq!(s.unstaged_deleted, 2);
    assert_eq!(s.untracked, 1);
}

#[test]
fn invalid_git_dir_is_not_a_repository() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    let missing = f.path().join("does-not-exist");
    let mut cache = VcsCache::new();
    assert!(query(&mut cache, f.path(), &env_options(Some(&missing), None)).is_none());
    let file = f.path().join("a.txt");
    assert!(query(&mut cache, f.path(), &env_options(Some(&file), None)).is_none());
}

#[test]
fn bare_git_dir_is_not_a_repository_without_a_worktree() {
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("bare.git");
    git(
        root.path(),
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    let mut cache = VcsCache::new();
    assert!(query(&mut cache, root.path(), &env_options(Some(&bare), None)).is_none());
}

#[test]
fn bare_git_dir_with_explicit_worktree_is_scanned() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("bare.git");
    git(
        f.path(),
        &[
            "clone",
            "-q",
            "--bare",
            f.path().to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
    let work = root.path().join("work");
    std::fs::create_dir(&work).unwrap();
    std::fs::write(work.join("a.txt"), "a\n").unwrap();
    std::fs::write(work.join("new.txt"), "new\n").unwrap();
    let opts = env_options(Some(&bare), Some(&work));
    let mut cache = VcsCache::new();
    let s = status(&mut cache, &work, &opts);
    assert_eq!(s.workdir, work.canonicalize().unwrap());
    assert_eq!(s.branch.as_deref(), Some("main"));
    // A bare repository has no index. Compared with HEAD, a.txt is a staged deletion; in the
    // work tree both a.txt and new.txt are untracked, matching git's porcelain output.
    assert_eq!(s.index_size, 0);
    assert_eq!(s.staged, 1);
    assert_eq!(s.untracked, 2);
}

#[test]
fn linked_worktree_git_dir_with_work_tree() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    let root = tempfile::tempdir().unwrap();
    let wt = root.path().join("linked");
    f.git(&["worktree", "add", "-q", "-b", "wt", wt.to_str().unwrap()]);
    let git_dir = f.path().join(".git/worktrees/linked");
    let opts = env_options(Some(&git_dir), Some(&wt));
    let mut cache = VcsCache::new();
    let s = status(&mut cache, root.path(), &opts);
    assert_eq!(s.branch.as_deref(), Some("wt"));
    assert!(s.linked_worktree);
    assert_eq!(s.workdir, wt.canonicalize().unwrap());
    assert_eq!(s.unstaged, 0);
    std::fs::write(wt.join("a.txt"), "changed\n").unwrap();
    let s = status(&mut cache, root.path(), &opts);
    assert_eq!(s.unstaged, 1);
}

#[test]
fn cache_switches_worktrees_for_the_same_git_dir() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    let root = tempfile::tempdir().unwrap();
    let w1 = root.path().join("w1");
    let w2 = root.path().join("w2");
    std::fs::create_dir(&w1).unwrap();
    std::fs::create_dir(&w2).unwrap();
    std::fs::write(w1.join("a.txt"), "a\n").unwrap();
    std::fs::write(w2.join("a.txt"), "a\n").unwrap();
    std::fs::write(w2.join("extra.txt"), "extra\n").unwrap();
    let git_dir = f.path().join(".git");
    let mut cache = VcsCache::new();
    let mut s = status(&mut cache, &w1, &env_options(Some(&git_dir), Some(&w1)));
    assert_eq!(s.untracked, 0);
    assert_eq!(s.workdir, w1.canonicalize().unwrap());
    s = status(&mut cache, &w2, &env_options(Some(&git_dir), Some(&w2)));
    assert_eq!(s.untracked, 1);
    assert_eq!(s.workdir, w2.canonicalize().unwrap());
    s = status(&mut cache, &w1, &env_options(Some(&git_dir), Some(&w1)));
    assert_eq!(s.untracked, 0);
    assert_eq!(s.workdir, w1.canonicalize().unwrap());
}
