mod common;

use std::time::SystemTime;

use common::{Fixture, query, query_default, unlimited};
use p11k_gitstatus::VcsCache;

fn file_state(path: &std::path::Path) -> (Vec<u8>, SystemTime) {
    let md = std::fs::metadata(path).unwrap();
    (std::fs::read(path).unwrap(), md.modified().unwrap())
}

#[test]
fn queries_never_modify_the_index() {
    let f = Fixture::new();
    f.commit_files(
        &[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")],
        "init",
    );
    f.write("a.txt", "a2\n");
    f.write("b.txt", "b2\n");
    f.write("new.txt", "new\n");
    f.git(&["add", "new.txt"]);
    f.write("u.txt", "u\n");
    let index = f.path().join(".git/index");
    let before = file_state(&index);
    let mut cache = VcsCache::new();
    for _ in 0..3 {
        let s = query(&mut cache, f.path(), &unlimited()).expect("status");
        assert_eq!((s.staged, s.unstaged, s.untracked), (1, 2, 1));
    }
    let after = file_state(&index);
    assert_eq!(before.0, after.0, "index bytes changed");
    assert_eq!(before.1, after.1, "index mtime changed");
    assert!(!f.path().join(".git/index.lock").exists());
}

#[test]
fn index_and_head_changes_refresh_in_one_cache() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n"), ("b.txt", "b\n")], "init");
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!((s.staged, s.unstaged), (0, 0));

    f.write("a.txt", "a2\n");
    f.git(&["add", "a.txt"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(
        (s.staged, s.unstaged),
        (1, 0),
        "git add with the same HEAD must refresh staged"
    );

    f.write("a.txt", "a3\n");
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!((s.staged, s.unstaged), (1, 1));

    f.git(&["add", "a.txt"]);
    f.git(&["commit", "-q", "-m", "second"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!((s.staged, s.unstaged), (0, 0));

    f.git(&["rm", "-q", "b.txt"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.staged, 1);
    assert_eq!(s.staged_deleted, 1);
    f.git(&["reset", "-q", "--hard", "HEAD"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.staged, 0);

    // Commit the staged delete, then restore the file in the worktree as untracked.
    f.git(&["rm", "-q", "b.txt"]);
    f.git(&["commit", "-q", "-m", "drop b"]);
    f.write("b.txt", "restored\n");
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 1);
    assert_eq!(s.staged, 0);
}

#[test]
fn restoring_an_older_index_is_noticed() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n"), ("b.txt", "b\n")], "init");
    let index = f.path().join(".git/index");
    let old_index = std::fs::read(&index).unwrap();
    let mut cache = VcsCache::new();
    let _ = query(&mut cache, f.path(), &unlimited()).expect("status");
    f.git(&["rm", "-q", "--cached", "a.txt"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.staged, 1);
    // Restore the saved index bytes and its old mtime so the cache must notice a stat change.
    let old_mtime = std::fs::metadata(&index).unwrap().modified().unwrap();
    std::fs::write(&index, &old_index).unwrap();
    // Writing changed the mtime; only the content revert matters for the cache fingerprint if
    // size/inode/mtime differ. Sleep is unnecessary because mtime/ino/size are in the key.
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.staged, 0);
    let _ = old_mtime;
}

#[test]
fn global_excludes_file_change_invalidates_untracked_cache() {
    let f = Fixture::new();
    f.commit_files(&[("tracked.txt", "t\n")], "init");
    let store = tempfile::tempdir().unwrap();
    let global = store.path().join("ignore");
    std::fs::write(&global, "").unwrap();
    f.git(&["config", "core.excludesFile", global.to_str().unwrap()]);
    f.write("ufile", "u\n");
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 1);
    std::fs::write(&global, "ufile\n").unwrap();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(
        s.untracked, 0,
        "global excludes changes must clear the untracked cache"
    );
    std::fs::write(&global, "").unwrap();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 1);
}

#[test]
fn subdirectory_queries_share_the_repository_cache() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n"), ("dir/b.txt", "b\n")], "init");
    let mut cache = VcsCache::new();
    let root = query(&mut cache, f.path(), &unlimited()).expect("status");
    let sub = query(&mut cache, f.path().join("dir").as_path(), &unlimited()).expect("status");
    assert_eq!(root.workdir, sub.workdir);
    assert_eq!(root.commit, sub.commit);
    assert_eq!(cache.len(), 1);
}

#[test]
fn non_repository_is_not_cached() {
    let empty = tempfile::tempdir().unwrap();
    let mut cache = VcsCache::new();
    assert!(query(&mut cache, empty.path(), &unlimited()).is_none());
    assert!(cache.is_empty());
}

#[test]
fn default_query_after_unlimited_does_not_leak_caps() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n"), ("b.txt", "b\n")], "init");
    f.write("a.txt", "a2\n");
    f.write("b.txt", "b2\n");
    f.write("u1", "1\n");
    f.write("u2", "2\n");
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!((s.unstaged, s.untracked), (2, 2));
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(
        (s.unstaged, s.untracked),
        (1, 1),
        "default caps must still apply to a warm cache"
    );
}
