//! Regression tests for the independent scanner audit (F1-F20).
//!
//! Each test reproduces a confirmed failure from the audit; expected values follow git's own
//! status semantics where p10k/gitstatusd differ from git, as noted in the individual tests.
//! Several deliberate p10k/gitstatusd parity cases (for example a tracked directory replaced by
//! a symlink or file counting no untracked directory) are called out inline.

mod common;

use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use common::{Fixture, query, unlimited};
use p11k_gitstatus::{QueryOptions, VcsCache};

fn status(cache: &mut VcsCache, root: &Path, options: &QueryOptions) -> p11k_gitstatus::VcsStatus {
    query(cache, root, options).expect("query")
}

fn status_default(cache: &mut VcsCache, root: &Path) -> p11k_gitstatus::VcsStatus {
    query(cache, root, &QueryOptions::default()).expect("query")
}

/// Run a query on a helper thread with a deadline. A regression that opens a FIFO and blocks
/// must fail the test instead of hanging the whole suite until the CI timeout.
fn status_within(root: &Path, options: QueryOptions) -> p11k_gitstatus::VcsStatus {
    let root = root.to_path_buf();
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut cache = VcsCache::new();
        let result = cache.query(&p11k_gitstatus::Query {
            cwd: &root,
            options: &options,
            cancel: &|| false,
        });
        let status = match result {
            Ok(p11k_gitstatus::QueryOutcome::Status(status)) => Some(*status),
            Ok(p11k_gitstatus::QueryOutcome::NotRepository) => None,
            Err(error) => {
                eprintln!("query failed: {error}");
                None
            }
        };
        let _ = sender.send(status);
    });
    match receiver.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(Some(status)) => status,
        Ok(None) => panic!("query failed or returned NotRepository"),
        Err(_) => panic!("query blocked for 5 seconds (FIFO opened by the scanner?)"),
    }
}

fn copy_tree(src: &Path, dst: &Path) {
    assert!(
        std::process::Command::new("cp")
            .args(["-a", src.to_str().unwrap(), dst.to_str().unwrap()])
            .status()
            .unwrap()
            .success(),
        "cp -a failed"
    );
}

#[test]
fn f1_ignorecase_clean_repository_is_not_staged_or_untracked() {
    let f = Fixture::new();
    f.commit_files(&[("LICENSE", "license\n"), ("docs/x", "x\n")], "init");
    f.git(&["config", "core.ignorecase", "true"]);
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(
        s.staged, 0,
        "sorted HEAD/index mismatch must not invent staged changes"
    );
    assert_eq!(s.staged_new, 0);
    assert_eq!(s.staged_deleted, 0);
    assert_eq!(s.untracked, 0);
    assert_eq!(s.unstaged, 0);

    let f2 = Fixture::new();
    f2.commit_files(&[("Bdir/x", "x\n"), ("adir/y", "y\n")], "init");
    f2.git(&["config", "core.ignorecase", "true"]);
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f2.path(), &unlimited());
    assert_eq!(s.staged, 0);
    assert_eq!(
        s.untracked, 0,
        "tracked subdirectories must match readdir case-insensitively"
    );
}

#[test]
fn f2_mode_matches_git_owner_exec_rule() {
    let f = Fixture::new();
    f.commit_files(
        &[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")],
        "init",
    );
    // a was 0644 -> 0645 (group exec only): git considers it clean.
    std::fs::set_permissions(
        f.path().join("a.txt"),
        std::fs::Permissions::from_mode(0o645),
    )
    .unwrap();
    // b was 0644 -> setuid 0644: git still clean. The Nix build sandbox forbids setting
    // setuid bits (EPERM); a plain 0644 file still exercises the "non-owner bits ignored" rule.
    match std::fs::set_permissions(
        f.path().join("b.txt"),
        std::fs::Permissions::from_mode(0o4644),
    ) {
        Ok(()) => {}
        Err(error) if error.raw_os_error() == Some(libc::EPERM) => {
            eprintln!("setuid chmod unavailable in this sandbox; keeping b.txt at 0644");
        }
        Err(error) => panic!("chmod 4644: {error}"),
    }
    // c was 0644 -> 0600: git clean.
    std::fs::set_permissions(
        f.path().join("c.txt"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(s.unstaged, 0, "only owner-exec changes are tracked by git");
    // Removing owner execute from a 0755 file is dirty.
    let d = Fixture::new();
    d.commit_files(&[("x.txt", "x\n")], "init");
    std::fs::set_permissions(
        d.path().join("x.txt"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    d.git(&["add", "x.txt"]);
    d.git(&["commit", "-q", "-m", "exec"]);
    std::fs::set_permissions(
        d.path().join("x.txt"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let s = status(&mut cache, d.path(), &unlimited());
    assert_eq!(s.unstaged, 1);
}

#[test]
fn f3_tracked_fifo_does_not_block_the_query() {
    let f = Fixture::new();
    f.commit_files(&[("f", "one\n")], "init");
    std::fs::remove_file(f.path().join("f")).unwrap();
    let fifo = std::ffi::CString::new(f.path().join("f").as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `fifo` is a live NUL-terminated path in the test's private temp directory;
    // `mkfifo` only reads it and has no other preconditions.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    // If this still hashes the FIFO, the watchdog fails the test; the type change must be dirty
    // without a content hash.
    let s = status_within(f.path(), unlimited());
    assert_eq!(s.unstaged, 1);
    assert_eq!(
        s.unstaged_deleted, 1,
        "gitstatusd counts the typechange as a deletion too"
    );
}

#[test]
fn fifo_entries_are_not_untracked_content() {
    let f = Fixture::new();
    f.commit_files(&[("a", "a\n")], "init");
    let fifo = std::ffi::CString::new(f.path().join("p").as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `fifo` is a live NUL-terminated path in the test's private temp directory;
    // `mkfifo` only reads it and has no other preconditions.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    std::fs::create_dir(f.path().join("d")).unwrap();
    let fifo2 =
        std::ffi::CString::new(f.path().join("d/p").as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `fifo2` is a live NUL-terminated path in the test's private temp directory.
    assert_eq!(unsafe { libc::mkfifo(fifo2.as_ptr(), 0o600) }, 0);
    let s = status_within(f.path(), unlimited());
    assert_eq!(
        s.untracked, 0,
        "gitstatusd and git ignore FIFOs as untracked content"
    );
    let opts = QueryOptions {
        recurse_untracked_dirs: true,
        ..unlimited()
    };
    let s = status_within(f.path(), opts);
    assert_eq!(s.untracked, 0);
}

#[test]
fn f4_tracked_directory_replaced_by_external_symlink_is_not_traversed() {
    let f = Fixture::new();
    f.commit_files(&[("a/b.txt", "b\n")], "init");
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir(outside.path().join("a")).unwrap();
    std::fs::write(outside.path().join("a/b.txt"), "b\n").unwrap();
    std::fs::write(outside.path().join("a/outside.txt"), "secret\n").unwrap();
    std::fs::write(outside.path().join("a/outside2.txt"), "secret\n").unwrap();
    std::fs::remove_dir_all(f.path().join("a")).unwrap();
    symlink(outside.path().join("a"), f.path().join("a")).unwrap();
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(
        s.unstaged, 1,
        "the tracked file under the replaced directory is deleted"
    );
    assert_eq!(s.unstaged_deleted, 1);
    // p10k/gitstatusd parity: git status also reports the replacement itself (`?? a`), while
    // the scanner follows upstream and reports no untracked entry for the replaced directory.
    assert_eq!(
        s.untracked, 0,
        "external files under the symlinked directory must not be scanned"
    );

    // A tracked directory replaced by a regular file behaves the same way.
    let g = Fixture::new();
    g.commit_files(&[("a/b.txt", "b\n")], "init");
    std::fs::remove_dir_all(g.path().join("a")).unwrap();
    std::fs::write(g.path().join("a"), "now a file\n").unwrap();
    let s = status(&mut cache, g.path(), &unlimited());
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.unstaged_deleted, 1);
    assert_eq!(
        s.untracked, 0,
        "p10k/gitstatusd parity: the replacement file is not counted as untracked"
    );
}

#[test]
fn f5_removed_or_corrupt_index_is_not_served_from_the_warm_cache() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n"), ("b.txt", "b\n")], "init");
    let mut cache = VcsCache::new();
    assert_eq!(status(&mut cache, f.path(), &unlimited()).staged, 0);
    std::fs::remove_file(f.path().join(".git/index")).unwrap();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(s.index_size, 0);
    assert_eq!(
        s.staged, 2,
        "with no index every HEAD path is a staged deletion"
    );
    assert_eq!(s.staged_deleted, 2);
    assert_eq!(s.untracked, 2);

    let g = Fixture::new();
    g.commit_files(&[("a.txt", "a\n")], "init");
    let mut cache = VcsCache::new();
    assert_eq!(status(&mut cache, g.path(), &unlimited()).staged, 0);
    std::fs::write(g.path().join(".git/index"), b"corrupt").unwrap();
    let err = cache
        .query(&p11k_gitstatus::Query {
            cwd: g.path(),
            options: &unlimited(),
            cancel: &|| false,
        })
        .expect_err("a corrupt index must error even with a warm cache");
    assert!(matches!(err, p11k_gitstatus::Error::Git(_)), "{err:?}");
}

#[test]
fn f6_gitignore_edit_that_unignores_entries_invalidates_untracked_cache() {
    let f = Fixture::new();
    f.write(".gitignore", "ufile\ndir/\n");
    f.commit("ignore rules");
    f.write("ufile", "u\n");
    f.write("dir/keep", "k\n");
    let mut cache = VcsCache::new();
    assert_eq!(status(&mut cache, f.path(), &unlimited()).untracked, 0);
    // Edit in place: the directory mtime does not change.
    std::fs::write(f.path().join(".gitignore"), "# allow all\n").unwrap();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(
        s.untracked, 2,
        "unignored file and directory must be re-evaluated"
    );
}

#[test]
fn f7_untracked_nested_attributes_and_core_autocrlf_invalidate_verified_content() {
    // Untracked nested .gitattributes: index blob LF, worktree CRLF (eol=crlf), then copied so
    // every file needs content confirmation, then the attributes flip to -text.
    let f = Fixture::new();
    f.write("dir/.gitattributes", "*.txt text eol=crlf\n");
    f.write("dir/a.txt", "one\r\ntwo\r\n");
    // Add only the file so `.gitattributes` stays untracked; git still applies it when hashing
    // `dir/a.txt` into the index.
    f.git(&["add", "dir/a.txt"]);
    f.git(&["commit", "-q", "-m", "attrs"]);
    let copy = tempfile::tempdir().unwrap();
    let dst = copy.path().join("repo");
    copy_tree(f.path(), &dst);
    let mut cache = VcsCache::new();
    assert_eq!(status(&mut cache, &dst, &unlimited()).unstaged, 0);
    // The nested attributes file is untracked after the copy? It is tracked in this fixture;
    // make it untracked by writing a different repository state in the second half below.
    std::fs::write(dst.join("dir/.gitattributes"), "*.txt -text\n").unwrap();
    let s = status(&mut cache, &dst, &unlimited());
    assert_eq!(
        s.unstaged, 1,
        "untracked nested attributes change must invalidate the cached verdict"
    );

    // core.autocrlf=true with CRLF worktree and LF blob; copy makes the stat a candidate.
    let g = Fixture::new();
    g.git(&["config", "core.autocrlf", "true"]);
    g.write("a.txt", "one\r\ntwo\r\n");
    g.git(&["add", "a.txt"]);
    g.git(&["commit", "-q", "-m", "crlf"]);
    let copy = tempfile::tempdir().unwrap();
    let dst = copy.path().join("repo");
    copy_tree(g.path(), &dst);
    let mut cache = VcsCache::new();
    assert_eq!(status(&mut cache, &dst, &unlimited()).unstaged, 0);
    g.git(&["config", "core.autocrlf", "false"]);
    // Update the copied repository's config too.
    common::git(&dst, &["config", "core.autocrlf", "false"]);
    let s = status(&mut cache, &dst, &unlimited());
    assert_eq!(
        s.unstaged, 1,
        "core.autocrlf change must invalidate the cached verdict"
    );
}

#[test]
fn f7b_global_attributes_file_invalidates_verified_content() {
    let f = Fixture::new();
    let global = f.path().join("global-attributes");
    std::fs::write(&global, "*.txt text eol=crlf\n").unwrap();
    f.git(&["config", "core.attributesFile", global.to_str().unwrap()]);
    f.write("a.txt", "one\r\ntwo\r\n");
    f.git(&["add", "a.txt"]);
    f.git(&["commit", "-q", "-m", "attrs"]);
    let copy = tempfile::tempdir().unwrap();
    let dst = copy.path().join("repo");
    copy_tree(f.path(), &dst);
    // cp -a copied the absolute path in the config; point it at the copy's own attributes file.
    common::git(
        &dst,
        &[
            "config",
            "core.attributesFile",
            dst.join("global-attributes").to_str().unwrap(),
        ],
    );
    let mut cache = VcsCache::new();
    assert_eq!(status(&mut cache, &dst, &unlimited()).unstaged, 0);
    std::fs::write(dst.join("global-attributes"), "*.txt -text\n").unwrap();
    let s = status(&mut cache, &dst, &unlimited());
    assert_eq!(
        s.unstaged, 1,
        "core.attributesFile change must invalidate the cached verdict"
    );
}

#[test]
fn f24_precompose_unicode_matches_nfd_names() {
    let f = Fixture::new();
    let nfc = "café.txt";
    let nfd = "cafe\u{301}.txt";
    f.commit_files(&[(nfc, "coffee\n")], "init");
    f.git(&["config", "core.precomposeunicode", "true"]);
    // Replace the NFC worktree entry with an NFD-named one. On macOS this still resolves to the
    // tracked file; on Linux the tracked NFC path is missing, but the NFD entry must still match
    // the tracked name when precompose is on and must not be counted as untracked.
    std::fs::remove_file(f.path().join(nfc)).unwrap();
    std::fs::write(f.path().join(nfd), "coffee\n").unwrap();
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(
        s.untracked, 0,
        "NFD worktree name matches the NFC index name"
    );
    f.git(&["config", "core.precomposeunicode", "false"]);
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(
        s.untracked, 1,
        "without precompose the NFD entry is distinct"
    );
}

#[test]
fn f3_separate_git_dir_uses_the_directory_with_the_gitfile() {
    let root = tempfile::tempdir().unwrap();
    let gitdir = root.path().join("gitdir");
    let wt = root.path().join("wt");
    common::git(
        root.path(),
        &[
            "init",
            "-q",
            "-b",
            "main",
            &format!("--separate-git-dir={}", gitdir.display()),
            "wt",
        ],
    );
    common::git(&wt, &["config", "user.email", "t@t"]);
    common::git(&wt, &["config", "user.name", "t"]);
    std::fs::write(wt.join("a"), "a\n").unwrap();
    common::git(&wt, &["add", "a"]);
    common::git(&wt, &["commit", "-q", "-m", "init"]);
    std::fs::write(wt.join("a"), "changed\n").unwrap();
    std::fs::write(wt.join("u"), "u\n").unwrap();
    let mut cache = VcsCache::new();
    let s = status(&mut cache, &wt, &unlimited());
    assert_eq!(s.workdir, wt.canonicalize().unwrap());
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.untracked, 1);
}

#[test]
fn f4_git_dir_respects_configured_core_worktree() {
    let f = Fixture::new();
    f.commit_files(&[("a", "a\n")], "init");
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("a"), "a\n").unwrap();
    std::fs::write(other.path().join("u"), "u\n").unwrap();
    f.git(&["config", "core.worktree", other.path().to_str().unwrap()]);
    let opts = QueryOptions {
        git_dir: Some(f.path().join(".git")),
        ..unlimited()
    };
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &opts);
    assert_eq!(s.workdir, other.path().canonicalize().unwrap());
    assert_eq!(s.unstaged, 0);
    assert_eq!(s.untracked, 1);
}

#[test]
fn r1_core_worktree_wins_over_the_git_marker_without_git_dir() {
    let f = Fixture::new();
    f.commit_files(&[("a", "a\n")], "init");
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("a"), "changed\n").unwrap();
    std::fs::write(other.path().join("u"), "u\n").unwrap();
    f.git(&["config", "core.worktree", other.path().to_str().unwrap()]);
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(s.workdir, other.path().canonicalize().unwrap());
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.untracked, 1);
    // The same holds from a subdirectory and from inside the gitdir.
    let sub = f.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let s = status(&mut cache, &sub, &unlimited());
    assert_eq!(s.workdir, other.path().canonicalize().unwrap());
    let s = status(&mut cache, &f.path().join(".git"), &unlimited());
    assert_eq!(s.workdir, other.path().canonicalize().unwrap());
}

#[test]
fn r2_bare_repository_nested_in_a_worktree_is_not_a_repository() {
    let outer = Fixture::new();
    outer.commit_files(&[("a", "a\n")], "init");
    let bare = outer.path().join("bare.git");
    common::git(
        outer.path(),
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    let mut cache = VcsCache::new();
    assert!(
        query(&mut cache, &bare, &unlimited()).is_none(),
        "a bare repository must not borrow the enclosing worktree"
    );
}

#[test]
fn f7_empty_intent_to_add_file_is_unstaged() {
    let f = Fixture::new();
    f.commit_files(&[("base", "base\n")], "init");
    std::fs::write(f.path().join("empty"), b"").unwrap();
    f.git(&["add", "-N", "empty"]);
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(s.staged, 0);
    assert_eq!(
        s.unstaged, 1,
        "an intent-to-add entry is unstaged even when empty"
    );
    assert_eq!(s.untracked, 0);
}

#[test]
fn f11_gitlink_commit_and_removal_changes_are_unstaged() {
    let sub = Fixture::new();
    sub.commit_files(&[("s", "s\n")], "sub");
    let super_repo = Fixture::new();
    super_repo.commit_files(&[("root", "r\n")], "root");
    let url = sub.path().to_str().unwrap();
    super_repo.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        url,
        "mods/sub",
    ]);
    super_repo.git(&["commit", "-q", "-m", "add submodule"]);
    common::git(
        &super_repo.path().join("mods/sub"),
        &["config", "user.email", "t@t"],
    );
    common::git(
        &super_repo.path().join("mods/sub"),
        &["config", "user.name", "t"],
    );
    let mut cache = VcsCache::new();
    assert_eq!(
        status(&mut cache, super_repo.path(), &unlimited()).unstaged,
        0
    );

    // A new commit inside the submodule is a gitlink change; dirty files are not.
    std::fs::write(super_repo.path().join("mods/sub/s"), "dirty\n").unwrap();
    assert_eq!(
        status(&mut cache, super_repo.path(), &unlimited()).unstaged,
        0,
        "dirty submodule worktree is ignored"
    );
    common::git(&super_repo.path().join("mods/sub"), &["add", "s"]);
    common::git(
        &super_repo.path().join("mods/sub"),
        &["commit", "-q", "-m", "new commit"],
    );
    assert_eq!(
        status(&mut cache, super_repo.path(), &unlimited()).unstaged,
        1,
        "submodule new commit is a gitlink change"
    );

    // Removing the initialized submodule directory reports a deletion.
    std::fs::remove_dir_all(super_repo.path().join("mods/sub")).unwrap();
    let s = status(&mut cache, super_repo.path(), &unlimited());
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.unstaged_deleted, 1);

    // Removing the whole parent directory deletes the gitlink too.
    let parent = Fixture::new();
    parent.commit_files(&[("root", "r\n")], "root");
    parent.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        sub.path().to_str().unwrap(),
        "mods/sub",
    ]);
    parent.git(&["commit", "-q", "-m", "add submodule"]);
    std::fs::remove_dir_all(parent.path().join("mods")).unwrap();
    let s = status(&mut cache, parent.path(), &unlimited());
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.unstaged_deleted, 1);

    // Replacing it with a file reports a typechange, not a deletion.
    let other = Fixture::new();
    other.commit_files(&[("s", "s\n")], "sub");
    other.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        other.path().to_str().unwrap(),
        "mods/sub",
    ]);
    other.git(&["commit", "-q", "-m", "add submodule"]);
    std::fs::remove_dir_all(other.path().join("mods/sub")).unwrap();
    std::fs::write(other.path().join("mods/sub"), "file\n").unwrap();
    let s = status(&mut cache, other.path(), &unlimited());
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.unstaged_deleted, 0);
}

#[test]
fn f14_non_utf8_branch_name_is_lossy_not_missing() {
    let f = Fixture::new();
    f.commit_files(&[("a", "a\n")], "init");
    let name = std::ffi::OsString::from_vec(vec![b'f', b'e', b'a', b't', b'-', 0xff, b'-', b'b']);
    let out = std::process::Command::new("git")
        .args(["checkout", "-q", "-b"])
        .arg(&name)
        .current_dir(f.path())
        .output()
        .unwrap();
    if !out.status.success() {
        // macOS git/APFS reject non-UTF-8 branch names; the lossy decoding is covered on Linux.
        return;
    }
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(s.branch.as_deref(), Some("feat-\u{fffd}-b"));
    assert!(s.commit.is_some());
}

#[test]
fn n1_stray_git_marker_does_not_steal_the_worktree() {
    let outer = Fixture::new();
    outer.commit_files(&[("a", "a\n")], "init");
    let stray = outer.path().join("bad-empty");
    // An empty `.git` directory that libgit2 skips as invalid.
    std::fs::create_dir_all(stray.join(".git")).unwrap();
    std::fs::write(outer.path().join("u"), "u\n").unwrap();
    let mut cache = VcsCache::new();
    let s = status(&mut cache, &stray, &unlimited());
    assert_eq!(s.workdir, outer.path().canonicalize().unwrap());
    assert_eq!(s.unstaged, 0);
    assert_eq!(
        s.untracked, 1,
        "only u; the invalid empty .git directory is not content"
    );

    // A cwd inside a separate-git-dir gitdir has no worktree.
    let root = tempfile::tempdir().unwrap();
    let gitdir = root.path().join("gitdir");
    let wt = root.path().join("wt");
    common::git(
        root.path(),
        &[
            "init",
            "-q",
            "-b",
            "main",
            &format!("--separate-git-dir={}", gitdir.display()),
            "wt",
        ],
    );
    assert!(
        query(&mut cache, &gitdir, &unlimited()).is_none(),
        "cwd inside the separate gitdir must not report a fake worktree"
    );
    assert!(wt.join(".git").is_file());
}

#[test]
fn n2_custom_named_submodule_removal_is_deleted() {
    let sub = Fixture::new();
    sub.commit_files(&[("s", "s\n")], "sub");
    let super_repo = Fixture::new();
    super_repo.commit_files(&[("root", "r\n")], "root");
    super_repo.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        "--name",
        "custom",
        sub.path().to_str().unwrap(),
        "mods/sub",
    ]);
    super_repo.git(&["commit", "-q", "-m", "add custom submodule"]);
    std::fs::remove_dir_all(super_repo.path().join("mods/sub")).unwrap();
    let mut cache = VcsCache::new();
    let s = status(&mut cache, super_repo.path(), &unlimited());
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.unstaged_deleted, 1);
}

#[test]
fn n3_unicode_case_is_not_folded_but_mixed_names_stay_total() {
    // ASCII-only case folding: Ä -> ä is a delete plus untracked, like git.
    let f = Fixture::new();
    f.commit_files(&[("\u{c4}.txt", "x\n")], "init");
    f.git(&["config", "core.ignorecase", "true"]);
    std::fs::rename(f.path().join("\u{c4}.txt"), f.path().join("\u{e4}.txt")).unwrap();
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(s.untracked, 1);
    if cfg!(not(target_os = "macos")) {
        // On a case-insensitive macOS filesystem the case-only rename may resolve to the same
        // entry; on Linux the tracked name is genuinely gone.
        assert_eq!(s.unstaged, 1);
        assert_eq!(s.unstaged_deleted, 1);
    } else {
        eprintln!("note: macOS case-only rename only asserts the untracked count");
    }

    // Mixed valid Unicode and invalid UTF-8 names in a clean repository: no phantom untracked.
    // macOS filesystems reject invalid UTF-8 file names, so this half is Linux-only.
    if cfg!(target_os = "macos") {
        eprintln!("skipping invalid-UTF-8 filename half: macOS filesystems reject those names");
        return;
    }
    let g = Fixture::new();
    let names: Vec<Vec<u8>> = vec![
        b"a".to_vec(),
        b"\xc4.txt".to_vec(),
        b"\xe2\x84\xaa".to_vec(),
        b"m\xff".to_vec(),
        b"\xff".to_vec(),
        b"\xc4\xb0".to_vec(),
        b"\xc5\xbf".to_vec(),
    ];
    for name in &names {
        let path = g.path().join(std::ffi::OsStr::from_bytes(name));
        std::fs::write(path, "x\n").unwrap();
    }
    let mut add = std::process::Command::new("git");
    add.arg("add").arg("-A").current_dir(g.path());
    assert!(add.status().unwrap().success());
    g.git(&["commit", "-q", "-m", "mixed names"]);
    for (ignorecase, precompose) in [(true, false), (false, true), (true, true)] {
        g.git(&[
            "config",
            "core.ignorecase",
            if ignorecase { "true" } else { "false" },
        ]);
        g.git(&[
            "config",
            "core.precomposeunicode",
            if precompose { "true" } else { "false" },
        ]);
        let mut cache = VcsCache::new();
        let s = status(&mut cache, g.path(), &unlimited());
        assert_eq!(
            s.untracked, 0,
            "ignorecase={ignorecase} precompose={precompose}"
        );
        assert_eq!(s.staged, 0);
        assert_eq!(s.unstaged, 0);
    }
}

#[test]
fn n4_index_symlink_target_rewrite_invalidates_the_tree() {
    let f = Fixture::new();
    f.commit_files(&[("a", "a\n"), ("b", "b\n")], "init");
    let git = f.path().join(".git");
    std::fs::rename(git.join("index"), git.join("real-index")).unwrap();
    symlink("real-index", git.join("index")).unwrap();
    let mut cache = VcsCache::new();
    assert_eq!(status(&mut cache, f.path(), &unlimited()).index_size, 2);
    // Rewrite the symlink target in place; the link's own metadata is unchanged.
    f.write("c", "c\n");
    let output = std::process::Command::new("git")
        .args(["add", "c"])
        .env("GIT_INDEX_FILE", git.join("real-index"))
        .current_dir(f.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(s.index_size, 3);
    assert_eq!(s.staged, 1);
    assert_eq!(s.staged_new, 1);
}

#[test]
fn n5_regular_file_symlink_checkout_ignores_mode_bits() {
    let f = Fixture::new();
    f.write("target", "t\n");
    symlink("target", f.path().join("link")).unwrap();
    f.git(&["add", "target", "link"]);
    f.git(&["commit", "-q", "-m", "init"]);
    f.git(&["config", "core.symlinks", "false"]);
    std::fs::remove_file(f.path().join("link")).unwrap();
    std::fs::write(f.path().join("link"), "target").unwrap();
    std::fs::set_permissions(
        f.path().join("link"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(
        s.unstaged, 0,
        "the owner-exec bit of a core.symlinks=false checkout is not tracked"
    );
}

#[test]
fn n6_local_remotes_require_targets_and_use_the_tracking_branch_name() {
    // Local upstream "." with a missing merge ref has no remote.
    let f = Fixture::new();
    f.commit_files(&[("a", "a\n")], "init");
    f.git(&["config", "branch.main.remote", "."]);
    f.git(&["config", "branch.main.merge", "refs/heads/gone"]);
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(s.remote_name, None);
    assert_eq!(s.remote_branch, None);

    // Unborn branch with pushRemote "." has no push remote.
    let g = Fixture::new();
    common::git(g.path(), &["init", "-q", "-b", "unborn"]);
    common::git(g.path(), &["config", "user.email", "t@t"]);
    common::git(g.path(), &["config", "user.name", "t"]);
    common::git(g.path(), &["config", "branch.unborn.remote", "."]);
    common::git(g.path(), &["config", "branch.unborn.pushRemote", "."]);
    let s = status(&mut cache, g.path(), &unlimited());
    assert_eq!(s.push_remote_name, None);

    // Custom fetch refspec mapping to origin/other reports the tracking branch name.
    let h = Fixture::new();
    h.commit_files(&[("a", "0\n")], "init");
    h.git(&["remote", "add", "origin", "https://example.com/repo.git"]);
    h.git(&[
        "config",
        "remote.origin.fetch",
        "+refs/heads/main:refs/remotes/origin/other",
    ]);
    h.git(&["config", "branch.main.remote", "origin"]);
    h.git(&["config", "branch.main.merge", "refs/heads/main"]);
    h.write("a", "1\n");
    h.commit("ahead");
    h.git(&["update-ref", "refs/remotes/origin/other", "HEAD~1"]);
    let s = status(&mut cache, h.path(), &unlimited());
    assert_eq!(s.remote_name.as_deref(), Some("origin"));
    assert_eq!(s.remote_branch.as_deref(), Some("other"));
    assert_eq!(s.ahead, 1);
}

#[test]
fn fifo_deleted_subcount_survives_caps_and_is_thread_independent() {
    let f = Fixture::new();
    f.commit_files(&[("a", "a\n"), ("b", "b\n"), ("z", "z\n")], "init");
    std::fs::remove_file(f.path().join("z")).unwrap();
    let fifo = std::ffi::CString::new(f.path().join("z").as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `fifo` is a live NUL-terminated path in the test's private temp directory;
    // `mkfifo` only reads it and has no other preconditions.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    f.write("a", "changed a\n");
    f.write("b", "changed b\n");
    for threads in [1usize, 2, 4] {
        for cap in [1usize, 2, 3] {
            let opts = QueryOptions {
                max_num_unstaged: cap as i64,
                num_threads: threads,
                ..unlimited()
            };
            let s = status_within(f.path(), opts);
            assert_eq!(s.unstaged, cap.min(3));
            assert_eq!(
                s.unstaged_deleted, 1,
                "threads={threads} cap={cap}: FIFO deletion must not depend on the cap"
            );
        }
    }
    // An intent-to-add path replaced by a FIFO is also a typechange, not an unstaged addition.
    let g = Fixture::new();
    g.commit_files(&[("base", "b\n")], "init");
    std::fs::write(g.path().join("x"), b"").unwrap();
    g.git(&["add", "-N", "x"]);
    std::fs::remove_file(g.path().join("x")).unwrap();
    let fifo = std::ffi::CString::new(g.path().join("x").as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `fifo` is a live NUL-terminated path in the test's private temp directory;
    // `mkfifo` only reads it and has no other preconditions.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let mut cache = VcsCache::new();
    let s = status(&mut cache, g.path(), &unlimited());
    assert_eq!(s.unstaged, 1);
    assert_eq!(s.unstaged_deleted, 1);
    assert_eq!(
        s.untracked, 0,
        "p10k/gitstatusd parity: the replacement file is not counted as untracked"
    );
}

#[test]
fn f8_unreadable_directory_is_not_cached_as_empty() {
    // SAFETY: `geteuid` has no preconditions and does not dereference pointers.
    // SAFETY: `geteuid` has no preconditions and does not dereference pointers.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipping f8: running as root bypasses the mode-000 restriction");
        return;
    }
    let f = Fixture::new();
    f.commit_files(&[("sub/tracked.txt", "t\n")], "init");
    f.write("sub/u1", "1\n");
    f.write("sub/u2", "2\n");
    let sub = f.path().join("sub");
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o000)).unwrap();
    let mut cache = VcsCache::new();
    assert_eq!(status(&mut cache, f.path(), &unlimited()).untracked, 0);
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(
        s.untracked, 2,
        "a permission change must invalidate the directory listing"
    );
}

#[test]
fn f9_stash_drop_of_non_top_entry_is_not_cached() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "0\n")], "init");
    for value in ["1\n", "2\n"] {
        f.write("a.txt", value);
        f.git(&["stash", "push", "-q", "-m", value.trim()]);
    }
    let mut cache = VcsCache::new();
    assert_eq!(status(&mut cache, f.path(), &unlimited()).stash, 2);
    f.git(&["stash", "drop", "-q", "stash@{1}"]);
    assert_eq!(status(&mut cache, f.path(), &unlimited()).stash, 1);
}

#[test]
fn f10_unstaged_deleted_does_not_depend_on_thread_count() {
    let f = Fixture::new();
    for d in 0..8 {
        for i in 0..3 {
            f.write(&format!("d{d}/a{i}.txt"), "x\n");
        }
        for i in 0..2 {
            f.write(&format!("d{d}/z{i}.txt"), "z\n");
        }
    }
    f.commit("init");
    for d in 0..8 {
        for i in 0..3 {
            f.write(&format!("d{d}/a{i}.txt"), "changed\n");
        }
        for i in 0..2 {
            std::fs::remove_file(f.path().join(format!("d{d}/z{i}.txt"))).unwrap();
        }
    }
    let mut seen = None;
    for threads in [1usize, 2, 3, 4, 8] {
        let opts = QueryOptions {
            num_threads: threads,
            ..unlimited()
        };
        let mut cache = VcsCache::new();
        let s = status(&mut cache, f.path(), &opts);
        assert_eq!(s.unstaged, 40, "24 modified + 16 deleted");
        let value = (s.unstaged_deleted, s.unstaged);
        if let Some(previous) = seen {
            assert_eq!(value, previous, "thread count {threads} changed the counts");
        }
        seen = Some(value);
    }
    let opts = QueryOptions {
        max_num_unstaged: 4,
        num_threads: 4,
        ..unlimited()
    };
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &opts);
    assert_eq!(s.unstaged, 4);
    assert_eq!(
        s.unstaged_deleted, 4,
        "the deleted sub-count is capped by the reported unstaged count"
    );
}

#[test]
fn f11_f12_push_and_local_upstream_fields_follow_tracking_refs() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "0\n")], "init");
    f.git(&["remote", "add", "origin", "https://example.com/repo.git"]);
    f.git(&["checkout", "-q", "-b", "feature"]);
    f.write("a.txt", "1\n");
    f.commit("feature");
    let head = f.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let previous = f.git(&["rev-parse", "HEAD~1"]).trim().to_owned();
    f.git(&["update-ref", "refs/remotes/origin/feature", &previous]);
    f.git(&["config", "branch.feature.pushRemote", "origin"]);
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &unlimited());
    assert_eq!(s.push_remote_name.as_deref(), Some("origin"));
    assert_eq!(
        s.push_ahead, 1,
        "push tracking uses refs/remotes/origin/<local branch>"
    );
    assert_eq!(s.push_behind, 0);
    assert_eq!(s.commit.as_deref(), Some(head.as_str()));

    // Local upstream '.'.
    let g = Fixture::new();
    g.commit_files(&[("a.txt", "0\n")], "init");
    g.git(&["checkout", "-q", "-b", "topic"]);
    g.write("a.txt", "1\n");
    g.commit("topic");
    g.git(&["branch", "--set-upstream-to=main"]);
    let mut cache = VcsCache::new();
    let s = status(&mut cache, g.path(), &unlimited());
    assert_eq!(s.remote_name.as_deref(), Some("."));
    assert_eq!(s.remote_branch.as_deref(), Some("main"));
    assert_eq!(s.remote_url.as_deref(), Some(""));
    assert_eq!(s.ahead, 1);
    assert_eq!(s.behind, 0);

    // A local push remote keeps the "." name and empty URL.
    g.git(&["config", "branch.topic.pushRemote", "."]);
    let s = status(&mut cache, g.path(), &unlimited());
    assert_eq!(s.push_remote_name.as_deref(), Some("."));
    assert_eq!(s.push_remote_url.as_deref(), Some(""));

    // A custom fetch refspec must resolve the tracking ref through the refspec.
    let h = Fixture::new();
    h.commit_files(&[("a.txt", "0\n")], "init");
    h.git(&["remote", "add", "origin", "https://example.com/repo.git"]);
    h.git(&[
        "config",
        "remote.origin.fetch",
        "+refs/heads/*:refs/remotes/mirror/*",
    ]);
    h.git(&["config", "branch.main.remote", "origin"]);
    h.git(&["config", "branch.main.merge", "refs/heads/main"]);
    h.write("a.txt", "1\n");
    h.commit("ahead");
    h.git(&["update-ref", "refs/remotes/mirror/main", "HEAD~1"]);
    let mut cache = VcsCache::new();
    let s = status(&mut cache, h.path(), &unlimited());
    assert_eq!(s.remote_name.as_deref(), Some("origin"));
    assert_eq!(s.remote_branch.as_deref(), Some("main"));
    assert_eq!(s.ahead, 1);
    assert_eq!(s.behind, 0);
}

#[test]
fn f14_unshallow_invalidates_ahead_behind_cache() {
    let origin = tempfile::tempdir().unwrap();
    common::git(origin.path(), &["init", "-q", "-b", "main"]);
    common::git(origin.path(), &["config", "user.email", "t@t"]);
    common::git(origin.path(), &["config", "user.name", "t"]);
    for (name, value) in [("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")] {
        std::fs::write(origin.path().join(name), value).unwrap();
        common::git(origin.path(), &["add", name]);
        common::git(origin.path(), &["commit", "-q", "-m", name]);
    }
    let root = tempfile::tempdir().unwrap();
    let clone = root.path().join("clone");
    let url = format!("file://{}", origin.path().display());
    common::git(
        root.path(),
        &["clone", "-q", "--depth", "1", &url, clone.to_str().unwrap()],
    );
    common::git(&clone, &["config", "user.email", "t@t"]);
    common::git(&clone, &["config", "user.name", "t"]);
    common::git(
        &clone,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
    );
    let b = common::git(origin.path(), &["rev-parse", "HEAD~1"])
        .trim()
        .to_owned();
    common::git(&clone, &["fetch", "-q", "--depth", "1", "origin", &b]);
    common::git(&clone, &["update-ref", "refs/remotes/origin/other", &b]);
    common::git(&clone, &["config", "branch.main.remote", "origin"]);
    common::git(&clone, &["config", "branch.main.merge", "refs/heads/other"]);

    let mut cache = VcsCache::new();
    let before = status(&mut cache, &clone, &unlimited());
    assert_eq!(before.ahead, 1);
    assert_eq!(
        before.behind, 1,
        "shallow history has no visible merge base"
    );

    common::git(&clone, &["fetch", "-q", "--unshallow", "origin"]);
    let after = status(&mut cache, &clone, &unlimited());
    assert_eq!(after.ahead, 1);
    assert_eq!(
        after.behind, 0,
        "unshallowing changes the graph without changing endpoint oids"
    );
}

#[test]
fn f13_dirty_index_limit_keeps_conflict_count_and_unknown_presence() {
    let f = Fixture::new();
    for i in 0..20 {
        f.write(&format!("f{i}.txt"), "base\n");
    }
    f.commit("base");
    f.git(&["checkout", "-q", "-b", "side"]);
    f.write("f0.txt", "side\n");
    f.commit("side");
    f.git(&["checkout", "-q", "main"]);
    f.write("f0.txt", "main\n");
    f.commit("main");
    f.git(&["checkout", "-q", "side"]);
    let output = std::process::Command::new("git")
        .args(["merge", "main"])
        .current_dir(f.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let opts = QueryOptions {
        dirty_max_index_size: 5,
        ..unlimited()
    };
    let mut cache = VcsCache::new();
    let s = status(&mut cache, f.path(), &opts);
    assert_eq!(s.conflicted, 1);
    assert_eq!(s.has_conflicted, p11k_gitstatus::Presence::Unknown);
    assert_eq!(s.has_unstaged, p11k_gitstatus::Presence::Unknown);
    assert_eq!(s.unstaged, 0);
    assert_eq!(s.staged, 0);
}

#[test]
fn f15_corrupt_head_is_an_error() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    std::fs::write(f.path().join(".git/HEAD"), b"garbage\n").unwrap();
    let mut cache = VcsCache::new();
    let result = cache.query(&p11k_gitstatus::Query {
        cwd: f.path(),
        options: &unlimited(),
        cancel: &|| false,
    });
    assert!(
        result.is_err(),
        "a corrupt HEAD must not look like an unborn repository"
    );
}

#[test]
fn f18_f19_config_and_zero_caps_match_gitstatusd() {
    let f = Fixture::new();
    f.commit_files(
        &[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")],
        "init",
    );
    f.write("u.txt", "u\n");
    f.git(&["config", "status.showUntrackedFiles", "off"]);
    let mut cache = VcsCache::new();
    assert_eq!(status(&mut cache, f.path(), &unlimited()).untracked, 0);
    f.git(&["config", "status.showUntrackedFiles", "normal"]);
    f.git(&["update-index", "--skip-worktree", "a.txt"]);
    f.git(&["update-index", "--assume-unchanged", "b.txt"]);
    let mut cache = VcsCache::new();
    let s = status_default(&mut cache, f.path());
    assert_eq!(s.skip_worktree, 1);
    assert_eq!(s.assume_unchanged, 1);
    let opts = QueryOptions {
        max_num_staged: 0,
        max_num_conflicted: 0,
        ..unlimited()
    };
    let s = status(&mut cache, f.path(), &opts);
    assert_eq!(s.skip_worktree, 0);
    assert_eq!(s.assume_unchanged, 0);
}

#[test]
fn f20_error_paths_respect_the_cache_bound() {
    let mut cache = VcsCache::new();
    let mut fixtures = Vec::new();
    for _ in 0..12 {
        let f = Fixture::new();
        f.commit_files(&[("a.txt", "a\n")], "init");
        std::fs::write(f.path().join(".git/index"), b"corrupt").unwrap();
        let error = cache
            .query(&p11k_gitstatus::Query {
                cwd: f.path(),
                options: &unlimited(),
                cancel: &|| false,
            })
            .expect_err("a corrupt index must return an error");
        assert!(matches!(error, p11k_gitstatus::Error::Git(_)), "{error:?}");
        fixtures.push(f);
    }
    assert!(
        cache.len() <= 8,
        "error paths must still evict; len {}",
        cache.len()
    );
}
