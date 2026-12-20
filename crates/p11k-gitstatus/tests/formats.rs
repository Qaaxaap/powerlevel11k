mod common;

use common::{Fixture, git, query, query_default, unlimited};
use p11k_gitstatus::{ObjectFormat, Presence, RefFormat, VcsCache};

#[test]
fn sha256_repository_full_fields() {
    let f = Fixture::with_init(&["--object-format=sha256"]);
    let origin = tempfile::tempdir().unwrap();
    git(
        origin.path(),
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            "--object-format=sha256",
        ],
    );
    f.commit_files(&[("a.txt", "a\n"), ("b.txt", "b\n")], "init");
    f.git(&["remote", "add", "origin", origin.path().to_str().unwrap()]);
    f.git(&["push", "-q", "-u", "origin", "main"]);
    f.git(&["tag", "v1"]);
    f.write("a.txt", "a2\n");
    f.git(&["stash", "push", "-q", "-m", "one"]);
    f.write("a.txt", "a3\n");
    f.commit("ahead");
    f.write("a.txt", "a-dirty\n");
    f.write("b.txt", "b3\n");
    f.git(&["add", "b.txt"]);
    f.write("u.txt", "u\n");
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.object_format, ObjectFormat::Sha256);
    assert_eq!(s.ref_format, RefFormat::Files);
    assert_eq!(s.commit.as_ref().map(String::len), Some(64));
    assert_eq!(s.branch.as_deref(), Some("main"));
    assert_eq!(s.tag, None, "tag points at the old commit");
    assert_eq!(s.stash, 1);
    assert_eq!(s.remote_name.as_deref(), Some("origin"));
    assert_eq!(s.ahead, 1);
    assert_eq!(s.staged, 1);
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.untracked, 1);
    assert_eq!(s.has_staged, Presence::Present);

    // Conflict handling in a SHA-256 repository.
    f.git(&["checkout", "-q", "-b", "side"]);
    f.commit_files(&[("a.txt", "side\n")], "side");
    f.git(&["checkout", "-q", "main"]);
    f.commit_files(&[("a.txt", "main\n")], "main");
    let out = std::process::Command::new("git")
        .args(["merge", "side"])
        .current_dir(f.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.action.as_deref(), Some("merge"));
    assert_eq!(s.conflicted, 1);
    assert_eq!(s.unstaged, 0);
}

#[test]
fn reftable_and_sha256_reftable_repositories() {
    for init_args in [
        vec!["--ref-format=reftable"],
        vec!["--object-format=sha256", "--ref-format=reftable"],
    ] {
        let f = Fixture::with_init(&init_args);
        let origin = tempfile::tempdir().unwrap();
        let mut bare_args = vec!["init", "-q", "--bare", "-b", "main"];
        bare_args.extend_from_slice(&init_args);
        git(origin.path(), &bare_args);
        f.commit_files(&[("a.txt", "a\n")], "init");
        f.git(&["tag", "v1"]);
        f.git(&["remote", "add", "origin", origin.path().to_str().unwrap()]);
        f.git(&["push", "-q", "-u", "origin", "main"]);
        f.write("a.txt", "a2\n");
        f.commit("ahead");
        f.write("a.txt", "dirty\n");
        let mut cache = VcsCache::new();
        let s = query_default(&mut cache, f.path()).expect("status");
        assert_eq!(s.ref_format, RefFormat::Reftable);
        assert_eq!(
            s.object_format,
            if init_args.contains(&"--object-format=sha256") {
                ObjectFormat::Sha256
            } else {
                ObjectFormat::Sha1
            }
        );
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(
            s.commit.as_ref().map(String::len),
            Some(if init_args.contains(&"--object-format=sha256") {
                64
            } else {
                40
            })
        );
        assert_eq!(s.remote_name.as_deref(), Some("origin"));
        assert_eq!(s.ahead, 1);
        assert_eq!(s.unstaged, 1);
        assert_eq!(s.tag, None, "v1 is not at HEAD");
        // A stash on reftable.
        f.git(&["stash", "push", "-q", "-m", "one"]);
        let s = query_default(&mut cache, f.path()).expect("status");
        assert_eq!(s.stash, 1);
        assert_eq!(s.unstaged, 0);
    }
}

#[test]
fn worktree_config_extension_is_honoured() {
    let f = Fixture::with_init(&[]);
    let origin = tempfile::tempdir().unwrap();
    git(origin.path(), &["init", "-q", "--bare", "-b", "main"]);
    f.commit_files(&[("a.txt", "a\n")], "init");
    f.git(&["remote", "add", "origin", origin.path().to_str().unwrap()]);
    f.git(&["push", "-q", "-u", "origin", "main"]);
    f.git(&["config", "extensions.worktreeConfig", "true"]);
    // Store the tracking configuration in the worktree config, not the shared config, and remove
    // it from the shared config. A libgit2 that does not read extensions.worktreeConfig would
    // lose the upstream fields.
    f.git(&["config", "--worktree", "branch.main.remote", "origin"]);
    f.git(&[
        "config",
        "--worktree",
        "branch.main.merge",
        "refs/heads/main",
    ]);
    f.git(&["config", "--unset", "branch.main.remote"]);
    f.git(&["config", "--unset", "branch.main.merge"]);
    f.write("a.txt", "a2\n");
    f.commit("ahead");
    let mut cache = VcsCache::new();
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.remote_name.as_deref(), Some("origin"));
    assert_eq!(s.remote_branch.as_deref(), Some("main"));
    assert_eq!(s.ahead, 1);
}

#[test]
fn sha256_and_reftable_unborn() {
    for init_args in [
        vec!["--object-format=sha256"],
        vec!["--ref-format=reftable"],
        vec!["--object-format=sha256", "--ref-format=reftable"],
    ] {
        let f = Fixture::with_init(&init_args);
        f.write("u.txt", "u\n");
        let mut cache = VcsCache::new();
        let s = query_default(&mut cache, f.path()).expect("status");
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.commit, None);
        assert_eq!(s.untracked, 1);
        assert_eq!(s.index_size, 0);
        assert_eq!(
            s.ref_format,
            if init_args.contains(&"--ref-format=reftable") {
                RefFormat::Reftable
            } else {
                RefFormat::Files
            }
        );
    }
}
