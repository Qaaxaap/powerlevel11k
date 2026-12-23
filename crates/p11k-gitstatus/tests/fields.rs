mod common;

use common::{Fixture, git, query, query_default, unlimited};
use p11k_gitstatus::{Error, ObjectFormat, Query, QueryOptions, QueryOutcome, RefFormat, VcsCache};

#[test]
fn tag_selection_is_lexicographically_largest_at_head() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    f.git(&["tag", "v10"]);
    f.git(&["tag", "v2"]);
    let mut cache = VcsCache::new();
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.tag.as_deref(), Some("v2"), "v2 sorts after v10");
    f.git(&["tag", "-a", "v3", "-m", "annotated"]);
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(
        s.tag.as_deref(),
        Some("v3"),
        "annotated tag is peeled and compared"
    );
    // A tag on another commit must not win.
    f.commit_files(&[("b.txt", "b\n")], "second");
    f.git(&["tag", "v99"]);
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(
        s.tag.as_deref(),
        Some("v99"),
        "only the tag at the new HEAD wins"
    );
    f.git(&["reset", "--hard", "HEAD~1"]);
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.tag.as_deref(), Some("v3"), "v99 no longer points at HEAD");
}

#[test]
fn nested_tag_names_follow_git() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    // p10k/gitstatusd currently only reads top-level tags, but git accepts nested tag names;
    // p11k follows git.
    f.git(&["tag", "release/v9"]);
    let mut cache = VcsCache::new();
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.tag.as_deref(), Some("release/v9"));
    f.git(&["tag", "v0"]);
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.tag.as_deref(), Some("v0"), "v0 sorts after release/v9");
}

#[test]
fn stash_count_changes() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    f.write("a.txt", "changed\n");
    f.git(&["stash", "push", "-q", "-m", "one"]);
    f.write("a.txt", "changed again\n");
    f.git(&["stash", "push", "-q", "-m", "two"]);
    let mut cache = VcsCache::new();
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.stash, 2);
    f.git(&["stash", "drop", "-q", "stash@{0}"]);
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.stash, 1);
}

#[test]
fn upstream_and_push_remote_fields() {
    let f = Fixture::new();
    let origin = tempfile::tempdir().unwrap();
    git(origin.path(), &["init", "-q", "--bare", "-b", "main"]);
    f.commit_files(&[("a.txt", "a\n")], "init");
    f.git(&["remote", "add", "origin", origin.path().to_str().unwrap()]);
    f.git(&["push", "-q", "-u", "origin", "main"]);
    f.git(&[
        "remote",
        "set-url",
        "origin",
        "https://user:secret@example.com/repo.git",
    ]);
    f.write("a.txt", "ahead\n");
    f.commit("ahead");
    let mut cache = VcsCache::new();
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.remote_name.as_deref(), Some("origin"));
    assert_eq!(s.remote_branch.as_deref(), Some("main"));
    assert_eq!(
        s.remote_url.as_deref(),
        Some("https://example.com/repo.git")
    );
    assert_eq!((s.ahead, s.behind), (1, 0));
    // p10k push remote: pushDefault selects origin, same tracking ref.
    f.git(&["config", "remote.pushDefault", "origin"]);
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.push_remote_name.as_deref(), Some("origin"));
    assert_eq!(
        s.push_remote_url.as_deref(),
        Some("https://example.com/repo.git")
    );
    assert_eq!((s.push_ahead, s.push_behind), (1, 0));
}

#[test]
fn missing_fetch_refspec_hides_remote_like_p10k() {
    let f = Fixture::new();
    let origin = tempfile::tempdir().unwrap();
    git(origin.path(), &["init", "-q", "--bare", "-b", "main"]);
    f.commit_files(&[("a.txt", "a\n")], "init");
    f.git(&["remote", "add", "origin", origin.path().to_str().unwrap()]);
    f.git(&["push", "-q", "-u", "origin", "main"]);
    f.git(&["config", "--unset-all", "remote.origin.fetch"]);
    let mut cache = VcsCache::new();
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.remote_name, None);
    assert_eq!(s.remote_branch, None);
    assert_eq!(s.remote_url, None);
    assert_eq!((s.ahead, s.behind), (0, 0));
}

#[test]
fn conflict_actions_merge_cherry_pick_and_revert() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "base\n")], "base");
    f.git(&["checkout", "-q", "-b", "side"]);
    f.write("a.txt", "side\n");
    f.commit("side");
    f.git(&["checkout", "-q", "main"]);
    f.write("a.txt", "main\n");
    f.commit("main");
    // Merge conflict.
    let out = std::process::Command::new("git")
        .args(["merge", "side"])
        .current_dir(f.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let mut cache = VcsCache::new();
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.action.as_deref(), Some("merge"));
    f.git(&["merge", "--abort"]);
    // Cherry-pick conflict.
    let out = std::process::Command::new("git")
        .args(["cherry-pick", "side"])
        .current_dir(f.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.action.as_deref(), Some("cherry"));
    f.git(&["cherry-pick", "--abort"]);
    // Revert conflict: revert the side change first on a clean branch state; use a commit that
    // conflicts with a later edit.
    f.write("a.txt", "reverted\n");
    f.commit("edit");
    let out = std::process::Command::new("git")
        .args(["revert", "--no-edit", "HEAD~1"])
        .current_dir(f.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.action.as_deref(), Some("revert"));
    f.git(&["revert", "--abort"]);
}

#[test]
fn bisect_action() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "one\n")], "one");
    f.git(&["tag", "good"]);
    f.commit_files(&[("a.txt", "two\n")], "two");
    f.git(&["bisect", "start"]);
    f.git(&["bisect", "bad", "HEAD"]);
    f.git(&["bisect", "good", "good"]);
    let mut cache = VcsCache::new();
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.action.as_deref(), Some("bisect"));
    f.git(&["bisect", "reset"]);
}

#[test]
fn commit_summary_truncation_and_multiline() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "first line\n\nbody line");
    let mut cache = VcsCache::new();
    let opts = QueryOptions {
        max_commit_summary_length: 256,
        ..unlimited()
    };
    let s = query(&mut cache, f.path(), &opts).expect("status");
    assert_eq!(s.commit_summary.as_deref(), Some("first line"));
    let opts = QueryOptions {
        max_commit_summary_length: 5,
        ..unlimited()
    };
    let s = query(&mut cache, f.path(), &opts).expect("status");
    assert_eq!(s.commit_summary.as_deref(), Some("first"));
}

#[test]
fn commit_encoding_is_reported() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    f.write("a.txt", "b\n");
    f.git(&["add", "a.txt"]);
    // Build a commit with a declared non-UTF-8 encoding header.
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "i18n.commitEncoding=ISO-8859-1",
            "commit",
            "-q",
            "-m",
            "café",
        ])
        .current_dir(f.path())
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut cache = VcsCache::new();
    let s = query_default(&mut cache, f.path()).expect("status");
    assert_eq!(s.commit_encoding.as_deref(), Some("ISO-8859-1"));
}

#[test]
fn not_repository_bare_and_cancellation() {
    let empty = tempfile::tempdir().unwrap();
    let mut cache = VcsCache::new();
    assert_eq!(query_default(&mut cache, empty.path()), None);

    let bare = tempfile::tempdir().unwrap();
    git(bare.path(), &["init", "-q", "--bare", "-b", "main"]);
    assert_eq!(query_default(&mut cache, bare.path()), None);

    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    let opts = unlimited();
    let err = cache
        .query(&Query {
            cwd: f.path(),
            options: &opts,
            cancel: &|| true,
        })
        .expect_err("cancelled");
    assert!(matches!(err, Error::Cancelled), "{err:?}");
}

#[test]
fn linked_worktree_and_main_worktree_are_distinct() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    let wt = tempfile::tempdir().unwrap();
    let wt_path = wt.path().join("linked");
    f.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "wt",
        wt_path.to_str().unwrap(),
    ]);
    std::fs::write(wt_path.join("a.txt"), "changed\n").unwrap();
    let mut cache = VcsCache::new();
    let main = query_default(&mut cache, f.path()).expect("main");
    let linked = query_default(&mut cache, &wt_path).expect("linked");
    assert_eq!(main.branch.as_deref(), Some("main"));
    assert!(!main.linked_worktree);
    assert_eq!(
        main.workdir,
        f.path().canonicalize().expect("canonical main")
    );
    assert_eq!(linked.branch.as_deref(), Some("wt"));
    assert!(linked.linked_worktree);
    assert_eq!(
        linked.workdir,
        wt_path.canonicalize().expect("canonical linked")
    );
    assert_eq!(linked.unstaged, 1);
    assert_eq!(main.unstaged, 0);
}

#[test]
fn cache_clear_and_length() {
    let f = Fixture::new();
    f.commit_files(&[("a.txt", "a\n")], "init");
    let mut cache = VcsCache::new();
    assert!(cache.is_empty());
    assert!(query_default(&mut cache, f.path()).is_some());
    assert_eq!(cache.len(), 1);
    cache.clear();
    assert!(cache.is_empty());
    let _ = RefFormat::Files;
    let _ = ObjectFormat::Sha1;
    let _ = QueryOutcome::NotRepository;
}
