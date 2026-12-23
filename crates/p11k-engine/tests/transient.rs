//! Transient prompt integration tests: the submitted prompt folds to the single-line
//! placeholder from the ack, without keeping the old header, input row or right prompt.

mod common;

use std::time::Duration;

use common::*;

const CONFIG_ALWAYS: &str = r#"
version = 1

[layout]
left = [[{ text = "TOP-MARK" }], [{ text = "BOTTOM-MARK" }]]
right = [[{ text = "RIGHT-MARK" }]]
prompt-add-newline = 1
show-ruler = true
transient-prompt = "always"

[layout.input]
left = [[{ text = "IN>" }]]
right = [[{ text = "RP" }]]
"#;

const CONFIG_SAME_DIR: &str = r#"
version = 1

[layout]
left = [[{ text = "TOP-MARK" }], [{ text = "BOTTOM-MARK" }]]
right = [[{ text = "RIGHT-MARK" }]]
prompt-add-newline = 1
show-ruler = true
transient-prompt = "same-dir"

[layout.input]
left = [[{ text = "IN>" }]]
right = [[{ text = "RP" }]]
"#;

/// Wait until the first prompt is fully painted: the header alone appears before the input row.
fn wait_for_prompt(session: &Session, timeout: Duration) -> String {
    session.wait_until(timeout, |screen| {
        screen.contains("TOP-MARK") && screen.contains("IN>")
    })
}

/// Wait for a command output marker and a fresh input row below it.
fn wait_for_output_and_input(session: &Session, output: &str, timeout: Duration) -> String {
    session.wait_until(timeout, |screen| {
        let lines: Vec<&str> = screen.lines().collect();
        let Some(out) = lines.iter().position(|line| line.contains(output)) else {
            return false;
        };
        lines
            .iter()
            .enumerate()
            .any(|(index, line)| index > out && line.contains("IN>"))
    })
}

fn header_positions(lines: &[&str]) -> Vec<usize> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("TOP-MARK"))
        .map(|(index, _)| index)
        .collect()
}

fn assert_single_trailing_header(screen: &str, shell: &str) {
    let lines: Vec<&str> = screen.lines().collect();
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("TOP-MARK"))
            .count(),
        1,
        "{shell}: expected one header, got {screen:?}"
    );
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("BOTTOM-MARK"))
            .count(),
        1,
        "{shell}: expected one BOTTOM-MARK, got {screen:?}"
    );
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("RIGHT-MARK"))
            .count(),
        1,
        "{shell}: expected one RIGHT-MARK, got {screen:?}"
    );
    assert_eq!(
        lines.iter().filter(|line| line.contains('─')).count(),
        1,
        "{shell}: expected one ruler, got {screen:?}"
    );
    assert_eq!(
        lines.iter().filter(|line| line.contains("IN>")).count(),
        1,
        "{shell}: expected one input row, got {screen:?}"
    );
    let input = lines.iter().position(|line| line.contains("IN>")).unwrap();
    let header = header_positions(&lines)[0];
    assert!(
        header < input,
        "{shell}: header must stay above the input row: {screen:?}"
    );
}

#[test]
fn transient_folds_to_the_placeholder_for_zsh_fish_and_pwsh() {
    for shell in ["zsh", "fish", "pwsh"] {
        let session = Session::start_with_config(shell, CONFIG_ALWAYS);
        let initial = wait_for_prompt(&session, Duration::from_secs(5));
        assert!(
            initial.contains("IN>"),
            "{shell}: no initial input row: {initial:?}"
        );

        session.send("printf 'OUT-%s\\n' TRANSIENT");
        let screen = wait_for_output_and_input(&session, "OUT-TRANSIENT", Duration::from_secs(8));
        assert!(
            screen.contains("OUT-TRANSIENT"),
            "{shell}: command did not run: {screen:?}"
        );
        let lines: Vec<&str> = screen.lines().collect();
        let transient = lines
            .iter()
            .position(|line| line.contains("❯ printf 'OUT-%s\\n' TRANSIENT"))
            .unwrap_or_else(|| panic!("{shell}: no transient prompt: {screen:?}"));
        let output = lines
            .iter()
            .position(|line| line.contains("OUT-TRANSIENT"))
            .expect("output");
        assert!(
            transient < output,
            "{shell}: transient must precede output: {screen:?}"
        );
        assert!(
            !lines[transient].contains("IN>") && !lines[transient].contains("RP"),
            "{shell}: transient row must not reuse the input row: {screen:?}"
        );

        let headers = header_positions(&lines);
        assert!(
            headers.iter().all(|index| *index > output),
            "{shell}: old header survived above the transient line: {screen:?}"
        );
        assert_single_trailing_header(&screen, shell);
    }
}

#[test]
fn same_dir_keeps_the_first_prompt_and_folds_a_later_one() {
    for shell in ["zsh", "fish", "pwsh"] {
        let session = Session::start_with_config(shell, CONFIG_SAME_DIR);
        wait_for_prompt(&session, Duration::from_secs(5));
        session.send("printf 'OUT-%s\\n' ONE");
        wait_for_output_and_input(&session, "OUT-ONE", Duration::from_secs(8));
        session.send("printf 'OUT-%s\\n' TWO");
        let screen = wait_for_output_and_input(&session, "OUT-TWO", Duration::from_secs(8));

        let lines: Vec<&str> = screen.lines().collect();
        let first = lines
            .iter()
            .position(|line| line.contains("IN> printf 'OUT-%s\\n' ONE"))
            .unwrap_or_else(|| panic!("{shell}: first prompt was folded: {screen:?}"));
        let second = lines
            .iter()
            .position(|line| line.contains("❯ printf 'OUT-%s\\n' TWO"))
            .unwrap_or_else(|| panic!("{shell}: second prompt was not folded: {screen:?}"));
        assert!(first < second, "{shell}: commands out of order: {screen:?}");
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("TOP-MARK"))
                .count(),
            2,
            "{shell}: expected the first header and the final header: {screen:?}"
        );
        assert!(
            lines[..first].iter().any(|line| line.contains("TOP-MARK")),
            "{shell}: first prompt lost its header: {screen:?}"
        );
        let final_input = lines.iter().rposition(|line| line.contains("IN>")).unwrap();
        assert!(
            final_input > second,
            "{shell}: final input row missing: {screen:?}"
        );
    }
}

#[test]
fn off_and_plain_bash_keep_the_full_prompt() {
    let base = CONFIG_ALWAYS.replace(
        "transient-prompt = \"always\"",
        "transient-prompt = \"off\"",
    );
    for (shell, config) in [("zsh", base.as_str()), ("bash", CONFIG_ALWAYS)] {
        let session = Session::start_with_config(shell, config);
        wait_for_prompt(&session, Duration::from_secs(5));
        session.send("printf 'OUT-%s\\n' KEEP");
        let screen = wait_for_output_and_input(&session, "OUT-KEEP", Duration::from_secs(8));
        let lines: Vec<&str> = screen.lines().collect();
        assert!(
            !screen.contains("❯ printf 'OUT-%s\\n' KEEP"),
            "{shell}: prompt folded unexpectedly: {screen:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("IN> printf 'OUT-%s\\n' KEEP")),
            "{shell}: kept prompt missing: {screen:?}"
        );
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("TOP-MARK"))
                .count(),
            2,
            "{shell}: both prompts must keep their headers: {screen:?}"
        );
    }
}

/// ble.sh is an optional user line editor. The test runs when the environment points at it;
/// plain bash is covered separately above.
#[test]
fn bash_with_ble_folds_the_prompt() {
    let ble = std::env::var("P11K_TEST_BLESH")
        .expect("P11K_TEST_BLESH must point at ble.sh (set by the devShell and nix check)");
    let rc = format!("mkdir -p \"$HOME/.cache\"\nsource '{ble}'\n");
    let session = Session::start_with_config_and_rc("bash", CONFIG_ALWAYS, &rc);
    wait_for_prompt(&session, Duration::from_secs(8));
    session.send("printf 'OUT-%s\\n' BLE");
    let screen = wait_for_output_and_input(&session, "OUT-BLE", Duration::from_secs(8));
    let lines: Vec<&str> = screen.lines().collect();
    let transient = lines
        .iter()
        .position(|line| line.contains("❯ printf 'OUT-%s\\n' BLE"))
        .unwrap_or_else(|| panic!("ble: no transient prompt: {screen:?}"));
    let output = lines
        .iter()
        .position(|line| line.contains("OUT-BLE"))
        .expect("output");
    assert!(
        transient < output,
        "ble: transient must precede output: {screen:?}"
    );
    let headers = header_positions(&lines);
    assert!(
        headers.iter().all(|index| *index > output),
        "ble: old header survived above the transient line: {screen:?}"
    );
    assert_single_trailing_header(&screen, "bash+ble");
}

#[test]
fn zsh_add_zle_hook_widget_hooks_still_run() {
    let rc = r#"
zmodload zsh/zle
autoload -Uz add-zle-hook-widget
_p11k_test_zle_hook() { print -r -- hooked >> "$HOME/azhw.log" }
add-zle-hook-widget zle-line-finish _p11k_test_zle_hook
"#;
    let session = Session::start_with_config_and_rc("zsh", CONFIG_ALWAYS, rc);
    wait_for_prompt(&session, Duration::from_secs(5));
    session.send("printf 'OUT-%s\\n' AZHW");
    let screen = wait_for_output_and_input(&session, "OUT-AZHW", Duration::from_secs(8));
    assert!(
        screen.contains("❯ printf 'OUT-%s\\n' AZHW"),
        "zsh: azhw prompt did not fold: {screen:?}"
    );
    assert!(
        !screen.contains("job table full"),
        "zsh: transient hook recursed: {screen:?}"
    );
    let log = std::fs::read_to_string(session.state_home.join("home/azhw.log"))
        .unwrap_or_else(|error| panic!("zsh: add-zle-hook-widget hook did not run: {error}"));
    assert_eq!(log.trim(), "hooked");
}

#[test]
fn pwsh_resize_does_not_change_the_same_dir_fold_decision() {
    let session = Session::start_with_config("pwsh", CONFIG_SAME_DIR);
    wait_for_prompt(&session, Duration::from_secs(8));
    // F12 re-runs the prompt. The first prompt has no previous finished cwd, so same-dir must
    // keep it whole even after this redraw.
    session.resize(60, 20);
    // Wait for the resized header; sending Enter while pwsh's F12 redraw is still in flight
    // would race the redraw rather than test the fold decision.
    let resized = session.wait_until(Duration::from_secs(5), |screen| {
        screen.lines().any(|line| {
            line.contains("TOP-MARK") && line.contains("RIGHT-MARK") && line.chars().count() < 70
        }) && screen.contains("IN>")
    });
    assert!(
        resized.lines().any(|line| {
            line.contains("TOP-MARK") && line.contains("RIGHT-MARK") && line.chars().count() < 70
        }),
        "pwsh: the header was not repainted at the new width: {resized:?}"
    );
    session.send("printf 'OUT-%s\\n' RESIZED");
    let screen = wait_for_output_and_input(&session, "OUT-RESIZED", Duration::from_secs(8));
    assert!(
        !screen.contains("❯ printf 'OUT-%s\\n' RESIZED"),
        "pwsh: resize changed the same-dir decision and folded the first prompt: {screen:?}"
    );
    assert!(
        screen.contains("IN> printf 'OUT-%s\\n' RESIZED"),
        "pwsh: first prompt lost its input row: {screen:?}"
    );
    let lines: Vec<&str> = screen.lines().collect();
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("TOP-MARK"))
            .count(),
        2,
        "pwsh: expected the resized prompt and the final header: {screen:?}"
    );
}

/// zsh-autocomplete and zsh-syntax-highlighting register line-finish hooks through
/// add-zle-hook-widget. The custom hook test above pins the mechanism; this case loads the real
/// plugins supplied by the devShell/check.
#[test]
fn zsh_real_plugins_coexist_with_transient() {
    let autocomplete = std::env::var("P11K_TEST_ZSH_AUTOCOMPLETE")
        .expect("P11K_TEST_ZSH_AUTOCOMPLETE must point at zsh-autocomplete (set by the devShell and nix check)");
    let syntax = std::env::var("P11K_TEST_ZSH_SYNTAX_HIGHLIGHTING")
        .expect("P11K_TEST_ZSH_SYNTAX_HIGHLIGHTING must point at zsh-syntax-highlighting (set by the devShell and nix check)");
    let rc =
        format!("autoload -Uz compinit\ncompinit\nsource '{autocomplete}'\nsource '{syntax}'\n");
    let session = Session::start_with_config_and_rc("zsh", CONFIG_ALWAYS, &rc);
    wait_for_prompt(&session, Duration::from_secs(8));
    session.send("printf 'OUT-%s\\n' PLUGIN");
    let screen = wait_for_output_and_input(&session, "OUT-PLUGIN", Duration::from_secs(8));
    assert!(
        screen.contains("❯ printf 'OUT-%s\\n' PLUGIN"),
        "zsh: plugin chain broke the transient fold: {screen:?}"
    );
    assert!(
        !screen.contains("job table full"),
        "zsh: transient hook recursed with plugins: {screen:?}"
    );
}

#[test]
fn same_dir_keeps_the_prompt_after_cd_and_folds_the_next_one() {
    for shell in ["zsh", "fish", "pwsh"] {
        let session = Session::start_with_config(shell, CONFIG_SAME_DIR);
        wait_for_prompt(&session, Duration::from_secs(5));
        session.send("cd /tmp");
        let screen = session.wait_until(Duration::from_secs(8), |screen| {
            screen
                .lines()
                .filter(|line| line.contains("TOP-MARK"))
                .count()
                >= 2
                && screen.contains("IN> cd /tmp")
        });
        assert!(
            screen.contains("IN> cd /tmp"),
            "{shell}: prompt after cd was folded: {screen:?}"
        );
        session.send("printf 'OUT-%s\\n' AFTER-CD");
        let screen = wait_for_output_and_input(&session, "OUT-AFTER-CD", Duration::from_secs(8));
        assert!(
            screen.contains("IN> printf 'OUT-%s\\n' AFTER-CD"),
            "{shell}: prompt after cd must stay whole: {screen:?}"
        );
        session.send("printf 'OUT-%s\\n' FOLD-NEXT");
        let screen = wait_for_output_and_input(&session, "OUT-FOLD-NEXT", Duration::from_secs(8));
        assert!(
            screen.contains("❯ printf 'OUT-%s\\n' FOLD-NEXT"),
            "{shell}: next prompt in the same directory should fold: {screen:?}"
        );
    }
}

#[test]
fn bash_with_ble_same_dir_folds_only_later_prompts() {
    let ble = std::env::var("P11K_TEST_BLESH")
        .expect("P11K_TEST_BLESH must point at ble.sh (set by the devShell and nix check)");
    let rc = format!("mkdir -p \"$HOME/.cache\"\nsource '{ble}'\n");
    let session = Session::start_with_config_and_rc("bash", CONFIG_SAME_DIR, &rc);
    wait_for_prompt(&session, Duration::from_secs(8));
    session.send("printf 'OUT-%s\\n' ONE");
    wait_for_output_and_input(&session, "OUT-ONE", Duration::from_secs(8));
    session.send("printf 'OUT-%s\\n' TWO");
    let screen = wait_for_output_and_input(&session, "OUT-TWO", Duration::from_secs(8));
    assert!(
        screen.contains("IN> printf 'OUT-%s\\n' ONE"),
        "ble: first prompt must stay whole: {screen:?}"
    );
    assert!(
        screen.contains("❯ printf 'OUT-%s\\n' TWO"),
        "ble: second prompt should fold: {screen:?}"
    );
}
