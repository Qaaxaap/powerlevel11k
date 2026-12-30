//! End-to-end context segment tests. Remote is session-level (engine start environment plus the
//! `who` fallback); sudo comes from the prompt environment snapshot.

mod common;

use std::time::Duration;

use common::*;

const STATE_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "CTX:" }, { segment = "context" }, { text = " P:{env:P11K_CTX_PROBE}" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.context.states.ROOT]
content = ":ROOT:"

[segments.context.states.REMOTE_SUDO]
content = ":REMOTE_SUDO:"

[segments.context.states.REMOTE]
content = ":REMOTE:"

[segments.context.states.SUDO]
content = ":SUDO:"

[segments.context.states.DEFAULT]
content = ":DEFAULT:"
"#;

const VARIABLE_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "CTX:" }, { segment = "context" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.context]
content = "{user}|{host}|{host_short}"
"#;

const INPUT_CONFIG: &str = r#"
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

const DEFAULT_USER_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "CTX:" }, { segment = "context" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.context]
content = "{user}@{host}"

[segments.context.behavior]
default-user = "__USER__"
always-show-context = false
"#;

const DEFAULT_USER_HIDDEN_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "CTX:" }, { segment = "context" }, { text = "PROBE:{env:P11K_CTX_PROBE}" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.context]
content = "{user}@{host}"

[segments.context.behavior]
default-user = "__USER__"

[segments.context.states.DEFAULT]
content = ""

[segments.context.states.SUDO]
content = ""
"#;

fn current_user() -> String {
    let output = std::process::Command::new("id")
        .arg("-un")
        .output()
        .expect("id -un");
    assert!(output.status.success(), "id -un failed: {output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn header_line(screen: &str) -> Option<&str> {
    screen
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with("CTX:"))
}

fn normalized_header_line(screen: &str) -> Option<String> {
    header_line(screen).map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn wait_for_header(session: &Session, needle: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen).is_some_and(|line| line.contains(needle))
    });
    assert!(
        header_line(&screen).is_some_and(|line| line.contains(needle)),
        "the current header did not contain {needle:?}; screen: {screen:?}"
    );
    screen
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

fn start_with_who(env: &str, who: &TestWho) -> Session {
    let combined = if env.is_empty() {
        who.path_env.clone()
    } else {
        format!("{} {env}", who.path_env)
    };
    Session::start_with_config_env_and_size("zsh", STATE_CONFIG, &combined, 240, 12)
}

fn start(env: &str) -> (Session, TestWho) {
    let who = local_who();
    let session = start_with_who(env, &who);
    (session, who)
}

#[test]
fn states_follow_ssh_and_sudo_in_the_startup_environment() {
    let (session, _who) = start("");
    wait_for_header(&session, ":DEFAULT:");

    let (session, _who) = start("SSH_CONNECTION='198.51.100.1 1234 198.51.100.2 22'");
    wait_for_header(&session, ":REMOTE:");

    let (session, _who) = start("SSH_TTY='/dev/pts/9'");
    wait_for_header(&session, ":REMOTE:");

    let (session, _who) = start("SUDO_COMMAND='/bin/true'");
    wait_for_header(&session, ":SUDO:");

    let (session, _who) = start("SSH_CLIENT='198.51.100.1 1234 22' SUDO_COMMAND='/bin/true'");
    wait_for_header(&session, ":REMOTE_SUDO:");
}

#[test]
fn session_remote_is_fixed_and_sudo_follows_the_prompt_environment() {
    let (session, _who) = start("");
    wait_for_header(&session, ":DEFAULT:");
    session.send("export SUDO_COMMAND='/bin/true' P11K_CTX_PROBE=local_sudo");
    let screen = wait_for_header(&session, "P:local_sudo");
    assert!(
        header_line(&screen).is_some_and(|line| line.contains(":SUDO:")),
        "sudo in a local session must select SUDO; screen: {screen:?}"
    );
    session.send("unset SUDO_COMMAND; export P11K_CTX_PROBE=local_plain");
    let screen = wait_for_header(&session, "P:local_plain");
    assert!(
        header_line(&screen).is_some_and(|line| line.contains(":DEFAULT:")),
        "unsetting sudo must return to DEFAULT; screen: {screen:?}"
    );
    session
        .send("export SSH_CONNECTION='198.51.100.1 1234 198.51.100.2 22' P11K_CTX_PROBE=local_ssh");
    let screen = wait_for_header(&session, "P:local_ssh");
    assert!(
        header_line(&screen).is_some_and(|line| line.contains(":DEFAULT:")),
        "a shell-local SSH variable must not turn a local session remote; screen: {screen:?}"
    );

    let (session, _who) = start("SSH_CONNECTION='198.51.100.1 1234 198.51.100.2 22'");
    wait_for_header(&session, ":REMOTE:");
    session.send("unset SSH_CONNECTION; export P11K_CTX_PROBE=unset_ssh");
    let screen = wait_for_header(&session, "P:unset_ssh");
    assert!(
        header_line(&screen).is_some_and(|line| line.contains(":REMOTE:")),
        "unsetting SSH variables in the shell must keep the session remote; screen: {screen:?}"
    );

    session.send("export SUDO_COMMAND='/bin/true' P11K_CTX_PROBE=remote_sudo");
    let screen = wait_for_header(&session, "P:remote_sudo");
    assert!(
        header_line(&screen).is_some_and(|line| line.contains(":REMOTE_SUDO:")),
        "sudo must add REMOTE_SUDO on a remote session; screen: {screen:?}"
    );

    session.send("unset SUDO_COMMAND; export P11K_CTX_PROBE=remote_only");
    let screen = wait_for_header(&session, "P:remote_only");
    assert!(
        header_line(&screen).is_some_and(|line| line.contains(":REMOTE:")),
        "unsetting sudo must return to REMOTE; screen: {screen:?}"
    );
}

#[test]
fn who_fallback_detects_a_remote_session() {
    let remote = fake_who("printf '%s\\n' 'p11k pts/0 2026-12-30 00:00 (198.51.100.9)'");
    let session = start_with_who("", &remote);
    wait_for_header(&session, ":REMOTE:");

    let fallback = fake_who(
        "if [ \"$1\" = \"-m\" ]; then exit 1; fi\n\
         tty=$(tty 2>/dev/null) || exit 1\n\
         short=${tty#/dev/}\n\
         printf 'p11k %s 2026-12-30 00:00 (198.51.100.9)\\n' \"$short\"",
    );
    let session = start_with_who("", &fallback);
    wait_for_header(&session, ":REMOTE:");
}

#[test]
fn default_user_shortens_local_context_and_remote_or_always_keeps_full_context() {
    assert_on_path("id");
    let user = current_user();
    let config = DEFAULT_USER_CONFIG.replace("__USER__", &user);

    let who = local_who();
    let env = format!("{} SSH_CONNECTION= SSH_CLIENT= SSH_TTY=", who.path_env);
    let session = Session::start_with_config_env_and_size("zsh", &config, &env, 240, 12);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        normalized_header_line(screen).is_some_and(|line| line == format!("CTX: {user}"))
    });
    let expected_local = format!("CTX: {user}");
    assert_eq!(
        normalized_header_line(&screen),
        Some(expected_local),
        "default-user must shorten the local context to the user name; screen: {screen:?}"
    );

    let always = config.replace("always-show-context = false", "always-show-context = true");
    let who = local_who();
    let env = format!("{} SSH_CONNECTION= SSH_CLIENT= SSH_TTY=", who.path_env);
    let session = Session::start_with_config_env_and_size("zsh", &always, &env, 240, 12);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        normalized_header_line(screen)
            .is_some_and(|line| line.starts_with(&format!("CTX: {user}@")))
    });
    assert!(
        normalized_header_line(&screen)
            .is_some_and(|line| line.starts_with(&format!("CTX: {user}@"))),
        "always-show-context must keep the full local context; screen: {screen:?}"
    );

    let who = local_who();
    let env = format!(
        "{} SSH_CONNECTION='198.51.100.1 1234 198.51.100.2 22'",
        who.path_env
    );
    let session = Session::start_with_config_env_and_size("zsh", &config, &env, 240, 12);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        normalized_header_line(screen)
            .is_some_and(|line| line.starts_with(&format!("CTX: {user}@")))
    });
    assert!(
        normalized_header_line(&screen)
            .is_some_and(|line| line.starts_with(&format!("CTX: {user}@"))),
        "a remote session must keep the full context even with default-user; screen: {screen:?}"
    );

    let mismatched = config.replace(
        &format!("default-user = \"{user}\""),
        &format!("default-user = \"{user}-not\""),
    );
    let who = local_who();
    let env = format!("{} SSH_CONNECTION= SSH_CLIENT= SSH_TTY=", who.path_env);
    let session = Session::start_with_config_env_and_size("zsh", &mismatched, &env, 240, 12);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        normalized_header_line(screen)
            .is_some_and(|line| line.starts_with(&format!("CTX: {user}@")))
    });
    assert!(
        normalized_header_line(&screen)
            .is_some_and(|line| line.starts_with(&format!("CTX: {user}@"))),
        "a non-matching default-user must keep the full context; screen: {screen:?}"
    );

    let empty = config.replace(&format!("default-user = \"{user}\""), "default-user = \"\"");
    let who = local_who();
    let env = format!("{} SSH_CONNECTION= SSH_CLIENT= SSH_TTY=", who.path_env);
    let session = Session::start_with_config_env_and_size("zsh", &empty, &env, 240, 12);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        normalized_header_line(screen)
            .is_some_and(|line| line.starts_with(&format!("CTX: {user}@")))
    });
    assert!(
        normalized_header_line(&screen)
            .is_some_and(|line| line.starts_with(&format!("CTX: {user}@"))),
        "an empty default-user must keep the full context; screen: {screen:?}"
    );

    let state_content = format!(
        "{config}\n[segments.context.states.DEFAULT]\ncontent = \"STATE:{{user}}@{{host_short}}\"\n"
    );
    let who = local_who();
    let env = format!("{} SSH_CONNECTION= SSH_CLIENT= SSH_TTY=", who.path_env);
    let session = Session::start_with_config_env_and_size("zsh", &state_content, &env, 240, 12);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        normalized_header_line(screen).is_some_and(|line| line == format!("CTX: {user}"))
    });
    assert_eq!(
        normalized_header_line(&screen),
        Some(format!("CTX: {user}")),
        "default-user must also override a non-empty state content template; screen: {screen:?}"
    );
}

#[test]
fn default_user_hidden_states_stay_hidden() {
    assert_on_path("id");
    let user = current_user();
    let config = DEFAULT_USER_HIDDEN_CONFIG.replace("__USER__", &user);
    let who = local_who();
    let env = format!(
        "{} SSH_CONNECTION= SSH_CLIENT= SSH_TTY= P11K_CTX_PROBE=start",
        who.path_env
    );
    let session = Session::start_with_config_env_and_size("zsh", &config, &env, 240, 12);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        normalized_header_line(screen).is_some_and(|line| line == "CTX: PROBE:start")
    });
    assert_eq!(
        normalized_header_line(&screen),
        Some("CTX: PROBE:start".to_owned()),
        "an empty DEFAULT content must hide the matching local context; screen: {screen:?}"
    );

    session.send("export SUDO_COMMAND='/bin/true' P11K_CTX_PROBE=sudo");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        normalized_header_line(screen).is_some_and(|line| line == "CTX: PROBE:sudo")
    });
    assert_eq!(
        normalized_header_line(&screen),
        Some("CTX: PROBE:sudo".to_owned()),
        "an empty SUDO content must hide the context even with default-user; screen: {screen:?}"
    );
}

#[test]
fn content_template_receives_user_and_both_host_forms() {
    assert_on_path("id");
    let who = local_who();
    let session =
        Session::start_with_config_env_and_size("zsh", VARIABLE_CONFIG, &who.path_env, 240, 12);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen).is_some_and(|line| line.matches('|').count() == 2)
    });
    let line = header_line(&screen).expect("context header");
    let body = line
        .trim()
        .strip_prefix("CTX:")
        .expect("header marker")
        .trim();
    let parts: Vec<&str> = body.split('|').collect();
    assert_eq!(parts.len(), 3, "context header: {screen:?}");
    assert!(
        parts[0]
            .chars()
            .any(|character| character.is_alphanumeric()),
        "user is empty: {screen:?}"
    );
    let expected_user = std::process::Command::new("id")
        .arg("-un")
        .output()
        .expect("id -un");
    assert!(
        expected_user.status.success(),
        "id -un failed: {expected_user:?}"
    );
    assert_eq!(
        parts[0],
        String::from_utf8_lossy(&expected_user.stdout).trim(),
        "user must be the effective user name: {screen:?}"
    );
    assert!(!parts[1].is_empty(), "host is empty: {screen:?}");
    assert_eq!(
        parts[2],
        parts[1].split('.').next().unwrap_or(parts[1]),
        "host_short must be the first host label: {screen:?}"
    );
}

#[test]
fn default_content_is_user_at_short_host() {
    let who = local_who();
    let session = Session::start_with_config_env_and_size(
        "zsh",
        r#"
version = 1

[layout]
left = [[{ text = "CTX:" }, { segment = "context" }]]
right = []
prompt-add-newline = 0
show-ruler = false
"#,
        &who.path_env,
        240,
        12,
    );
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen).is_some_and(|line| line.contains('@') && !line.contains('|'))
    });
    let line = header_line(&screen).expect("default context header");
    let body = line
        .trim()
        .strip_prefix("CTX:")
        .expect("header marker")
        .trim();
    let (user, host) = body.split_once('@').expect("user@host");
    assert!(!user.is_empty(), "user is empty: {screen:?}");
    assert!(!host.is_empty(), "short host is empty: {screen:?}");
    assert!(
        !host.contains('.'),
        "default content must use host_short: {screen:?}"
    );
}

#[test]
fn context_and_time_render_in_the_input_row() {
    let who = local_who();
    let env = format!("{} TZ=UTC", who.path_env);
    let session = Session::start_with_config_env_and_size("zsh", INPUT_CONFIG, &env, 240, 12);
    let expected_state = "DEFAULT";
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("I:") && line.contains(expected_state) && line.contains("UTC")
        })
    });
    assert!(
        screen.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("I:") && line.contains(expected_state) && line.contains("UTC")
        }),
        "the input row did not render context and time; screen: {screen:?}"
    );
}
