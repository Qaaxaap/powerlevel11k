mod common;

use common::{Fixture, query, unlimited};
use p11k_gitstatus::{ObjectFormat, Presence, QueryOptions, RefFormat, VcsCache};

#[test]
fn clean_repository_fields() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n"), ("b.txt", "b\n")], "init");
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(
        s.workdir,
        f.path()
            .canonicalize()
            .unwrap_or_else(|_| f.path().to_path_buf())
    );
    assert_eq!(s.branch.as_deref(), Some("main"));
    assert!(s.commit.as_deref().is_some_and(|c| c.len() == 40));
    assert_eq!(s.object_format, ObjectFormat::Sha1);
    assert_eq!(s.ref_format, RefFormat::Files);
    assert_eq!(s.index_size, 2);
    assert_eq!(s.staged, 0);
    assert_eq!(s.unstaged, 0);
    assert_eq!(s.untracked, 0);
    assert_eq!(s.conflicted, 0);
    assert_eq!(s.has_staged, Presence::Absent);
    assert_eq!(s.has_unstaged, Presence::Absent);
    assert_eq!(s.has_conflicted, Presence::Absent);
    assert_eq!(s.has_untracked, Presence::Absent);
    assert_eq!(s.tag, None);
    assert_eq!(s.action, None);
    assert_eq!(s.stash, 0);
    assert_eq!(s.ahead, 0);
    assert_eq!(s.behind, 0);
}

#[test]
fn dirty_staged_unstaged_untracked() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n"), ("b.txt", "b\n")], "init");
    f.write("a.txt", "a modified\n");
    f.write("u.txt", "untracked\n");
    f.write("new.txt", "new\n");
    f.git(&["add", "new.txt"]);
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.staged, 1);
    assert_eq!(s.staged_new, 1);
    assert_eq!(s.staged_deleted, 0);
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.unstaged_deleted, 0);
    assert_eq!(s.untracked, 1);
    assert_eq!(s.conflicted, 0);
    assert_eq!(s.has_staged, Presence::Present);
    assert_eq!(s.has_unstaged, Presence::Present);
    assert_eq!(s.has_untracked, Presence::Present);
}

#[test]
fn deleted_file_counts_as_unstaged_deleted() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n"), ("b.txt", "b\n")], "init");
    std::fs::remove_file(f.path().join("a.txt")).unwrap();
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.unstaged_deleted, 1);
    assert_eq!(s.has_unstaged, Presence::Present);
}

#[test]
fn conflict_counts_only_as_conflicted() {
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
    assert!(!out.status.success(), "merge should conflict");
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.action.as_deref(), Some("merge"));
    assert_eq!(s.conflicted, 1);
    assert_eq!(s.staged, 0);
    assert_eq!(s.unstaged, 0);
    assert_eq!(s.has_conflicted, Presence::Present);
    assert_eq!(s.has_unstaged, Presence::Absent);
    assert_eq!(s.index_size, 3);
}

#[test]
fn unborn_and_detached_heads() {
    let f = Fixture::new();
    f.write("u.txt", "untracked\n");
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.branch.as_deref(), Some("main"));
    assert_eq!(s.commit, None);
    assert_eq!(s.index_size, 0);
    assert_eq!(s.untracked, 1);
    f.git(&["add", "u.txt"]);
    f.git(&["commit", "-q", "-m", "init"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.branch.as_deref(), Some("main"));
    assert!(s.commit.is_some());
    assert_eq!(s.index_size, 1);
    f.git(&["checkout", "-q", "--detach"]);
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.branch, None);
    assert!(s.commit.is_some());
}

#[test]
fn copied_repository_does_not_report_stale_index_as_dirty() {
    let f = Fixture::new();
    let files: Vec<(String, String)> = (0..40)
        .map(|i| (format!("f{i}.txt"), format!("contents {i}\n")))
        .collect();
    for (name, contents) in &files {
        f.write(name, contents);
    }
    f.commit("init");
    for i in 0..3 {
        f.write(&format!("f{i}.txt"), &format!("changed {i}\n"));
    }
    // Copy the whole repository with its index; ctime, inode and dev change while content does not.
    let copy = tempfile::tempdir().unwrap();
    let dst = copy.path().join("repo");
    let status = std::process::Command::new("cp")
        .args(["-a", f.path().to_str().unwrap(), dst.to_str().unwrap()])
        .status()
        .unwrap();
    assert!(status.success());
    let mut cache = VcsCache::new();
    let s = query(&mut cache, &dst, &unlimited()).expect("status");
    assert_eq!(s.unstaged, 3, "only changed content should be dirty");
    assert_eq!(s.unstaged_deleted, 0);
    // A second query uses the verified-content cache and must agree.
    let s2 = query(&mut cache, &dst, &unlimited()).expect("status");
    assert_eq!(s2.unstaged, 3);
}

#[test]
fn rename_staged_counts_as_delete_plus_add() {
    let f = Fixture::new();
    f.commit_files(&[("old.txt", "data\n"), ("other.txt", "o\n")], "init");
    f.git(&["mv", "old.txt", "new.txt"]);
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.staged, 2);
    assert_eq!(s.staged_new, 1);
    assert_eq!(s.staged_deleted, 1);
    assert_eq!(s.unstaged, 0);
}

#[test]
fn untracked_directories_fold_by_default_and_recurse_when_asked() {
    let f = Fixture::new();
    f.commit_files(&[("tracked.txt", "t\n")], "init");
    f.write("dir/a.txt", "a\n");
    f.write("dir/sub/b.txt", "b\n");
    f.write("empty/.keep", "x\n");
    std::fs::remove_file(f.path().join("empty/.keep")).unwrap();
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(
        s.untracked, 1,
        "dir/ counts once; an empty directory is not reported"
    );
    let opts = QueryOptions {
        recurse_untracked_dirs: true,
        ..unlimited()
    };
    let s = query(&mut cache, f.path(), &opts).expect("status");
    assert_eq!(
        s.untracked, 2,
        "two files under dir/ (empty dir has no files)"
    );
}

#[test]
fn ignored_and_nested_repositories() {
    let f = Fixture::new();
    f.commit_files(
        &[
            (".gitignore", "ignored/\nignored-file\n"),
            ("tracked.txt", "t\n"),
        ],
        "init",
    );
    f.write("ignored/a.txt", "ignored\n");
    f.write("ignored-file", "ignored\n");
    f.write("visible/a.txt", "visible\n");
    let nested = f.path().join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    common::git(&nested, &["init", "-q", "-b", "main"]);
    common::git(&nested, &["config", "user.email", "t@t"]);
    common::git(&nested, &["config", "user.name", "t"]);
    std::fs::write(nested.join("x"), "x").unwrap();
    common::git(&nested, &["add", "x"]);
    common::git(&nested, &["commit", "-q", "-m", "nested"]);
    let mut cache = VcsCache::new();
    let s = query(&mut cache, f.path(), &unlimited()).expect("status");
    assert_eq!(s.untracked, 2, "visible/ and nested/ count once each");
    let opts = QueryOptions {
        recurse_untracked_dirs: true,
        ..unlimited()
    };
    let s = query(&mut cache, f.path(), &opts).expect("status");
    assert_eq!(
        s.untracked, 2,
        "visible/a.txt and nested repository count once each"
    );
}
