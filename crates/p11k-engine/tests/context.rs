//! End-to-end context segment tests. The state comes from the engine identity and the prompt
//! environment snapshot, so one shell is enough to cover the segment contract.

mod common;

use std::time::Duration;

use common::*;

const STATE_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ segment = "context" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.context.states.ROOT]
content = "STATE-ROOT"

[segments.context.states.REMOTE_SUDO]
content = "STATE-REMOTE-SUDO"

[segments.context.states.REMOTE]
content = "STATE-REMOTE"

[segments.context.states.SUDO]
content = "STATE-SUDO"

[segments.context.states.DEFAULT]
content = "STATE-DEFAULT"
"#;

const VARIABLE_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ segment = "context" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.context]
content = "{user}|{host}|{host_short}"
"#;

fn is_root() -> bool {
    rustix::process::geteuid().as_raw() == 0
}

fn expected(state: &str) -> &str {
    if is_root() { "STATE-ROOT" } else { state }
}

fn wait_for_header(session: &Session, needle: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen.lines().any(|line| line.contains(needle))
    });
    assert!(
        screen.lines().any(|line| line.contains(needle)),
        "the header did not contain {needle:?}; screen: {screen:?}"
    );
    screen
}

fn start(env: &str) -> Session {
    Session::start_with_config_and_env("zsh", STATE_CONFIG, env)
}

#[test]
fn states_follow_ssh_and_sudo_in_the_prompt_environment() {
    let session = start("");
    wait_for_header(&session, expected("STATE-DEFAULT"));

    let session = start("SSH_CONNECTION='198.51.100.1 1234 198.51.100.2 22'");
    wait_for_header(&session, expected("STATE-REMOTE"));

    let session = start("SSH_TTY='/dev/pts/9'");
    wait_for_header(&session, expected("STATE-REMOTE"));

    let session = start("SUDO_COMMAND='/bin/true'");
    wait_for_header(&session, expected("STATE-SUDO"));

    let session = start("SSH_CLIENT='198.51.100.1 1234 22' SUDO_COMMAND='/bin/true'");
    wait_for_header(&session, expected("STATE-REMOTE-SUDO"));
}

#[test]
fn content_template_receives_user_and_both_host_forms() {
    let session = Session::start_with_config_and_env("zsh", VARIABLE_CONFIG, "");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen
            .lines()
            .any(|line| line.contains('|') && line.matches('|').count() == 2)
    });
    let line = screen
        .lines()
        .find(|line| line.contains('|') && line.matches('|').count() == 2)
        .expect("context header");
    let parts: Vec<&str> = line.trim().split('|').collect();
    assert_eq!(parts.len(), 3, "context header: {screen:?}");
    assert!(
        parts[0]
            .chars()
            .any(|character| character.is_alphanumeric()),
        "user is empty: {screen:?}"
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
    let session = Session::start_with_config_and_env(
        "zsh",
        r#"
version = 1

[layout]
left = [[{ segment = "context" }]]
right = []
prompt-add-newline = 0
show-ruler = false
"#,
        "",
    );
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen
            .lines()
            .any(|line| line.contains('@') && !line.contains('|'))
    });
    let line = screen
        .lines()
        .find(|line| line.contains('@') && !line.contains('|'))
        .expect("default context header");
    let (user, host) = line.trim().split_once('@').expect("user@host");
    assert!(!user.is_empty(), "user is empty: {screen:?}");
    assert!(!host.is_empty(), "short host is empty: {screen:?}");
    assert!(
        !host.contains('.'),
        "default content must use host_short: {screen:?}"
    );
}
