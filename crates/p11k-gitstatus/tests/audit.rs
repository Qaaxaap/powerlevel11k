mod common;

#[cfg(not(target_os = "macos"))]
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::symlink;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{Fixture, git, query, query_default, unlimited};
use filetime::{FileTime, set_file_mtime};
use p11k_gitstatus::{Error, Query, QueryOptions, VcsCache};

#[test]
fn same_size_same_mtime_content_change_is_detected_through_ctime() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a1\n"), ("other.txt", "o\n")], "init");
    let path = f.path().join("a.txt");
    let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
    let ft = FileTime::from_last_modification_time(&std::fs::metadata(&path).unwrap());
    // Same size, mtime restored to the index entry's mtime; only ctime changes.
    std::fs::write(&path, "a2\n").unwrap();
    set_file_mtime(&path, ft).unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        mtime,
        "mtime restored"
    );
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(
        s.unstaged, 1,
        "ctime mismatch must force content confirmation"
    );
}

#[test]
fn attributes_change_invalidates_verified_content() {
    let f = Fixture::new();
    f.write(".gitattributes", "*.txt text eol=crlf\n");
    f.write("a.txt", "one\ntwo\n");
    f.commit("init");
    std::fs::remove_file(f.path().join("a.txt")).unwrap();
    f.git(&["checkout", "--", "a.txt"]);
    assert!(
        std::fs::read(f.path().join("a.txt"))
            .unwrap()
            .contains(&b'\r')
    );
    let copy = tempfile::tempdir().unwrap();
    let dst = copy.path().join("repo");
    assert!(
        std::process::Command::new("cp")
            .args(["-a", f.path().to_str().unwrap(), dst.to_str().unwrap()])
            .status()
            .unwrap()
            .success()
    );
    let mut cache = VcsCache::new();
    let s = query(&mut cache, &dst, &unlimited()).expect("status");
    assert_eq!(s.unstaged, 0, "filtered content matches the index blob");
    // Drop the CRLF normalization. The worktree file is still CRLF, the index blob LF, so the
    // file becomes dirty; the verified-content cache from the previous query must be cleared.
    std::fs::write(dst.join(".gitattributes"), "*.txt -text\n").unwrap();
    let s = query(&mut cache, &dst, &unlimited()).expect("status");
    assert_eq!(
        s.unstaged, 2,
        "attributes file and a.txt are both dirty: {}",
        s.unstaged
    );
    assert_eq!(s.unstaged_deleted, 0);
}

#[test]
fn nested_gitattributes_change_invalidates_verified_content() {
    let f = Fixture::new();
    f.write("dir/.gitattributes", "*.txt text eol=crlf\n");
    f.write("dir/a.txt", "one\n");
    f.commit("init");
    std::fs::remove_file(f.path().join("dir/a.txt")).unwrap();
    f.git(&["checkout", "--", "dir/a.txt"]);
    let copy = tempfile::tempdir().unwrap();
    let dst = copy.path().join("repo");
    assert!(
        std::process::Command::new("cp")
            .args(["-a", f.path().to_str().unwrap(), dst.to_str().unwrap()])
            .status()
            .unwrap()
            .success()
    );
    let mut cache = VcsCache::new();
    let s = query(&mut cache, &dst, &unlimited()).expect("status");
    assert_eq!(s.unstaged, 0);
    std::fs::write(dst.join("dir/.gitattributes"), "*.txt -text\n").unwrap();
    let s = query(&mut cache, &dst, &unlimited()).expect("status");
    assert_eq!(
        s.unstaged, 2,
        "nested attributes file and a.txt are both dirty"
    );
}

#[test]
fn removed_and_recreated_repository_gets_a_fresh_handle() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("repo");
    std::fs::create_dir_all(&path).unwrap();
    git(&path, &["init", "-q", "-b", "main"]);
    git(&path, &["config", "user.email", "t@t"]);
    git(&path, &["config", "user.name", "t"]);
    std::fs::write(path.join("a.txt"), "one\n").unwrap();
    git(&path, &["add", "a.txt"]);
    git(&path, &["commit", "-q", "-m", "one"]);
    let mut cache = VcsCache::new();
    let first = query_default(&mut cache, &path).expect("first");
    // Delete and recreate at the same path; the gitdir path key is unchanged but its inode is
    // new. Reusing the old libgit2 handle would return the old commit or fail.
    std::fs::remove_dir_all(&path).unwrap();
    assert!(query_default(&mut cache, &path).is_none());
    std::fs::create_dir_all(&path).unwrap();
    git(&path, &["init", "-q", "-b", "main"]);
    git(&path, &["config", "user.email", "t@t"]);
    git(&path, &["config", "user.name", "t"]);
    std::fs::write(path.join("b.txt"), "two\n").unwrap();
    git(&path, &["add", "b.txt"]);
    git(&path, &["commit", "-q", "-m", "two"]);
    let second = query_default(&mut cache, &path).expect("second");
    assert_ne!(first.commit, second.commit);
    assert_eq!(second.index_size, 1);
    assert_eq!(second.branch.as_deref(), Some("main"));
}

#[test]
fn resident_cache_is_bounded() {
    let mut fixtures = Vec::new();
    let mut cache = VcsCache::new();
    for i in 0..10 {
        let f = Fixture::new();
        f.commit_files(&[("a.txt", "a\n")], &format!("init {i}"));
        let _ = query_default(&mut cache, f.path()).expect("status");
        fixtures.push(f);
    }
    assert!(cache.len() <= 8, "cache len {}", cache.len());
    // Re-querying can always reopen an evicted repository.
    let oldest = query_default(&mut cache, fixtures[0].path()).expect("oldest");
    assert_eq!(oldest.branch.as_deref(), Some("main"));
    assert!(cache.len() <= 8);
}

#[test]
fn cancellation_during_scan_returns_cancelled() {
    let f = Fixture::new();
    let files: Vec<(String, String)> = (0..300)
        .map(|i| (format!("f{i}.txt"), format!("contents {i}\n")))
        .collect();
    for (name, contents) in &files {
        f.write(name, contents);
    }
    f.commit("init");
    let calls = AtomicUsize::new(0);
    let cancel = || calls.fetch_add(1, Ordering::Relaxed) >= 3;
    let opts = unlimited();
    let mut cache = VcsCache::new();
    let err = cache
        .query(&Query {
            cwd: f.path(),
            options: &opts,
            cancel: &cancel,
        })
        .expect_err("cancelled");
    assert!(matches!(err, Error::Cancelled));
    assert!(calls.load(Ordering::Relaxed) >= 3);
}

#[test]
fn corrupt_index_is_an_error_not_a_panic() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    std::fs::write(f.path().join(".git/index"), b"not an index").unwrap();
    let mut cache = VcsCache::new();
    let err = cache
        .query(&Query {
            cwd: f.path(),
            options: &unlimited(),
            cancel: &|| false,
        })
        .expect_err("corrupt index");
    assert!(matches!(err, Error::Git(_) | Error::Io { .. }), "{err:?}");
}

#[test]
fn skip_worktree_and_assume_unchanged_missing_files_are_ignored() {
    let f = Fixture::new();
    f.commit_files(
        &[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")],
        "init",
    );
    f.git(&["update-index", "--skip-worktree", "a.txt"]);
    f.git(&["update-index", "--assume-unchanged", "b.txt"]);
    std::fs::remove_file(f.path().join("a.txt")).unwrap();
    std::fs::remove_file(f.path().join("b.txt")).unwrap();
    std::fs::remove_file(f.path().join("c.txt")).unwrap();
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.staged, 0);
    assert_eq!(s.unstaged, 1, "only c.txt is a normal tracked deletion");
    assert_eq!(s.unstaged_deleted, 1);
    assert_eq!(s.skip_worktree, 1);
    assert_eq!(s.assume_unchanged, 1);
}

#[test]
fn file_and_symlink_typechange_is_unstaged() {
    let f = Fixture::new();
    f.commit_files(&[("target.txt", "target\n")], "init");
    symlink("target.txt", f.path().join("link")).unwrap();
    f.git(&["add", "link"]);
    f.git(&["commit", "-q", "-m", "link"]);
    let mut cache = VcsCache::new();
    assert_eq!(
        query(&mut cache, f.path(), &unlimited())
            .expect("status")
            .unstaged,
        0
    );
    // Replace the symlink with a regular file whose bytes equal the link target: the content
    // hash matches the index blob, but the mode is a typechange.
    std::fs::remove_file(f.path().join("link")).unwrap();
    std::fs::write(f.path().join("link"), "target.txt").unwrap();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.unstaged, 1, "symlink replaced by a regular file");
    // And replace it with a symlink again after committing the regular file.
    f.git(&["add", "link"]);
    f.git(&["commit", "-q", "-m", "regular"]);
    std::fs::remove_file(f.path().join("link")).unwrap();
    symlink("target.txt", f.path().join("link")).unwrap();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.unstaged, 1, "regular file replaced by a symlink");
}

#[test]
fn core_symlinks_false_matches_a_regular_file_with_link_contents() {
    let f = Fixture::new();
    f.commit_files(&[("target.txt", "target\n")], "init");
    symlink("target.txt", f.path().join("link")).unwrap();
    f.git(&["add", "link"]);
    f.git(&["commit", "-q", "-m", "link"]);
    f.git(&["config", "core.symlinks", "false"]);
    std::fs::remove_file(f.path().join("link")).unwrap();
    std::fs::write(f.path().join("link"), "target.txt").unwrap();
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(
        s.unstaged, 0,
        "a regular file with the link target text is the checkout form"
    );
}

#[test]
fn core_ignorecase_matches_case_differing_worktree_name() {
    let f = Fixture::new();
    f.commit_files(&[("File.txt", "f\n")], "init");
    f.git(&["config", "core.ignorecase", "true"]);
    // On a case-sensitive filesystem renaming the worktree file creates a readdir name that
    // differs in case from the index. On macOS the same rename is a no-op for stat. Either way
    // the case-insensitive name join must not report a new untracked entry.
    std::fs::rename(f.path().join("File.txt"), f.path().join("file.txt")).unwrap();
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(
        s.untracked, 0,
        "core.ignorecase treats the name as the tracked file"
    );
}

#[test]
fn nested_gitignore_negation_and_untracked_directory_ignore() {
    let f = Fixture::new();
    f.write(".gitignore", "dir/*\n!dir/keep\n");
    f.commit("ignore rules");
    f.write("dir/other", "ignored\n");
    f.write("dir/keep", "kept\n");
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 1, "dir folds to one entry");
    let opts = QueryOptions {
        recurse_untracked_dirs: true,
        ..unlimited()
    };
    let s = query(&mut cache, f.path(), &opts).expect("status");
    assert_eq!(s.untracked, 1, "only dir/keep is unignored");
    // An untracked directory whose own .gitignore hides everything still counts as nothing.
    f.write("u/.gitignore", "*\n");
    f.write("u/a", "ignored\n");
    let s = query(&mut cache, f.path(), &opts).expect("status");
    assert_eq!(s.untracked, 1, "u/ has no unignored content");
    f.write("u/keep", "x\n");
    f.write("u/.gitignore", "*\n!keep\n");
    let s = query(&mut cache, f.path(), &opts).expect("status");
    assert_eq!(s.untracked, 2);
}

#[test]
fn rebase_action_includes_progress() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "base\n")], "base");
    f.git(&["checkout", "-q", "-b", "side"]);
    f.write("a.txt", "side\n");
    f.commit("side");
    f.git(&["checkout", "-q", "main"]);
    f.write("a.txt", "main\n");
    f.commit("main");
    f.git(&["checkout", "-q", "side"]);
    let out = std::process::Command::new("git")
        .args(["rebase", "main"])
        .current_dir(f.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let mut cache = VcsCache::new();
    let s = query_default(&mut cache, f.path()).expect("status");
    let action = s.action.expect("rebase action");
    assert!(action.starts_with("rebase"), "action was {action:?}");
    assert!(action.contains('/'), "progress suffix missing: {action:?}");
    f.git(&["rebase", "--abort"]);
}

#[test]
fn ahead_behind_refresh_with_same_cache() {
    let f = Fixture::new();
    let origin = tempfile::tempdir().unwrap();
    git(origin.path(), &["init", "-q", "--bare", "-b", "main"]);
    f.commit_files(&[("a.txt", "a\n")], "init");
    f.git(&["remote", "add", "origin", origin.path().to_str().unwrap()]);
    f.git(&["push", "-q", "-u", "origin", "main"]);
    let mut cache = VcsCache::new();
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!((s.ahead, s.behind), (0, 0));
    f.commit_files(&[("a.txt", "a2\n")], "ahead");
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!((s.ahead, s.behind), (1, 0));
    f.git(&["push", "-q", "origin", "main"]);
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!((s.ahead, s.behind), (0, 0));
    // Another clone adds a commit; fetching updates the tracking ref.
    let other = tempfile::tempdir().unwrap();
    git(
        other.path(),
        &["clone", "-q", origin.path().to_str().unwrap(), "."],
    );
    git(other.path(), &["config", "user.email", "t@t"]);
    git(other.path(), &["config", "user.name", "t"]);
    std::fs::write(other.path().join("a.txt"), "behind\n").unwrap();
    git(other.path(), &["add", "a.txt"]);
    git(other.path(), &["commit", "-q", "-m", "behind"]);
    git(other.path(), &["push", "-q", "origin", "main"]);
    f.git(&["fetch", "-q", "origin"]);
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!((s.ahead, s.behind), (0, 1));
}

#[cfg(not(target_os = "macos"))] // APFS rejects non-UTF-8 filenames with EILSEQ.
#[test]
fn non_utf8_tracked_path_can_be_dirty() {
    let f = Fixture::new();
    f.commit_files(&[("tracked.txt", "t\n")], "init");
    let bad = std::ffi::OsString::from_vec(vec![b'b', b'a', b'd', 0xff, b'.', b't', b'x', b't']);
    std::fs::write(f.path().join(&bad), "one\n").unwrap();
    let out = std::process::Command::new("git")
        .args(["add", "--"])
        .arg(&bad)
        .current_dir(f.path())
        .output()
        .unwrap();
    assert!(out.status.success());
    let out = std::process::Command::new("git")
        .args(["commit", "-q", "-m", "bad"])
        .current_dir(f.path())
        .output()
        .unwrap();
    assert!(out.status.success());
    std::fs::write(f.path().join(&bad), "two\n").unwrap();
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.unstaged, 1);
}
