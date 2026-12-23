mod common;

use std::time::Duration;

use common::*;

#[test]
fn the_engine_exports_its_log_path() {
    let session = Session::start(Some("zsh"));
    session.screen_until("❯", 1, Duration::from_secs(10));

    session.send("printf 'PATHMARK:%s\\n' \"$P11K_LOG_FILE\"");
    let seen =
        session.wait_for_prompt_after(Duration::from_secs(10), |line| line.contains("PATHMARK:/"));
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
        let seen = session.wait_for_prompt_after(Duration::from_secs(10), |line| {
            !line.contains('❯') && line.trim().ends_with("/tmp")
        });
        let header = seen.lines().find(|line| {
            !line.contains("cd /tmp") && !line.contains('❯') && line.trim().ends_with("/tmp")
        });
        assert!(
            header.is_some(),
            "{shell}: the header did not follow cd; screen: {seen:?}"
        );

        session.send("echo HEADER-CWD");
        let seen = session
            .wait_for_prompt_after(Duration::from_secs(10), |line| line.trim() == "HEADER-CWD");
        assert!(
            seen.lines().any(|line| line.trim() == "HEADER-CWD"),
            "{shell}: the command output did not appear; screen: {seen:?}"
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
    let seen =
        session.wait_for_prompt_after(Duration::from_secs(10), |line| line.contains("TEXTMARK:"));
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

#[test]
fn the_header_draws_multiple_rows_and_the_input_row() {
    const CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "HEAD-TOP" }], [{ text = "HEAD-BOTTOM" }]]
right = [[{ text = "HEAD-RIGHT" }]]

[layout.input]
left = [[{ text = "INPUT>" }]]
right = [[{ text = "RPROMPT" }]]
"#;

    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let session = Session::start_with_config(shell, CONFIG);
        let seen = session.wait_until(Duration::from_secs(10), |seen| {
            seen.contains("INPUT>")
                && seen.contains("HEAD-TOP")
                && seen.contains("HEAD-BOTTOM")
                && seen.contains("HEAD-RIGHT")
                && (if matches!(shell, "zsh" | "fish") {
                    seen.contains("RPROMPT")
                } else {
                    !seen.contains("RPROMPT")
                })
        });
        assert!(
            !seen.contains("\\n"),
            "{shell}: reserved rows were printed as a literal backslash-n; screen: {seen:?}"
        );
        assert!(
            seen.contains("HEAD-TOP"),
            "{shell}: missing top row; screen: {seen:?}"
        );
        assert!(
            seen.contains("HEAD-BOTTOM"),
            "{shell}: missing second row; screen: {seen:?}"
        );
        assert!(
            seen.contains("HEAD-RIGHT"),
            "{shell}: missing right column; screen: {seen:?}"
        );
        assert!(
            seen.contains("INPUT>"),
            "{shell}: missing input row; screen: {seen:?}"
        );
        if matches!(shell, "zsh" | "fish") {
            assert!(
                seen.contains("RPROMPT"),
                "{shell}: missing right prompt; screen: {seen:?}"
            );
        } else {
            assert!(
                !seen.contains("RPROMPT"),
                "{shell}: right prompt should be ignored; screen: {seen:?}"
            );
        }
        let top = seen
            .lines()
            .position(|line| line.contains("HEAD-TOP"))
            .unwrap();
        let bottom = seen
            .lines()
            .position(|line| line.contains("HEAD-BOTTOM"))
            .unwrap();
        let input = seen
            .lines()
            .position(|line| line.contains("INPUT>"))
            .unwrap();
        assert!(
            top < bottom && bottom < input,
            "{shell}: rows out of order; screen: {seen:?}"
        );

        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: engine did not exit; screen: {:?}",
            session.screen()
        );
    }
}

#[test]
fn frame_last_suffix_is_only_a_right_prompt() {
    const CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "HEAD" }]]
right = []

[layout.input]
left = [[{ text = "IN>" }]]
right = []

[frame.last]
prefix = "["
suffix = "]"
"#;

    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let session = Session::start_with_config(shell, CONFIG);
        let seen = session.wait_until(Duration::from_secs(10), |seen| {
            seen.contains("[ IN>")
                && (if matches!(shell, "zsh" | "fish") {
                    seen.contains(']')
                } else {
                    !seen.contains(']')
                })
        });
        assert!(
            seen.contains("[ IN>"),
            "{shell}: missing input prefix; screen: {seen:?}"
        );
        if matches!(shell, "zsh" | "fish") {
            assert!(
                seen.contains(']'),
                "{shell}: missing right-edge frame suffix; screen: {seen:?}"
            );
        } else {
            assert!(
                !seen.contains(']'),
                "{shell}: frame.last.suffix must be omitted; screen: {seen:?}"
            );
        }

        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: engine did not exit; screen: {:?}",
            session.screen()
        );
    }
}

#[test]
fn a_short_terminal_keeps_the_input_row_visible() {
    const CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "ROW-A" }], [{ text = "ROW-B" }], [{ text = "ROW-C" }]]
right = []
prompt-add-newline = 2
show-ruler = true
"#;

    let session = Session::start_with_config_and_size("zsh", CONFIG, 100, 4);
    let seen = session.wait_until(Duration::from_secs(10), |seen| {
        seen.contains("ROW-C") && seen.lines().any(|line| line.contains('❯'))
    });
    let history = session.screen_with_history();
    assert!(
        !history.contains('─'),
        "a clipped ruler should never be printed or painted; history: {history:?}"
    );
    assert!(
        seen.contains("ROW-A"),
        "missing first visible row; screen: {seen:?}"
    );
    assert!(
        seen.contains("ROW-B"),
        "missing second visible row; screen: {seen:?}"
    );
    assert!(
        seen.contains("ROW-C"),
        "missing third visible row; screen: {seen:?}"
    );
    let input_line = seen
        .lines()
        .position(|line| line.contains('❯'))
        .expect("input row on screen");
    let last_header = seen
        .lines()
        .position(|line| line.contains("ROW-C"))
        .expect("last header row");
    assert!(
        last_header < input_line,
        "the input row was overwritten or scrolled away; screen: {seen:?}"
    );
    assert!(
        !seen.contains('─'),
        "the ruler should be clipped before the input row; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "engine did not exit; screen: {:?}",
        session.screen()
    );
}

#[test]
fn clear_screen_repaints_the_header() {
    const CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "HEADERMARK" }]]
right = []
"#;

    for shell in ["zsh", "bash"] {
        let session = Session::start_with_config(shell, CONFIG);
        session.wait_for_prompt_after(Duration::from_secs(10), |line| line.contains("HEADERMARK"));
        session.send("echo BEFORE-CLEAR");
        session.wait_for_prompt_after(Duration::from_secs(10), |line| {
            line.trim() == "BEFORE-CLEAR"
        });
        session.clear_screen();
        let seen = session.wait_until(Duration::from_secs(2), |seen| {
            seen.contains("HEADERMARK") && seen.contains('❯') && !seen.contains("BEFORE-CLEAR")
        });
        assert!(
            !seen.contains("BEFORE-CLEAR"),
            "{shell}: Ctrl-L did not clear the old screen; screen: {seen:?}"
        );
        assert!(
            seen.contains("HEADERMARK"),
            "{shell}: the header was not repainted after Ctrl-L; screen: {seen:?}"
        );
        assert!(
            seen.contains('❯'),
            "{shell}: the prompt was not repainted after Ctrl-L; screen: {seen:?}"
        );

        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: engine did not exit; screen: {:?}",
            session.screen()
        );
    }
}

#[test]
fn zsh_prompt_subst_does_not_execute_theme_text() {
    let marker = std::env::temp_dir().join(format!("p11k-prompt-subst-{}", std::process::id()));
    let _ = std::fs::remove_file(&marker);
    let config = format!(
        r#"
version = 1

[layout]
left = [[{{ text = "HEADER" }}]]
right = []

[layout.input]
left = [[{{ text = "$(touch {})" }}]]
"#,
        marker.display()
    );
    let session = Session::spawn(
        Some("zsh"),
        Some("setopt prompt_subst\n"),
        None,
        false,
        &[(CONFIG_REL, &config)],
        None,
    );
    // This config replaces the input row with the literal theme text, so there is no `❯`
    // prompt row to wait for; the literal input row itself is the readiness signal.
    let seen = session.screen_until("$(touch", 1, Duration::from_secs(10));
    assert!(
        seen.contains("$(touch"),
        "the prompt text was not printed literally; screen: {seen:?}"
    );
    assert!(
        !marker.exists(),
        "prompt_subst executed theme text; marker exists"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "engine did not exit; screen: {:?}",
        session.screen()
    );
    let _ = std::fs::remove_file(&marker);
}

/// GitHub's Linux and Intel macOS runners work in a 64-column checkout path. A header row such
/// as `R>  RECOVER#3@<cwd>` must fit, or the terminal wraps it and shifts the input row.
#[test]
fn default_pane_leaves_room_for_a_long_checkout_path() {
    assert_eq!(default_size_for_cwd_width(0), (80, 24));
    assert_eq!(default_size_for_cwd_width(20), (80, 24));
    assert_eq!(default_size_for_cwd_width(64), (94, 24));
    let cols = usize::from(default_size_for_cwd_width(64).0);
    assert!(
        cols > 4 + 10 + 64,
        "a recovered async header would reach the right edge: {cols} columns"
    );
}
