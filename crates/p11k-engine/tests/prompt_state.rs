//! Prompt-time shell state snapshots for every supported shell.

#![cfg(feature = "test-segments")]

mod common;

use std::time::Duration;

use common::*;

const CONFIG: &str = r#"
version = 1

[layout]
left = [[{ segment = "__test_prompt_state" }, { text = " ENV[{env:P11K_TEST_ENV}]" }]]
right = []
prompt-add-newline = 0
show-ruler = false
"#;

fn start(shell: &str) -> Session {
    start_with_env(shell, "")
}

fn start_with_env(shell: &str, env: &str) -> Session {
    Session::start_with_config_env_and_size(shell, CONFIG, env, columns(), 8)
}

fn columns() -> u16 {
    let cwd = std::env::current_dir().expect("cwd");
    u16::try_from(cwd.to_string_lossy().chars().count() + 260)
        .unwrap_or(400)
        .max(240)
}

fn state_line(screen: &str) -> Option<&str> {
    screen
        .lines()
        .rev()
        .find(|line| line.contains("S[generation="))
}

fn state_field(screen: &str, field: &str) -> Option<String> {
    let line = state_line(screen)?;
    let start = line.find("S[")?;
    let body = &line[start + 2..];
    let end = body.find(']')?;
    for part in body[..end].split('|') {
        if let Some((name, value)) = part.split_once('=')
            && name == field
        {
            return Some(value.to_owned());
        }
    }
    None
}

fn generation(screen: &str) -> Option<u64> {
    state_field(screen, "generation")?.parse().ok()
}

fn prompt_after_state(screen: &str) -> bool {
    let lines: Vec<&str> = screen.lines().collect();
    let Some(state) = lines
        .iter()
        .rposition(|line| line.contains("S[generation="))
    else {
        return false;
    };
    lines[state + 1..]
        .iter()
        .take(4)
        .any(|line| line.trim_start().starts_with('❯'))
}

/// Wait for a state snapshot with a generation newer than `previous` and for the editable prompt
/// below it. The first prompt has generation 1 and uses `previous = None`.
fn wait_for_state(session: &Session, previous: Option<u64>) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        generation(screen).is_some_and(|current| previous.is_none_or(|old| current > old))
            && prompt_after_state(screen)
    });
    assert!(
        generation(&screen).is_some_and(|current| previous.is_none_or(|old| current > old))
            && prompt_after_state(&screen),
        "no new prompt state after {previous:?}; screen: {screen:?}"
    );
    screen
}

fn wait_for_edit(session: &Session, field: &str, expected: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        state_field(screen, field).as_deref() == Some(expected) && prompt_after_state(screen)
    });
    assert!(
        state_field(&screen, field).as_deref() == Some(expected),
        "the header did not report {field}={expected:?}; screen: {screen:?}"
    );
    screen
}

fn count_char(screen: &str, ch: char) -> usize {
    screen.chars().filter(|candidate| *candidate == ch).count()
}

fn utf8_locale_env() -> &'static str {
    if cfg!(target_os = "macos") {
        "LANG='en_US.UTF-8' LC_ALL='en_US.UTF-8'"
    } else {
        "LANG='C.UTF-8' LC_ALL='C.UTF-8'"
    }
}

fn state_count(screen: &str) -> usize {
    screen.matches("S[generation=").count()
}

fn field(screen: &str, name: &str) -> String {
    state_field(screen, name).unwrap_or_else(|| panic!("missing field {name}; screen: {screen:?}"))
}

fn exit(session: &Session, shell: &str) {
    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "{shell}: the engine did not exit; screen: {:?}",
        session.screen()
    );
}

#[test]
fn prompt_state_reports_initial_fields_in_every_shell() {
    let cwd = std::env::current_dir().expect("cwd");
    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let session = start(shell);
        let screen = wait_for_state(&session, None);
        assert_eq!(field(&screen, "generation"), "1");
        assert_eq!(field(&screen, "first-prompt"), "1");
        assert_eq!(field(&screen, "cwd"), cwd.display().to_string());
        assert_eq!(field(&screen, "exit-status"), "0");
        assert_eq!(field(&screen, "keymap"), "main");
        assert_eq!(field(&screen, "overwrite"), "0");
        assert_eq!(field(&screen, "region"), "0");
        assert_eq!(field(&screen, "background-jobs"), "0");
        assert_eq!(field(&screen, "history-number"), "0");
        exit(&session, shell);
    }
}

#[test]
fn prompt_state_tracks_exit_status_and_pipeline_in_every_shell() {
    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let session = start(shell);
        let screen = wait_for_state(&session, None);
        let mut current = generation(&screen).expect("generation");

        let fail = if shell == "pwsh" {
            "Get-Item -LiteralPath '/p11k-no-such-path' -ErrorAction SilentlyContinue"
        } else {
            "false"
        };
        session.send(fail);
        let screen = wait_for_state(&session, Some(current));
        current = generation(&screen).expect("generation");
        assert_eq!(field(&screen, "exit-status"), "1");
        assert_eq!(field(&screen, "first-prompt"), "0");

        if shell != "pwsh" {
            session.send("false | true");
            let screen = wait_for_state(&session, Some(current));
            assert_eq!(field(&screen, "pipestatus"), "1 0");
            assert_eq!(field(&screen, "exit-status"), "0");
        }
        exit(&session, shell);
    }
}

#[test]
fn prompt_state_tracks_duration_jobs_and_history() {
    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let session = start(shell);
        let screen = wait_for_state(&session, None);
        let mut current = generation(&screen).expect("generation");

        match shell {
            "pwsh" => {
                session.send("Start-Sleep -Milliseconds 150");
                let screen = wait_for_state(&session, Some(current));
                current = generation(&screen).expect("generation");
                assert!(
                    field(&screen, "duration-ms")
                        .parse::<u64>()
                        .is_ok_and(|ms| ms > 0)
                );
                assert!(
                    field(&screen, "history-number")
                        .parse::<u64>()
                        .is_ok_and(|n| n > 0)
                );

                session.send("Start-Job { Start-Sleep -Seconds 10 } | Out-Null");
                let screen = wait_for_state(&session, Some(current));
                current = generation(&screen).expect("generation");
                assert_eq!(field(&screen, "background-jobs"), "1");
                session.send("Get-Job | Remove-Job -Force");
                let screen = wait_for_state(&session, Some(current));
                assert_eq!(field(&screen, "background-jobs"), "0");
            }
            "fish" => {
                session.send("sleep 0.15");
                let screen = wait_for_state(&session, Some(current));
                current = generation(&screen).expect("generation");
                assert!(
                    field(&screen, "duration-ms")
                        .parse::<u64>()
                        .is_ok_and(|ms| ms > 0)
                );
                assert!(
                    field(&screen, "history-number")
                        .parse::<u64>()
                        .is_ok_and(|n| n > 0)
                );

                session.send("sleep 10 | cat &");
                let screen = wait_for_state(&session, Some(current));
                current = generation(&screen).expect("generation");
                assert_eq!(field(&screen, "background-jobs"), "1");
                session.send("for p in (jobs -p); kill $p; end");
                let screen = wait_for_state(&session, Some(current));
                assert_eq!(field(&screen, "background-jobs"), "0");
            }
            _ => {
                session.send("sleep 0.15");
                let screen = wait_for_state(&session, Some(current));
                current = generation(&screen).expect("generation");
                assert!(
                    field(&screen, "duration-ms")
                        .parse::<u64>()
                        .is_ok_and(|ms| ms > 0)
                );
                assert!(
                    field(&screen, "history-number")
                        .parse::<u64>()
                        .is_ok_and(|n| n > 0)
                );

                session.send("sleep 10 &");
                let screen = wait_for_state(&session, Some(current));
                current = generation(&screen).expect("generation");
                assert_eq!(field(&screen, "background-jobs"), "1");
                session.send("kill %1; wait");
                let screen = wait_for_state(&session, Some(current));
                assert_eq!(field(&screen, "background-jobs"), "0");
            }
        }
        exit(&session, shell);
    }
}

#[test]
fn zsh_reports_per_directory_history_string_value() {
    let session = start_with_env("zsh", "_per_directory_history_is_global=true");
    let screen = wait_for_state(&session, None);
    let current = generation(&screen).expect("generation");
    assert_eq!(field(&screen, "per-directory-history"), "global");

    session.send("_per_directory_history_is_global=false");
    let screen = wait_for_state(&session, Some(current));
    assert_eq!(field(&screen, "per-directory-history"), "local");
    exit(&session, "zsh");
}

#[test]
fn pwsh_redraw_keeps_the_last_command_state() {
    let session = start("pwsh");
    let screen = wait_for_state(&session, None);
    let current = generation(&screen).expect("generation");

    session.send(
        "Start-Sleep -Milliseconds 150; Get-Item -LiteralPath '/p11k-no-such-path' -ErrorAction SilentlyContinue",
    );
    let screen = wait_for_state(&session, Some(current));
    let current = generation(&screen).expect("generation");
    let duration = field(&screen, "duration-ms");
    assert_eq!(field(&screen, "exit-status"), "1");
    assert!(duration.parse::<u64>().is_ok_and(|ms| ms > 0));

    session.send_key("F12");
    let screen = wait_for_state(&session, Some(current));
    assert_eq!(field(&screen, "exit-status"), "1");
    assert_eq!(field(&screen, "duration-ms"), duration);
    exit(&session, "pwsh");
}

#[test]
fn prompt_state_duration_excludes_user_prompt_hooks() {
    for shell in ["zsh", "bash"] {
        let rc = if shell == "zsh" {
            "_p11k_user_precmd() { sleep 0.5; }\nautoload -Uz add-zsh-hook\nadd-zsh-hook precmd _p11k_user_precmd"
        } else {
            "PROMPT_COMMAND=\"sleep 0.5${PROMPT_COMMAND:+; $PROMPT_COMMAND}\""
        };
        let session =
            Session::start_with_config_env_rc_and_size(shell, CONFIG, "", rc, columns(), 8);
        let screen = wait_for_state(&session, None);
        let current = generation(&screen).expect("generation");
        session.send("true");
        let screen = wait_for_state(&session, Some(current));
        let duration = field(&screen, "duration-ms");
        assert!(
            duration.parse::<u64>().is_ok_and(|ms| ms < 300),
            "{shell}: duration {duration}ms included the user prompt hook"
        );
        exit(&session, shell);
    }
}

#[test]
fn prompt_state_writes_under_noclobber_in_zsh_and_bash() {
    let cwd = std::env::current_dir().expect("cwd");
    for (shell, rc, export) in [
        ("zsh", "setopt noclobber", "export P11K_TEST_ENV=two"),
        ("bash", "set -C", "export P11K_TEST_ENV=two"),
    ] {
        let session = Session::start_with_config_env_rc_and_size(
            shell,
            CONFIG,
            "P11K_TEST_ENV=one",
            rc,
            columns(),
            8,
        );
        let screen = wait_for_state(&session, None);
        assert_eq!(field(&screen, "cwd"), cwd.display().to_string());
        assert!(
            screen.contains("ENV[one]"),
            "{shell}: initial environment snapshot missing; screen: {screen:?}"
        );
        let current = generation(&screen).expect("generation");
        session.send(export);
        let screen = wait_for_state(&session, Some(current));
        assert!(
            screen.contains("ENV[two]"),
            "{shell}: environment snapshot did not update under noclobber; screen: {screen:?}"
        );
        exit(&session, shell);
    }
}

#[test]
fn zsh_reports_live_editing_state_without_a_new_prompt() {
    let rc = "setopt vi\nbindkey '^O' overwrite-mode";
    let session = Session::start_with_config_env_rc_and_size("zsh", CONFIG, "", rc, columns(), 8);
    let screen = wait_for_state(&session, None);
    let generation = field(&screen, "generation");
    assert_zsh_live_editing(&session, &generation);
    exit(&session, "zsh");
}

fn assert_zsh_live_editing(session: &Session, generation: &str) {
    wait_for_edit(session, "keymap", "viins");

    session.send_key("Escape");
    wait_for_edit(session, "keymap", "vicmd");

    session.send_text("v");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        state_field(screen, "region").as_deref() == Some("1") && prompt_after_state(screen)
    });
    assert_eq!(
        state_field(&screen, "region").as_deref(),
        Some("1"),
        "entering visual mode did not report the region; screen: {screen:?}"
    );

    session.send_key("Escape");
    session.send_text("i");
    wait_for_edit(session, "keymap", "viins");
    wait_for_edit(session, "region", "0");
    session.send_key("C-o");
    wait_for_edit(session, "overwrite", "1");
    session.send_key("C-o");
    wait_for_edit(session, "overwrite", "0");

    assert_eq!(field(&session.screen(), "generation"), generation);
}

#[test]
fn zsh_falls_back_to_widget_aliases_without_add_zle_hook_widget() {
    // Emptying fpath after the template loads add-zsh-hook makes its later
    // `autoload -Uz add-zle-hook-widget` fail, selecting the same direct-widget fallback
    // that zsh before 5.3 needs. `add-zsh-hook` is already loaded at that point.
    let rc = "fpath=()\nsetopt vi\nbindkey '^O' overwrite-mode";
    let session = Session::start_with_config_env_rc_and_size("zsh", CONFIG, "", rc, columns(), 8);
    let screen = wait_for_state(&session, None);
    let generation = field(&screen, "generation");
    assert_zsh_live_editing(&session, &generation);
    exit(&session, "zsh");
}

#[test]
fn zsh_wrapped_edit_state_does_not_repaint_the_header() {
    let rc = "setopt vi";
    let session =
        Session::start_with_config_env_rc_and_size("zsh", CONFIG, utf8_locale_env(), rc, 300, 15);
    let screen = wait_for_state(&session, None);
    assert_eq!(field(&screen, "keymap"), "viins");

    session.send_text(&"Z".repeat(400));
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        count_char(screen, 'Z') == 400
    });
    assert_eq!(
        count_char(&screen, 'Z'),
        400,
        "the wrapped input did not render completely; screen: {screen:?}"
    );

    session.send_key("Escape");
    // The wrapped edit event must leave the header and typed buffer alone. A repaint from
    // the last wrapped input row moves up into the first input row.
    let screen = session.wait_until(Duration::from_secs(2), |screen| {
        state_count(screen) != 1 || count_char(screen, 'Z') != 400
    });
    assert_eq!(
        state_count(&screen),
        1,
        "a wrapped edit event repainted and duplicated the header; screen: {screen:?}"
    );
    assert_eq!(
        count_char(&screen, 'Z'),
        400,
        "a wrapped edit event overwrote the typed buffer; screen: {screen:?}"
    );
    assert_eq!(
        field(&screen, "keymap"),
        "viins",
        "the header was repainted from wrapped input; screen: {screen:?}"
    );

    // Clearing the line makes the input row safe to repaint; the pending keymap update
    // must now reach the header without a new prompt. zsh's BUFFERLINES describes the last
    // redisplay, so one more key lets the pre-redraw hook observe the cleared row.
    session.send_text("0D");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        count_char(screen, 'Z') == 0
    });
    assert_eq!(count_char(&screen, 'Z'), 0);
    session.send_text("0");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        count_char(screen, 'Z') == 0
            && state_count(screen) == 1
            && state_field(screen, "keymap").as_deref() == Some("vicmd")
            && prompt_after_state(screen)
    });
    assert_eq!(
        state_count(&screen),
        1,
        "clearing the wrapped line left a corrupted header; screen: {screen:?}"
    );
    assert_eq!(
        field(&screen, "keymap"),
        "vicmd",
        "the header did not update after the input row became safe again; screen: {screen:?}"
    );
    assert_eq!(count_char(&screen, 'Z'), 0);
    session.send_text("i");
    wait_for_edit(&session, "keymap", "viins");
    exit(&session, "zsh");
}

#[test]
fn pwsh_wrapped_edit_state_does_not_repaint_the_header() {
    let rc = "Set-PSReadLineOption -EditMode Vi";
    let session =
        Session::start_with_config_env_rc_and_size("pwsh", CONFIG, utf8_locale_env(), rc, 300, 15);
    let screen = wait_for_state(&session, None);
    assert_eq!(field(&screen, "keymap"), "viins");

    session.send_text(&"Z".repeat(400));
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        count_char(screen, 'Z') == 400
    });
    assert_eq!(
        count_char(&screen, 'Z'),
        400,
        "the wrapped input did not render completely; screen: {screen:?}"
    );

    session.send_key("Escape");
    let screen = session.wait_until(Duration::from_secs(2), |screen| {
        state_count(screen) != 1 || count_char(screen, 'Z') != 400
    });
    assert_eq!(
        state_count(&screen),
        1,
        "a wrapped edit event repainted and duplicated the header; screen: {screen:?}"
    );
    assert_eq!(
        count_char(&screen, 'Z'),
        400,
        "a wrapped edit event overwrote the typed buffer; screen: {screen:?}"
    );
    assert_eq!(
        field(&screen, "keymap"),
        "viins",
        "the header was repainted from wrapped input; screen: {screen:?}"
    );

    // PSReadLine reports edits on mode changes. Clear the line, then toggle modes so the
    // handler sees an empty input line and the pending keymap reaches the header.
    session.send_text("0D");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        count_char(screen, 'Z') == 0
    });
    assert_eq!(count_char(&screen, 'Z'), 0);
    session.send_text("i");
    wait_for_edit(&session, "keymap", "viins");
    session.send_key("Escape");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        state_count(screen) == 1
            && state_field(screen, "keymap").as_deref() == Some("vicmd")
            && prompt_after_state(screen)
    });
    assert_eq!(
        state_count(&screen),
        1,
        "clearing the wrapped line left a corrupted header; screen: {screen:?}"
    );
    assert_eq!(
        field(&screen, "keymap"),
        "vicmd",
        "the header did not update after the input row became safe again; screen: {screen:?}"
    );
    session.send_text("i");
    wait_for_edit(&session, "keymap", "viins");
    exit(&session, "pwsh");
}

#[test]
fn bash_preexec_hook_reports_duration_and_status_without_history_entry() {
    let preexec = std::env::var("P11K_TEST_BASH_PREEXEC").expect(
        "P11K_TEST_BASH_PREEXEC must point at bash-preexec.sh (set by the devShell and nix check)",
    );
    let rc = format!("source '{}'\n", preexec.replace('\'', "'\\''"));
    let session = Session::start_with_config_env_rc_and_size("bash", CONFIG, "", &rc, columns(), 8);
    let screen = wait_for_state(&session, None);
    let mut current = generation(&screen).expect("generation");

    session.send("true");
    let screen = wait_for_state(&session, Some(current));
    current = generation(&screen).expect("generation");

    session.send("HISTIGNORE='sleep*:bash*'");
    let screen = wait_for_state(&session, Some(current));
    current = generation(&screen).expect("generation");

    session.send("sleep 0.15");
    let screen = wait_for_state(&session, Some(current));
    current = generation(&screen).expect("generation");
    assert_eq!(field(&screen, "exit-status"), "0");
    let duration: u64 = field(&screen, "duration-ms")
        .parse()
        .expect("preexec duration must be reported");
    assert!(
        duration > 0,
        "bash-preexec start time did not reach the prompt; screen: {screen:?}"
    );

    session.send("bash -c 'exit 9'");
    let screen = wait_for_state(&session, Some(current));
    assert_eq!(
        field(&screen, "exit-status"),
        "9",
        "a command hidden from history by HISTIGNORE must still report its status through the preexec hook; screen: {screen:?}"
    );
    exit(&session, "bash");
}

#[test]
fn pwsh_status_keeps_native_exit_codes_and_restores_last_exit_code() {
    let session = start("pwsh");
    let screen = wait_for_state(&session, None);
    let current = generation(&screen).expect("generation");

    session.send("bash -c 'exit 7'");
    let screen = wait_for_state(&session, Some(current));
    assert_eq!(field(&screen, "exit-status"), "7");

    session.send("Write-Output \"RESTORED=$LASTEXITCODE\"");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen.contains("RESTORED=7")
    });
    assert!(
        screen.contains("RESTORED=7"),
        "pwsh did not restore LASTEXITCODE after the prompt; screen: {screen:?}"
    );
    exit(&session, "pwsh");
}

#[test]
fn pwsh_reports_live_vi_mode_updates() {
    let rc = "Set-PSReadLineOption -EditMode Vi";
    let session = Session::start_with_config_env_rc_and_size("pwsh", CONFIG, "", rc, columns(), 8);
    let screen = wait_for_state(&session, None);
    let generation = field(&screen, "generation");
    wait_for_edit(&session, "keymap", "viins");
    session.send_key("Escape");
    wait_for_edit(&session, "keymap", "vicmd");
    session.send_text("i");
    wait_for_edit(&session, "keymap", "viins");
    assert_eq!(field(&session.screen(), "generation"), generation);
    exit(&session, "pwsh");
}

#[test]
fn pwsh_prompt_adds_no_error_records_and_classifies_cmdlet_failure_after_native_failure() {
    let session = start("pwsh");
    let screen = wait_for_state(&session, None);
    let mut current = generation(&screen).expect("generation");

    session.send("Write-Output \"ERRORS=$($Error.Count)\"");
    let screen = wait_for_state(&session, Some(current));
    current = generation(&screen).expect("generation");
    assert!(
        screen.contains("ERRORS=0"),
        "the prompt added error records; screen: {screen:?}"
    );

    session.send("bash -c 'exit 7'");
    let screen = wait_for_state(&session, Some(current));
    current = generation(&screen).expect("generation");
    assert_eq!(field(&screen, "exit-status"), "7");

    session.send("Get-Item -LiteralPath '/p11k-no-such-path' -ErrorAction SilentlyContinue");
    let screen = wait_for_state(&session, Some(current));
    assert_eq!(
        field(&screen, "exit-status"),
        "1",
        "a cmdlet failure after a failed native command must report 1; screen: {screen:?}"
    );
    exit(&session, "pwsh");
}
