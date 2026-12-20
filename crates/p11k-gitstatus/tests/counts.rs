mod common;

#[cfg(not(target_os = "macos"))]
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::symlink;

use common::{Fixture, git, query, query_default, unlimited};
use p11k_gitstatus::{Presence, QueryOptions, VcsCache};

fn caps(staged: i64, unstaged: i64, untracked: i64, conflicted: i64) -> QueryOptions {
    QueryOptions {
        max_num_staged: staged,
        max_num_unstaged: unstaged,
        max_num_untracked: untracked,
        max_num_conflicted: conflicted,
        ..QueryOptions::default()
    }
}

fn dirty_fixture() -> Fixture {
    let f = Fixture::new();
    f.commit_files(
        &[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")],
        "init",
    );
    f.write("a.txt", "a2\n");
    f.write("b.txt", "b2\n");
    f.write("new1.txt", "n1\n");
    f.write("new2.txt", "n2\n");
    f.git(&["add", "new1.txt", "new2.txt"]);
    f.write("u1.txt", "u1\n");
    f.write("u2.txt", "u2\n");
    f
}

#[test]
fn default_caps_report_presence_only() {
    let f = dirty_fixture();
    let mut cache = VcsCache::new();
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.staged, 1);
    assert_eq!(s.staged_new, 1);
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.untracked, 1);
    assert_eq!(s.has_staged, Presence::Present);
    assert_eq!(s.has_unstaged, Presence::Present);
    assert_eq!(s.has_untracked, Presence::Present);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.staged, 2);
    assert_eq!(s.staged_new, 2);
    assert_eq!(s.unstaged, 2);
    assert_eq!(s.untracked, 2);
}

#[test]
fn zero_caps_hide_their_category() {
    let f = dirty_fixture();
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &caps(0, 100, 100, 100)).expect("status");
    assert_eq!(s.staged, 0);
    assert_eq!(s.staged_new, 0);
    assert_eq!(s.has_staged, Presence::Absent);
    assert_eq!(s.unstaged, 2);
    let s = query(&mut cache, f.path(), &caps(100, 0, 100, 100)).expect("status");
    assert_eq!(s.staged, 2);
    assert_eq!(s.unstaged, 0);
    assert_eq!(s.has_unstaged, Presence::Absent);
    let s = query(&mut cache, f.path(), &caps(100, 100, 0, 100)).expect("status");
    assert_eq!(s.untracked, 0);
    assert_eq!(s.has_untracked, Presence::Absent);
}

#[test]
fn conflicts_stay_counted_when_staged_cap_is_zero() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "base\n")], "base");
    f.git(&["checkout", "-q", "-b", "side"]);
    f.write("a.txt", "side\n");
    f.commit("side");
    f.git(&["checkout", "-q", "main"]);
    f.write("a.txt", "main\n");
    f.commit("main");
    let out = std::process::Command::new("git")
        .args(["merge", "side"])
        .current_dir(f.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &caps(0, 100, 100, 100)).expect("status");
    assert_eq!(s.staged, 0);
    assert_eq!(s.conflicted, 1);
    assert_eq!(s.has_conflicted, Presence::Present);
    let s = query(&mut cache, f.path(), &caps(100, 100, 100, 0)).expect("status");
    assert_eq!(s.conflicted, 0);
    assert_eq!(s.has_conflicted, Presence::Absent);
}

#[test]
fn dirty_index_limit_reports_unknown_and_keeps_staged() {
    let f = Fixture::new();
    for i in 0..20 {
        f.write(&format!("f{i}.txt"), "x\n");
    }
    f.commit("init");
    f.write("f0.txt", "changed\n");
    f.write("f1.txt", "changed\n");
    f.write("new.txt", "new\n");
    f.git(&["add", "new.txt"]);
    f.write("u.txt", "u\n");
    let mut cache = VcsCache::new();
    let opts = QueryOptions {
        dirty_max_index_size: 5,
        ..unlimited()
    };
    let s = query(&mut cache, f.path(), &opts).expect("status");
    assert_eq!(s.index_size, 21);
    assert_eq!(s.staged, 1);
    assert_eq!(s.has_staged, Presence::Present);
    assert_eq!(s.unstaged, 0);
    assert_eq!(s.untracked, 0);
    assert_eq!(s.conflicted, 0);
    assert_eq!(s.unstaged_deleted, 0);
    assert_eq!(s.has_unstaged, Presence::Unknown);
    assert_eq!(s.has_untracked, Presence::Unknown);
    assert_eq!(s.has_conflicted, Presence::Unknown);
    // The limit is per query; turning it off reports the actual counts again.
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.unstaged, 2);
    assert_eq!(s.untracked, 1);
    assert_eq!(s.has_unstaged, Presence::Present);
}

#[test]
fn repository_config_switches_are_per_query() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n"), (".gitignore", "ignored\n")], "init");
    f.write("a.txt", "changed\n");
    f.write("u.txt", "u\n");
    f.write("ignored", "ignored\n");
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.untracked, 1);

    f.git(&["config", "status.showUntrackedFiles", "no"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 0);
    let opts = QueryOptions {
        honor_status_show_untracked_files: false,
        ..unlimited()
    };
    let s = query(&mut cache, f.path(), &opts).expect("status");
    assert_eq!(
        s.untracked, 1,
        "the ignore switch makes the config switch ignored"
    );
    f.git(&["config", "status.showUntrackedFiles", "normal"]);

    f.git(&["config", "bash.showDirtyState", "false"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.staged, 0);
    assert_eq!(s.unstaged, 0);
    assert_eq!(s.conflicted, 0);
    assert_eq!(s.has_unstaged, Presence::Absent);
    assert_eq!(s.untracked, 1, "showDirtyState does not hide untracked");
    f.git(&["config", "bash.showDirtyState", "true"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.unstaged, 1);

    f.git(&["config", "bash.showUntrackedFiles", "false"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 0);
    f.git(&["config", "bash.showUntrackedFiles", "true"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 1);
}

#[test]
fn intent_to_add_and_ignored_index_flags() {
    let f = Fixture::new();
    f.commit_files(
        &[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")],
        "init",
    );
    f.write("a.txt", "a2\n");
    f.git(&["update-index", "--skip-worktree", "a.txt"]);
    f.write("b.txt", "b2\n");
    f.git(&["update-index", "--assume-unchanged", "b.txt"]);
    f.write("new.txt", "new\n");
    f.git(&["add", "-N", "new.txt"]);
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.index_size, 4);
    assert_eq!(s.staged, 0);
    assert_eq!(s.unstaged, 1, "only the intent-to-add entry is unstaged");
    assert_eq!(s.untracked, 0);
    assert_eq!(s.skip_worktree, 1);
    assert_eq!(s.assume_unchanged, 1);
}

#[test]
fn submodule_dirtiness_is_ignored_by_default() {
    let f = Fixture::new();
    f.commit_files(&[("root.txt", "r\n")], "root");
    let child = tempfile::tempdir().unwrap();
    git(child.path(), &["init", "-q", "-b", "main"]);
    git(child.path(), &["config", "user.email", "t@t"]);
    git(child.path(), &["config", "user.name", "t"]);
    std::fs::write(child.path().join("sub.txt"), "one\n").unwrap();
    git(child.path(), &["add", "sub.txt"]);
    git(child.path(), &["commit", "-q", "-m", "init"]);
    f.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        child.path().to_str().unwrap(),
        "sub",
    ]);
    f.git(&["commit", "-q", "-m", "add submodule"]);
    let subdir = f.path().join("sub");
    std::fs::write(subdir.join("sub.txt"), "dirty\n").unwrap();
    let mut cache = VcsCache::new();
    let parent = query(&mut cache, f.path(), &unlimited()).expect("parent");
    assert_eq!(
        parent.unstaged, 0,
        "p10k/gitstatusd ignore dirty submodules"
    );
    assert_eq!(parent.untracked, 0);
    let sub = query(&mut cache, &subdir, &unlimited()).expect("sub");
    assert_eq!(sub.unstaged, 1);
}

#[test]
fn untracked_and_ignore_caches_invalidate() {
    let f = Fixture::new();
    f.commit_files(
        &[("tracked.txt", "t\n"), (".gitignore", "# initial\n")],
        "init",
    );
    f.write("dir/a.txt", "a\n");
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 1);
    // A new file in an existing untracked directory changes the directory's mtime; folded count
    // stays 1 but removing the whole tree must drop it to zero.
    f.write("dir/b.txt", "b\n");
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 1);
    std::fs::remove_dir_all(f.path().join("dir")).unwrap();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(
        s.untracked, 0,
        "a removed untracked directory must not stay cached"
    );
    // Empty directory is not reported.
    std::fs::create_dir(f.path().join("empty")).unwrap();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 0);
    // Adding content below the empty directory changes the parent mtime only if the direct child
    // changes; the cached directory entry must not hide it.
    f.write("empty/sub/file.txt", "x\n");
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 1);
    // Ignore rules: a new .gitignore changes the tracked directory's mtime and re-evaluates.
    f.write(".gitignore", "empty/\n");
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 0);
    std::fs::remove_file(f.path().join(".gitignore")).unwrap();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 1);
    // .git/info/exclude does not affect directory mtimes; the ignore stamp must invalidate.
    f.write(".git/info/exclude", "empty/\n");
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 0);
    std::fs::write(f.path().join(".git/info/exclude"), "").unwrap();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 1);
}

#[test]
fn untracked_caps_and_recursive_counts() {
    let f = Fixture::new();
    f.commit_files(&[("tracked.txt", "t\n")], "init");
    for i in 0..5 {
        f.write(&format!("u{i}.txt"), "u\n");
    }
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 5);
    let s = query(&mut cache, f.path(), &caps(100, 100, 3, 100)).expect("status");
    assert_eq!(s.untracked, 3);
    f.write("dir/a.txt", "a\n");
    f.write("dir/b.txt", "b\n");
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 6, "dir counts as one folded entry");
    let opts = QueryOptions {
        recurse_untracked_dirs: true,
        ..unlimited()
    };
    let s = query(&mut cache, f.path(), &opts).expect("status");
    assert_eq!(s.untracked, 7);
}

#[test]
fn copied_crlf_worktree_is_confirmed_with_filters() {
    let f = Fixture::new();
    f.write(".gitattributes", "*.txt text eol=crlf\n");
    f.write("a.txt", "one\ntwo\n");
    f.commit("init");
    // Re-checkout so the worktree gets CRLF while the index blob stays LF.
    std::fs::remove_file(f.path().join("a.txt")).unwrap();
    f.git(&["checkout", "--", "a.txt"]);
    let bytes = std::fs::read(f.path().join("a.txt")).unwrap();
    assert!(
        bytes.contains(&b'\r'),
        "worktree should have CRLF: {bytes:?}"
    );
    let copy = tempfile::tempdir().unwrap();
    let dst = copy.path().join("repo");
    let status = std::process::Command::new("cp")
        .args(["-a", f.path().to_str().unwrap(), dst.to_str().unwrap()])
        .status()
        .unwrap();
    assert!(status.success());
    let mut cache = VcsCache::new();
    let s = query(&mut cache, &dst, &unlimited()).expect("status");
    assert_eq!(
        s.unstaged, 0,
        "filtered hash must match the normalized index blob"
    );
    std::fs::write(dst.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let s = query(&mut cache, &dst, &unlimited()).expect("status");
    assert_eq!(s.unstaged, 1);
}

#[test]
fn symlink_target_change_is_unstaged() {
    let f = Fixture::new();
    f.commit_files(&[("target.txt", "target\n")], "init");
    symlink("target.txt", f.path().join("link")).unwrap();
    f.git(&["add", "link"]);
    f.git(&["commit", "-q", "-m", "link"]);
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.unstaged, 0);
    std::fs::remove_file(f.path().join("link")).unwrap();
    symlink("other.txt", f.path().join("link")).unwrap();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.unstaged, 1);
    // A symlink target that is missing still counts as a changed symlink, not as a deletion.
    assert_eq!(s.unstaged_deleted, 0);
}

#[test]
fn filemode_config_is_read_per_query() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    let path = f.path().join("a.txt");
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    use std::os::unix::fs::PermissionsExt;
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.unstaged, 1);
    f.git(&["config", "core.filemode", "false"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(
        s.unstaged, 0,
        "core.filemode=false ignores the executable bit"
    );
}

#[test]
fn unicode_paths_are_counted() {
    let f = Fixture::new();
    f.commit_files(&[("tracked.txt", "t\n")], "init");
    f.write("café.txt", "cafe\n");
    f.write("日本語.txt", "jp\n");
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 2);
}

#[cfg(not(target_os = "macos"))] // APFS rejects non-UTF-8 filenames with EILSEQ.
#[test]
fn non_utf8_untracked_and_staged_paths_are_counted() {
    let f = Fixture::new();
    f.commit_files(&[("tracked.txt", "t\n")], "init");
    let bad = std::ffi::OsString::from_vec(vec![b'b', b'a', b'd', 0xff, b'.', b't', b'x', b't']);
    std::fs::write(f.path().join(&bad), "bad\n").unwrap();
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 1);
    let out = std::process::Command::new("git")
        .args(["add", "--"])
        .arg(&bad)
        .current_dir(f.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.staged, 1);
    assert_eq!(
        s.untracked, 0,
        "the staged non-UTF-8 path is no longer untracked"
    );
}
