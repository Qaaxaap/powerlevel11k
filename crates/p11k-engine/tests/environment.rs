//! Prompt-time environment snapshots: `{env:VAR}` follows what the shell exports, changes and
//! unsets after the engine has started, for all four shells.

mod common;

use std::time::Duration;

use common::*;

const CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "ENV[{env:P11K_TEST_ENV}]" }]]
right = []
prompt-add-newline = 0
show-ruler = false
"#;

/// The newest ENV[...] header line. The pane keeps older prompts in view; the header directly
/// above the current input row is the last ENV[...] line.
fn last_env_header(screen: &str) -> Option<&str> {
    screen.lines().rev().find(|line| line.contains("ENV["))
}

fn wait_for_env(session: &Session, expected: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        let lines: Vec<&str> = screen.lines().collect();
        let Some(header) = lines
            .iter()
            .rposition(|line| line.contains("ENV[") && line.contains(expected))
        else {
            return false;
        };
        // The new header appears before the editable prompt row; wait for the prompt too so the
        // next command (or exit) cannot land in the redraw.
        lines[header + 1..]
            .iter()
            .any(|line| line.trim_start().starts_with('❯'))
    });
    assert!(
        last_env_header(&screen).is_some_and(|line| line.contains(expected)),
        "the header did not show {expected:?}; screen: {screen:?}"
    );
    screen
}

fn export_command(shell: &str, value: &str) -> String {
    match shell {
        "zsh" | "bash" => format!("export P11K_TEST_ENV='{value}'"),
        "fish" => format!("set -x P11K_TEST_ENV '{value}'"),
        "pwsh" => format!("$env:P11K_TEST_ENV = '{value}'"),
        _ => unreachable!(),
    }
}

fn unset_command(shell: &str) -> &'static str {
    match shell {
        "zsh" | "bash" => "unset P11K_TEST_ENV",
        "fish" => "set -e P11K_TEST_ENV",
        "pwsh" => "Remove-Item Env:P11K_TEST_ENV",
        _ => unreachable!(),
    }
}

#[test]
fn env_template_follows_export_change_and_unset_in_every_shell() {
    for shell in ["zsh", "bash", "fish", "pwsh"] {
        // The engine starts with a non-ASCII UTF-8 value. Passing it in the startup environment
        // avoids tmux's keyboard input encoding, which follows the server locale. The first
        // prompt already sees the shell snapshot; after `unset`, `{env:P11K_TEST_ENV}` must be
        // empty rather than falling back to the engine-start value.
        let session = Session::start_with_config_and_env(shell, CONFIG, "P11K_TEST_ENV='café'");
        wait_for_env(&session, "ENV[café]");

        session.send(&export_command(shell, "first"));
        wait_for_env(&session, "ENV[first]");

        // '=' must survive the shell export and the NUL-separated snapshot.
        session.send(&export_command(shell, "a=b"));
        wait_for_env(&session, "ENV[a=b]");

        session.send(unset_command(shell));
        wait_for_env(&session, "ENV[]");

        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: the engine did not exit; screen: {:?}",
            session.screen()
        );
    }
}
