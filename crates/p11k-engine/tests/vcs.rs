//! End-to-end VCS segment tests: real git repositories, the prompt-time environment snapshot,
//! custom content and the p10k-compatible default formatter.
//!
//! The VCS query is asynchronous; every assertion polls the rendered tmux pane for the newest
//! header line, so there are no fixed sleeps and no timing assumptions about how long a small
//! repository takes to scan.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use common::*;

fn config(body: &str) -> String {
    format!(
        r#"version = 1

[layout]
left = [[{{ text = "V>" }}, {{ segment = "vcs" }}]]
right = []
prompt-add-newline = 0
show-ruler = false

{body}
"#
    )
}

fn header_line(screen: &str) -> Option<&str> {
    screen
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with("V>"))
}

fn wait_header(session: &Session, needle: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen).is_some_and(|line| line.contains(needle))
    });
    assert!(
        header_line(&screen).is_some_and(|line| line.contains(needle)),
        "the header did not show {needle:?}; screen: {screen:?}"
    );
    screen
}

fn run_git(dir: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap_or_else(|error| panic!("git {:?}: {error}", args))
}

fn git_ok(dir: &Path, args: &[&str]) -> String {
    let output = run_git(dir, args);
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn git_commit(dir: &Path, message: &str, files: &[(&str, &str)]) {
    for (name, content) in files {
        std::fs::write(dir.join(name), content).unwrap();
    }
    git_ok(dir, &["add", "."]);
    git_ok(dir, &["commit", "-q", "-m", message]);
}

struct Repo {
    _root: tempfile::TempDir,
    path: PathBuf,
}

impl Repo {
    fn new() -> Self {
        assert_on_path("git");
        let root = tempfile::tempdir().expect("tempdir");
        let root_canonical = std::fs::canonicalize(root.path()).expect("canonical tempdir");
        let path = root_canonical.join("repo");
        std::fs::create_dir(&path).unwrap();
        git_ok(&path, &["init", "-q", "-b", "main"]);
        git_ok(&path, &["config", "user.email", "vcs-test@example.com"]);
        git_ok(&path, &["config", "user.name", "VCS Test"]);
        git_commit(
            &path,
            "base",
            &[("a", "base\n"), ("b", "base\n"), ("c", "base\n")],
        );
        Self { _root: root, path }
    }

    fn conflict(&self) {
        git_ok(&self.path, &["checkout", "-q", "-b", "side"]);
        git_commit(&self.path, "side", &[("a", "side\n")]);
        git_ok(&self.path, &["checkout", "-q", "main"]);
        git_commit(&self.path, "main", &[("a", "main\n")]);
        let merge = run_git(&self.path, &["merge", "side"]);
        assert!(!merge.status.success(), "the fixture merge should conflict");
    }
}

#[test]
fn default_formatter_shows_branch_and_capped_dirty_counts() {
    let repo = Repo::new();
    let cfg = config(
        r#"[segments.vcs.behavior]
branch-icon = ""
staged-icon = ""
unstaged-icon = ""
untracked-icon = ""
tag-icon = ""
stash-icon = ""
remote-branch-icon = ""
ahead-icon = ""
behind-icon = ""
loading-icon = ""
max-num-staged = 2
max-num-unstaged = 2
max-num-untracked = 2
"#,
    );
    let session = Session::start_with_config_in("zsh", &cfg, &repo.path);
    wait_header(&session, "main");

    for name in ["a", "b", "c"] {
        std::fs::write(repo.path.join(name), "changed\n").unwrap();
    }
    for name in ["s1", "s2", "s3"] {
        std::fs::write(repo.path.join(name), "staged\n").unwrap();
    }
    git_ok(&repo.path, &["add", "s1", "s2", "s3"]);
    for name in ["u1", "u2", "u3"] {
        std::fs::write(repo.path.join(name), "untracked\n").unwrap();
    }
    session.send("true");
    let screen = wait_header(&session, "main 2 2 2");
    assert!(
        !header_line(&screen).unwrap_or("").contains("main 3 3 3"),
        "the staged/unstaged/untracked caps were not applied: {screen:?}"
    );

    session.send("exit");
    assert!(session.wait_for_exit(Duration::from_secs(10)));
}

#[test]
fn state_action_and_conflicted_state_follow_the_configured_policy() {
    let repo = Repo::new();
    let content = r#"[segments.vcs]
content = "{state}|{action}|{branch}|{staged}|{unstaged}|{conflicted}"

[segments.vcs.behavior]
max-num-staged = 5
max-num-unstaged = 5
max-num-conflicted = 5
"#;
    let session = Session::start_with_config_in("zsh", &config(content), &repo.path);
    wait_header(&session, "CLEAN||main|0|0|0");

    std::fs::write(repo.path.join("a"), "changed\n").unwrap();
    session.send("true");
    wait_header(&session, "MODIFIED||main|0|1|0");

    git_ok(&repo.path, &["add", "a"]);
    session.send("true");
    wait_header(&session, "MODIFIED||main|1|0|0");

    git_ok(&repo.path, &["reset", "--hard", "-q"]);
    repo.conflict();
    session.send("true");
    wait_header(&session, "MERGING|merge|main|0|0|1");

    // Drop MERGE_HEAD to leave the index conflict without an in-progress action.
    std::fs::remove_file(repo.path.join(".git/MERGE_HEAD")).unwrap();
    session.send("true");
    wait_header(&session, "CONFLICTED||main|0|0|1");
    session.send("exit");
    assert!(session.wait_for_exit(Duration::from_secs(10)));

    // conflicted-state=false reproduces p10k: conflict-only is CLEAN, and a conflict plus an
    // unstaged change is MODIFIED.
    let p10k = config(&format!("{content}\nconflicted-state = false\n"));
    let session = Session::start_with_config_in("zsh", &p10k, &repo.path);
    wait_header(&session, "CLEAN||main|0|0|1");
    std::fs::write(repo.path.join("b"), "changed\n").unwrap();
    session.send("true");
    wait_header(&session, "MODIFIED||main|0|1|1");
    session.send("exit");
    assert!(session.wait_for_exit(Duration::from_secs(10)));
}

#[test]
fn git_dir_and_work_tree_come_from_the_prompt_environment_snapshot() {
    let repo = Repo::new();
    let cwd = tempfile::tempdir().expect("non-repository cwd");
    let cfg = config(
        r#"[segments.vcs]
content = "{workdir}|{branch}|{unstaged}"
"#,
    );
    let session = Session::start_with_config_in("zsh", &cfg, cwd.path());
    // No repository: the segment is hidden, leaving only the V> label.
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen).is_some_and(|line| line.trim() == "V>")
    });
    assert!(header_line(&screen).is_some_and(|line| line.trim() == "V>"));

    session.send(&format!(
        "export GIT_DIR='{}' GIT_WORK_TREE='{}'",
        repo.path.join(".git").display(),
        repo.path.display()
    ));
    wait_header(&session, &format!("{}|main|0", repo.path.display()));

    session.send(&format!(
        "printf 'changed\\n' >> '{}'",
        repo.path.join("a").display()
    ));
    wait_header(&session, &format!("{}|main|1", repo.path.display()));

    session.send("unset GIT_DIR GIT_WORK_TREE");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen).is_some_and(|line| line.trim() == "V>")
    });
    assert!(
        header_line(&screen).is_some_and(|line| line.trim() == "V>"),
        "initial nonrepository header: {screen:?}"
    );
    session.send("exit");
    assert!(session.wait_for_exit(Duration::from_secs(10)));
}

#[test]
fn disabled_workdir_pattern_hides_the_segment() {
    let repo = Repo::new();
    let cfg = config(&format!(
        r#"[segments.vcs]
content = "VISIBLE"

[segments.vcs.behavior]
disabled-workdir-pattern = "{}/**"
"#,
        repo.path.display()
    ));
    let session = Session::start_with_config_in("zsh", &cfg, &repo.path);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen).is_some_and(|line| line.trim() == "V>")
    });
    assert!(
        header_line(&screen).is_some_and(|line| line.trim() == "V>"),
        "a disabled workdir must hide the segment after the query completes; screen: {screen:?}"
    );
    let headers_before = screen
        .lines()
        .filter(|line| line.trim_start().starts_with("V>"))
        .count();
    session.send("true");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen
            .lines()
            .filter(|line| line.trim_start().starts_with("V>"))
            .count()
            > headers_before
    });
    assert!(
        screen
            .lines()
            .filter(|line| line.trim_start().starts_with("V>"))
            .count()
            > headers_before,
        "the next prompt did not appear: {screen:?}"
    );
    assert!(
        header_line(&screen).is_some_and(|line| line.trim() == "V>"),
        "the disabled segment appeared after a command; screen: {screen:?}"
    );
    session.send("exit");
    assert!(session.wait_for_exit(Duration::from_secs(10)));
}
