mod common;

use std::time::Duration;

use common::*;

#[test]
fn the_engine_exports_its_log_path() {
    let session = Session::start(Some("zsh"));
    session.screen_until("❯", 1, Duration::from_secs(10));

    session.send("printf 'PATHMARK:%s\\n' \"$P11K_LOG_FILE\"");
    let seen = session.screen_until("PATHMARK:/", 1, Duration::from_secs(5));
    let flat = seen.replace('\n', "");
    assert!(
        flat.contains("PATHMARK:/") && flat.contains("p11k/logs/p11k-engine-"),
        "P11K_LOG_FILE did not point at the session log; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
    let log = engine_log(&session.state_home);
    assert!(log.contains("engine start"), "log: {log:?}");
}

#[test]
fn the_header_shows_the_cwd_above_the_prompt() {
    const CONFIG: &str = r#"
version = 1

[layout]
left = [["dir"]]
right = []
"#;

    let name = std::env::current_dir()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();

    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let session = Session::start_with_config(shell, CONFIG);

        let seen = session.screen_until(&name, 1, Duration::from_secs(10));
        assert!(
            seen.contains(&name),
            "{shell}: the header did not show cwd; screen: {seen:?}"
        );
        let seen = session.screen_until("❯", 1, Duration::from_secs(5));
        let header_line = seen
            .lines()
            .position(|line| line.contains(&name))
            .expect("header line");
        let prompt_line = seen
            .lines()
            .position(|line| line.contains('❯'))
            .expect("prompt line");
        assert!(
            header_line < prompt_line,
            "{shell}: the header is not above the prompt; screen: {seen:?}"
        );

        session.send("cd /tmp");
        session.send("echo HEADER-CWD");
        let seen = session.screen_until("HEADER-CWD", 2, Duration::from_secs(5));
        assert!(
            seen.lines().any(|line| line.trim() == "/tmp"),
            "{shell}: the header did not follow cd; screen: {seen:?}"
        );

        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: the engine did not exit; screen: {:?}",
            session.screen()
        );
    }
}

#[test]
fn the_header_renders_text_items() {
    const CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "TEXTMARK:" }, "dir"]]
right = []
"#;

    let session = Session::start_with_config("zsh", CONFIG);
    let seen = session.screen_until("TEXTMARK:", 1, Duration::from_secs(10));
    assert!(
        seen.contains("TEXTMARK:"),
        "the header did not render the text item; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
}

#[test]
fn no_config_means_no_header() {
    let name = std::env::current_dir()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();

    let session = Session::start(Some("zsh"));
    let seen = session.screen_until("❯", 1, Duration::from_secs(10));
    assert!(
        !seen.contains(&name),
        "a header was drawn without a config; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
}
