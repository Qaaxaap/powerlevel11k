//! Root-required context tests. `just test` / `just full-check` run them through the xtask root
//! phase; `just test-root` runs only this target. Plain `cargo test` leaves them ignored.

mod common;

use std::time::Duration;

use common::*;

const ROOT_STATE_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "CTX:" }, { segment = "context" }, { text = "PROBE:{env:P11K_CTX_PROBE}" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.context]
content = "{user}@{host_short}"

[segments.context.states.ROOT]
content = "ROOT:{user}@{host_short}"

[segments.context.states.REMOTE_SUDO]
content = "REMOTE_SUDO:{user}@{host_short}"

[segments.context.states.REMOTE]
content = "REMOTE:{user}@{host_short}"

[segments.context.states.SUDO]
content = "SUDO:{user}@{host_short}"

[segments.context.states.DEFAULT]
content = "DEFAULT:{user}@{host_short}"
"#;

const ROOT_DEFAULT_USER_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "CTX:" }, { segment = "context" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.context]
content = "{user}@{host}"

[segments.context.behavior]
default-user = "root"
always-show-context = false
"#;

const ROOT_INPUT_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "H>" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "I:" }, { segment = "context" }, { text = " T:" }, { segment = "time" }]]
right = []

[segments.context.states.ROOT]
content = "ROOT"

[segments.context.states.DEFAULT]
content = "DEFAULT"

[segments.time.behavior]
format = "%Z"
"#;

fn assert_root() {
    assert_eq!(
        rustix::process::geteuid().as_raw(),
        0,
        "this test requires root; run it with just test-root"
    );
}

struct TestWho {
    _dir: tempfile::TempDir,
    path_env: String,
}

fn fake_who(script: &str) -> TestWho {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("who tempdir");
    let path = dir.path().join("who");
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).expect("write fake who");
    let mut permissions = std::fs::metadata(&path)
        .expect("fake who metadata")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions).expect("chmod fake who");
    let original = std::env::var("PATH").unwrap_or_default();
    TestWho {
        path_env: format!("PATH='{}':{original}", dir.path().display()),
        _dir: dir,
    }
}

fn local_who() -> TestWho {
    fake_who("exit 0")
}

fn normalized_header_line(screen: &str) -> Option<String> {
    screen
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with("CTX:"))
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn wait_for_header(session: &Session, predicate: impl Fn(&str) -> bool) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        normalized_header_line(screen).is_some_and(|line| predicate(&line))
    });
    assert!(
        normalized_header_line(&screen).is_some_and(|line| predicate(&line)),
        "header did not match; screen: {screen:?}"
    );
    screen
}

#[test]
#[ignore = "requires root; run with just test or just test-root"]
fn root_state_wins_over_remote_and_sudo() {
    assert_root();
    let who = local_who();
    let env = format!(
        "{} SSH_CONNECTION='198.51.100.1 1234 198.51.100.2 22' SUDO_COMMAND='/bin/true' P11K_CTX_PROBE=start",
        who.path_env
    );
    let session = Session::start_with_config_env_and_size("zsh", ROOT_STATE_CONFIG, &env, 240, 12);
    let screen = wait_for_header(&session, |line| {
        line.contains("ROOT:root@") && line.contains("PROBE:start")
    });
    let line = normalized_header_line(&screen).expect("header");
    assert!(
        line.starts_with("CTX: ROOT:root@") && line.ends_with("PROBE:start"),
        "root must select ROOT with remote and sudo variables; screen: {screen:?}"
    );

    session.send("unset SSH_CONNECTION SUDO_COMMAND; export P11K_CTX_PROBE=after");
    let screen = wait_for_header(&session, |line| line.ends_with("PROBE:after"));
    let line = normalized_header_line(&screen).expect("header");
    assert!(
        line.starts_with("CTX: ROOT:root@"),
        "root must stay ROOT after clearing remote and sudo variables; screen: {screen:?}"
    );

    session.send("export SUDO_COMMAND='/bin/true' P11K_CTX_PROBE=sudo_after");
    let screen = wait_for_header(&session, |line| line.ends_with("PROBE:sudo_after"));
    let line = normalized_header_line(&screen).expect("header");
    assert!(
        line.starts_with("CTX: ROOT:root@"),
        "root must stay ROOT when the shell exports SUDO_COMMAND; screen: {screen:?}"
    );
}

#[test]
#[ignore = "requires root; run with just test or just test-root"]
fn root_default_user_shortens_local_context_only() {
    assert_root();
    let who = local_who();
    let env = format!("{} SSH_CONNECTION= SSH_CLIENT= SSH_TTY=", who.path_env);
    let session =
        Session::start_with_config_env_and_size("zsh", ROOT_DEFAULT_USER_CONFIG, &env, 240, 12);
    let screen = wait_for_header(&session, |line| line == "CTX: root");
    assert_eq!(
        normalized_header_line(&screen),
        Some("CTX: root".to_owned())
    );

    let always = ROOT_DEFAULT_USER_CONFIG
        .replace("always-show-context = false", "always-show-context = true");
    let who = local_who();
    let env = format!("{} SSH_CONNECTION= SSH_CLIENT= SSH_TTY=", who.path_env);
    let session = Session::start_with_config_env_and_size("zsh", &always, &env, 240, 12);
    let screen = wait_for_header(&session, |line| line.starts_with("CTX: root@"));
    assert!(normalized_header_line(&screen).is_some_and(|line| line.starts_with("CTX: root@")));

    let who = local_who();
    let env = format!(
        "{} SSH_CONNECTION='198.51.100.1 1234 198.51.100.2 22'",
        who.path_env
    );
    let session =
        Session::start_with_config_env_and_size("zsh", ROOT_DEFAULT_USER_CONFIG, &env, 240, 12);
    let screen = wait_for_header(&session, |line| line.starts_with("CTX: root@"));
    assert!(
        normalized_header_line(&screen).is_some_and(|line| line.starts_with("CTX: root@")),
        "remote root must keep the full context; screen: {screen:?}"
    );

    let mismatched =
        ROOT_DEFAULT_USER_CONFIG.replace("default-user = \"root\"", "default-user = \"other\"");
    let who = local_who();
    let env = format!("{} SSH_CONNECTION= SSH_CLIENT= SSH_TTY=", who.path_env);
    let session = Session::start_with_config_env_and_size("zsh", &mismatched, &env, 240, 12);
    let screen = wait_for_header(&session, |line| line.starts_with("CTX: root@"));
    assert!(normalized_header_line(&screen).is_some_and(|line| line.starts_with("CTX: root@")));

    let hidden =
        format!("{ROOT_DEFAULT_USER_CONFIG}\n[segments.context.states.ROOT]\ncontent = \"\"\n");
    let who = local_who();
    let env = format!("{} SSH_CONNECTION= SSH_CLIENT= SSH_TTY=", who.path_env);
    let session = Session::start_with_config_env_and_size("zsh", &hidden, &env, 240, 12);
    let screen = wait_for_header(&session, |line| line == "CTX:");
    assert_eq!(normalized_header_line(&screen), Some("CTX:".to_owned()));
}

#[test]
#[ignore = "requires root; run with just test or just test-root"]
fn root_context_renders_in_the_input_row() {
    assert_root();
    let who = local_who();
    let env = format!(
        "{} SSH_CONNECTION= SSH_CLIENT= SSH_TTY= TZ=UTC",
        who.path_env
    );
    let session = Session::start_with_config_env_and_size("zsh", ROOT_INPUT_CONFIG, &env, 240, 12);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("I:") && line.contains("ROOT") && line.contains("UTC")
        })
    });
    assert!(
        screen.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("I:") && line.contains("ROOT") && line.contains("UTC")
        }),
        "the input row did not render root context and time; screen: {screen:?}"
    );
}
