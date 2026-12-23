//! OSC 133 and OSC 633 shell-integration markers. tmux screen captures strip these sequences,
//! so these tests record the raw pane bytes through `pipe-pane` and assert on the wire order.

mod common;

use std::time::Duration;

use common::*;

const CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "TOP-MARK" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "IN>" }]]
right = []
"#;

/// Extract OSC `proto;...` payloads without the ESC, `]`, `proto;` prefix or terminator.
fn markers(raw: &str, proto: &str) -> Vec<String> {
    osc_payloads(raw, proto)
}

fn position(markers: &[String], value: &str) -> Option<usize> {
    markers.iter().position(|marker| marker == value)
}

fn start(shell: &str, osc: &str, ble: bool) -> Session {
    let env = format!("P11K_OSC={osc}");
    if ble {
        let ble = std::env::var("P11K_TEST_BLESH")
            .expect("P11K_TEST_BLESH must point at ble.sh (set by the devShell and nix check)");
        let rc = format!("mkdir -p \"$HOME/.cache\"\nsource '{ble}'\n");
        Session::start_with_config_env_rc(shell, CONFIG, &env, &rc)
    } else {
        Session::start_with_config_and_env(shell, CONFIG, &env)
    }
}

/// Run `false` and a command containing a semicolon and backslash, then return the raw wire
/// output once both commands have finished. The second command exercises the 633 escape rule.
fn run_commands(session: &Session, proto: &str) -> String {
    let state_home = &session.state_home;
    let raw_path = state_home.join("raw-osc");
    let _ = std::fs::remove_file(&raw_path);
    session.wait_until(Duration::from_secs(8), |screen| {
        screen.contains("TOP-MARK") && screen.contains("IN>")
    });
    session.record_output(&raw_path);
    session.send("false");
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        let found = markers(raw, proto);
        let Some(d1) = position(&found, "D;1") else {
            return false;
        };
        let tail = &found[d1 + 1..];
        tail.iter().any(|m| m == "A" || m.starts_with("A;")) && tail.iter().any(|m| m == "B")
    });
    assert!(
        markers(&raw, proto).iter().any(|marker| marker == "D;1"),
        "the first command did not finish: {raw:?}"
    );
    // ble.sh clears the previous prompt, so the visible TOP-MARK count is not a reliable
    // "second prompt" signal; the raw A/B markers prove the new prompt, and the screen wait
    // confirms its header and input row are painted before the next command.
    let seen = session.wait_until(Duration::from_secs(8), |screen| prompts_ready(screen, 1));
    assert!(
        prompts_ready(&seen, 1),
        "the prompt after `false` was not ready: {seen:?}"
    );
    session.send("echo 'a;b\\c'");
    let screen = session.wait_until(Duration::from_secs(8), |screen| screen.contains("a;b\\c"));
    assert!(
        screen.contains("a;b\\c"),
        "the second command did not run: {screen:?}"
    );
    // Wait for the prompt after the last command as well. A fixed sleep after D;0 is too tight
    // on a busy machine and drops the second set of A/B markers the callers assert on.
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        if raw.matches("D;0").count() < 1 || raw.matches("D;1").count() < 1 {
            return false;
        }
        let found = markers(raw, proto);
        let Some(d) = position(&found, "D;0") else {
            return false;
        };
        // OSC 133 carries prompt-start as `A;redraw=0`; OSC 633 uses a bare `A`.
        found
            .iter()
            .skip(d + 1)
            .any(|m| m == "A" || m.starts_with("A;"))
            && found.iter().skip(d + 1).any(|m| m == "B")
    });
    std::fs::read_to_string(&raw_path).unwrap_or(raw)
}

#[test]
fn final_term_markers_report_prompt_command_and_status() {
    for (shell, ble) in [
        ("zsh", false),
        ("fish", false),
        ("pwsh", false),
        ("bash", false),
        ("bash", true),
    ] {
        let session = start(shell, "133", ble);
        let raw = run_commands(&session, "133");
        let found = markers(&raw, "133");
        let a = "A;redraw=0";
        assert!(
            found.iter().filter(|m| *m == a).count() >= 2,
            "{shell}: A: {found:?}"
        );
        assert!(
            found.iter().filter(|m| **m == "B").count() >= 2,
            "{shell}: B: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "C").count(),
            2,
            "{shell}: C count: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "D;1").count(),
            1,
            "{shell}: D;1: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "D;0").count(),
            1,
            "{shell}: D;0: {found:?}"
        );
        let c_positions: Vec<usize> = found
            .iter()
            .enumerate()
            .filter(|(_, marker)| *marker == "C")
            .map(|(index, _)| index)
            .collect();
        let d1 = position(&found, "D;1").unwrap();
        let d0 = position(&found, "D;0").unwrap();
        assert!(c_positions[0] < d1, "{shell}: C before D;1: {found:?}");
        assert!(d1 < c_positions[1], "{shell}: D;1 before next C: {found:?}");
        assert!(c_positions[1] < d0, "{shell}: C before D;0: {found:?}");
        assert!(
            markers(&raw, "633").is_empty(),
            "{shell}: unexpected 633: {raw:?}"
        );
        // Fish 4.9 emits native OSC 133 prompt marks unless told otherwise; p11k disables them
        // so the terminal sees one set of markers.
        assert!(
            !raw.contains("cmdline_url"),
            "{shell}: fish native C leaked: {found:?}"
        );
        assert!(
            !raw.contains("click_events"),
            "{shell}: fish native A leaked: {found:?}"
        );
    }
}

#[test]
fn vscode_markers_include_command_line_properties_and_status() {
    for (shell, ble) in [
        ("zsh", false),
        ("fish", false),
        ("pwsh", false),
        ("bash", false),
        ("bash", true),
    ] {
        let session = start(shell, "633", ble);
        let raw = run_commands(&session, "633");
        let found = markers(&raw, "633");
        assert!(
            position(&found, "A").is_some(),
            "{shell}: no 633;A: {found:?}"
        );
        assert!(
            position(&found, "B").is_some(),
            "{shell}: no 633;B: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "C").count(),
            2,
            "{shell}: C count: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "D;1").count(),
            1,
            "{shell}: D;1: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "D;0").count(),
            1,
            "{shell}: D;0: {found:?}"
        );
        assert!(
            found.iter().any(|m| m.starts_with("P;Cwd=/")),
            "{shell}: no P;Cwd: {found:?}"
        );
        assert!(
            found.iter().any(|m| m == "P;IsWindows=False"),
            "{shell}: no P;IsWindows: {found:?}"
        );
        assert!(
            found
                .iter()
                .any(|m| m.starts_with("P;Prompt=") && m.contains("IN>")),
            "{shell}: no P;Prompt: {found:?}"
        );
        if shell != "fish" {
            assert!(
                found.iter().any(|m| m.starts_with("P;ContinuationPrompt=")),
                "{shell}: no P;ContinuationPrompt: {found:?}"
            );
        }
        assert!(
            markers(&raw, "133").is_empty(),
            "{shell}: unexpected 133: {raw:?}"
        );
        assert!(
            found.iter().any(|m| m == "E;echo 'a\\x3bb\\\\c';"),
            "{shell}: E was not escaped: {found:?}"
        );
        assert!(
            found.iter().any(|m| m == "E;false;"),
            "{shell}: E false missing: {found:?}"
        );
        assert!(
            found.iter().any(|m| m == "P;HasRichCommandDetection=True"),
            "{shell}: no rich detection property: {found:?}"
        );
        let c_positions: Vec<usize> = found
            .iter()
            .enumerate()
            .filter(|(_, marker)| *marker == "C")
            .map(|(index, _)| index)
            .collect();
        let d1 = position(&found, "D;1").unwrap();
        let d0 = position(&found, "D;0").unwrap();
        assert!(c_positions[0] < d1, "{shell}: C before D;1: {found:?}");
        assert!(d1 < c_positions[1], "{shell}: D;1 before next C: {found:?}");
        assert!(c_positions[1] < d0, "{shell}: C before D;0: {found:?}");
        assert!(
            found.iter().filter(|m| **m == "B").count() >= 2,
            "{shell}: B: {found:?}"
        );
    }
}

#[test]
fn term_program_vscode_selects_the_633_protocol_without_an_override() {
    let session = Session::start_with_config_and_env("zsh", CONFIG, "TERM_PROGRAM=vscode");
    let raw = run_commands(&session, "633");
    let found = markers(&raw, "633");
    assert!(position(&found, "A").is_some(), "no 633;A: {found:?}");
    assert!(position(&found, "D;1").is_some(), "no 633;D;1: {found:?}");
    assert!(
        markers(&raw, "133").is_empty(),
        "TERM_PROGRAM=vscode still emitted 133: {raw:?}"
    );
}

const TRANSIENT_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "TOP-MARK" }]]
right = []
prompt-add-newline = 0
show-ruler = false
transient-prompt = "always"

[layout.input]
left = [[{ text = "IN>" }]]
right = []
"#;

#[test]
fn the_transient_line_carries_its_own_prompt_markers() {
    for (shell, ble) in [
        ("zsh", false),
        ("fish", false),
        ("pwsh", false),
        ("bash", true),
    ] {
        let env = "P11K_OSC=633";
        let session = if ble {
            let path = std::env::var("P11K_TEST_BLESH")
                .expect("P11K_TEST_BLESH must point at ble.sh (set by the devShell and nix check)");
            let rc = format!("mkdir -p \"$HOME/.cache\"\nsource '{path}'\n");
            Session::start_with_config_env_rc(shell, TRANSIENT_CONFIG, env, &rc)
        } else {
            Session::start_with_config_and_env(shell, TRANSIENT_CONFIG, env)
        };
        let raw_path = session.state_home.join(format!("raw-transient-{shell}"));
        session.wait_until(Duration::from_secs(8), |screen| {
            screen.contains("TOP-MARK") && screen.contains("IN>")
        });
        session.record_output(&raw_path);
        session.send("false");
        let screen =
            session.wait_until(Duration::from_secs(8), |screen| screen.contains("❯ false"));
        assert!(
            screen.contains("❯ false"),
            "{shell}: the prompt did not fold: {screen:?}"
        );
        // Wait until the next normal prompt's complete A/B markers follow D;1 in the parsed
        // wire payloads; a raw byte scan can match a letter in echoed command text.
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(15), |raw| {
            let found = markers(raw, "633");
            let Some(d1) = position(&found, "D;1") else {
                return false;
            };
            let tail = &found[d1 + 1..];
            tail.iter().any(|m| m == "A") && tail.iter().any(|m| m == "B")
        });
        let raw = std::fs::read_to_string(&raw_path).unwrap_or(raw);
        let found = markers(&raw, "633");
        let d1 = position(&found, "D;1").expect("D;1");
        assert!(
            found[d1 + 1..].iter().any(|m| m == "A") && found[d1 + 1..].iter().any(|m| m == "B"),
            "{shell}: the next prompt A/B markers did not arrive: {found:?}"
        );
        // The initial prompt predates recording. The transient contributes A/B before E/C; the
        // next prompt contributes A/B after D.
        assert!(
            found.iter().filter(|m| **m == "A").count() >= 2,
            "{shell}: transient A missing: {found:?}"
        );
        assert!(
            found.iter().filter(|m| **m == "B").count() >= 2,
            "{shell}: transient B missing: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "C").count(),
            1,
            "{shell}: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "D;1").count(),
            1,
            "{shell}: {found:?}"
        );
        // ble.sh can print a stray B while it redraws the prompt; pair the B that follows an A
        // with that A and require it to precede C.
        let a = position(&found, "A").unwrap();
        let b = found
            .iter()
            .enumerate()
            .skip(a + 1)
            .find(|(_, m)| *m == "B")
            .map(|(i, _)| i)
            .expect("B after transient A");
        let c = found
            .iter()
            .enumerate()
            .skip(b + 1)
            .find(|(_, m)| *m == "C")
            .map(|(i, _)| i)
            .expect("C after transient B");
        let d = position(&found, "D;1").unwrap();
        assert!(
            a < b && b < c,
            "{shell}: transient A/B must open the folded prompt before C: {found:?}"
        );
        assert!(
            found.iter().skip(d + 1).any(|m| m == "A"),
            "{shell}: the next normal prompt must open with A again: {found:?}"
        );
    }
}

const RIGHT_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "TOP-MARK" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "IN>" }]]
right = [[{ text = "RIGHT-MARK" }]]
"#;

fn wait_for_prompt(screen: &str) -> bool {
    screen.contains("TOP-MARK") && screen.contains("IN>")
}

/// The nth prompt has painted its header and the input row below it. Waiting for TOP-MARK alone
/// can return while the prompt is still being drawn, before pwsh's PSReadLine accepts Enter.
fn prompts_ready(screen: &str, count: usize) -> bool {
    let lines: Vec<&str> = screen.lines().collect();
    let headers: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("TOP-MARK"))
        .map(|(index, _)| index)
        .collect();
    headers.len() >= count
        && headers
            .last()
            .is_some_and(|header| lines[header + 1..].iter().any(|line| line.contains("IN>")))
}

#[test]
fn bash_user_prompt_command_keeps_exit_status() {
    for ble in [false, true] {
        let env = "P11K_OSC=633";
        let mut rc = String::from("PROMPT_COMMAND='true'\n");
        if ble {
            let path = std::env::var("P11K_TEST_BLESH")
                .expect("P11K_TEST_BLESH must point at ble.sh (set by the devShell and nix check)");
            rc = format!("mkdir -p \"$HOME/.cache\"\nsource '{path}'\n{rc}");
        }
        let session = Session::start_with_config_env_rc("bash", CONFIG, env, &rc);
        let raw_path = session.state_home.join("raw-promptcmd");
        session.wait_until(Duration::from_secs(8), wait_for_prompt);
        session.record_output(&raw_path);
        session.send("false");
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
            raw.matches("D;1").count() >= 1
        });
        assert!(
            raw.matches("D;1").count() >= 1,
            "ble={ble}: a user PROMPT_COMMAND must not turn false into success: {raw:?}"
        );
        session.send("echo 'STATUS-OK'");
        session.wait_until(Duration::from_secs(8), |screen| {
            screen.contains("STATUS-OK")
        });
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
            raw.matches("D;0").count() >= 1
        });
        assert!(
            raw.matches("D;0").count() >= 1,
            "ble={ble}: the next command should report success: {raw:?}"
        );
    }
}

#[test]
fn bash_with_preexec_owner_keeps_the_ps0_fallback() {
    let session = Session::start_with_config_env_rc(
        "bash",
        CONFIG,
        "P11K_OSC=633",
        "bash_preexec_imported=1\n",
    );
    let raw_path = session.state_home.join("raw-user-debug");
    session.wait_until(Duration::from_secs(8), wait_for_prompt);
    session.record_output(&raw_path);
    session.send("false");
    let _ = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;1").count() >= 1
    });
    session.send("echo 'FALLBACK-OK'");
    session.wait_until(Duration::from_secs(8), |screen| {
        screen.contains("FALLBACK-OK")
    });
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;0").count() >= 1
    });
    let found = markers(&raw, "633");
    assert!(
        !found.iter().any(|m| m.starts_with("E;")),
        "bash-preexec must keep the PS0 fallback without E: {found:?}"
    );
    assert!(
        !found.iter().any(|m| m == "P;HasRichCommandDetection=True"),
        "the PS0 fallback must not claim rich detection: {found:?}"
    );
    assert!(
        found.iter().any(|m| m == "P;HasRichCommandDetection=False"),
        "the PS0 fallback must downgrade rich detection: {found:?}"
    );
    assert_eq!(found.iter().filter(|m| **m == "C").count(), 2, "{found:?}");
    assert!(found.iter().any(|m| m == "D;1"), "{found:?}");
    assert!(found.iter().any(|m| m == "D;0"), "{found:?}");
}

#[test]
fn pwsh_ctrl_o_reports_command_start_and_status() {
    let session = Session::start_with_config_and_env("pwsh", CONFIG, "P11K_OSC=633");
    let raw_path = session.state_home.join("raw-ctrlo");
    session.wait_until(Duration::from_secs(8), wait_for_prompt);
    session.record_output(&raw_path);
    session.send_text("echo one");
    session.send_key("C-o");
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.contains("E;echo one") && raw.contains("D;0")
    });
    let found = markers(&raw, "633");
    assert!(
        found.iter().any(|m| m == "E;echo one;"),
        "Ctrl+O must report the accepted command line: {found:?}"
    );
    assert!(
        found.iter().any(|m| m == "D;0"),
        "Ctrl+O must report the finished command: {found:?}"
    );
    assert!(
        found.iter().any(|m| m == "C"),
        "Ctrl+O must report command execution: {found:?}"
    );
}

#[test]
fn pwsh_exit_status_reports_success_or_failure_only() {
    let session = Session::start_with_config_and_env("pwsh", CONFIG, "P11K_OSC=633");
    let raw_path = session.state_home.join("raw-pwsh-status");
    session.wait_until(Duration::from_secs(8), wait_for_prompt);
    session.record_output(&raw_path);
    session.wait_until(Duration::from_secs(2), |_| raw_path.exists());
    assert!(raw_path.exists(), "tmux did not start the output recorder");
    let marker_count = |raw: &str, wanted: &str| {
        markers(raw, "633")
            .iter()
            .filter(|marker| *marker == wanted)
            .count()
    };
    session.send("sh -c 'exit 7'");
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        marker_count(raw, "D;1") >= 1 && marker_count(raw, "B") >= 1
    });
    assert!(
        marker_count(&raw, "D;1") >= 1,
        "the native failure did not report: {raw:?}"
    );
    let seen = session.wait_until(Duration::from_secs(8), |screen| prompts_ready(screen, 2));
    assert!(
        prompts_ready(&seen, 2),
        "the prompt after the native failure was not ready: {seen:?}"
    );
    session.send("Get-Item /definitely-not-there");
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        marker_count(raw, "D;1") >= 2 && marker_count(raw, "B") >= 2
    });
    assert!(
        marker_count(&raw, "D;1") >= 2,
        "the failed cmdlet did not report: {raw:?}"
    );
    let seen = session.wait_until(Duration::from_secs(8), |screen| prompts_ready(screen, 3));
    assert!(
        prompts_ready(&seen, 3),
        "the prompt after the failed cmdlet was not ready: {seen:?}"
    );
    session.send("true");
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        marker_count(raw, "D;0") >= 1 && marker_count(raw, "B") >= 3
    });
    let seen = session.wait_until(Duration::from_secs(8), |screen| prompts_ready(screen, 4));
    assert!(
        prompts_ready(&seen, 4),
        "the prompt after `true` was not ready: {seen:?}"
    );
    let found = markers(&raw, "633");
    assert_eq!(
        found.iter().filter(|m| **m == "D;1").count(),
        2,
        "the native failure and the failed cmdlet both report 1: {found:?}"
    );
    assert_eq!(
        found.iter().filter(|m| **m == "D;0").count(),
        1,
        "the successful command reports 0: {found:?}"
    );
    assert!(
        !found.iter().any(|m| m == "D;7"),
        "pwsh must not report a stale native exit code: {found:?}"
    );
}

#[test]
fn fish_escape_encodes_control_bytes() {
    let template = include_str!("../templates/fish/p11k.fish");
    let start = template
        .find("function _p11k_escape_633")
        .expect("fish escape function exists");
    let end = template[start..]
        .find("\nend\n")
        .expect("fish escape function ends")
        + start
        + "\nend\n".len();
    let script = format!(
        "{}\nprintf '[%s]' (_p11k_escape_633 (printf 'a\\x01b;\\\\\\\\c\\x7f'))\n",
        &template[start..end]
    );
    let output = std::process::Command::new("fish")
        .args(["--no-config", "-c", &script])
        // Do not let the developer's fish configuration or environment decide how the escape
        // helper behaves.
        .env_clear()
        .env("PATH", std::env::var_os("PATH").expect("PATH is set"))
        .env("HOME", std::env::temp_dir())
        .output()
        .expect("fish runs");
    assert!(output.status.success(), "fish failed: {:?}", output.stderr);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "[a\\x01b\\x3b\\\\c\\x7f]"
    );
}

#[test]
fn nonce_is_attached_and_not_inherited_by_commands() {
    let session =
        Session::start_with_config_and_env("zsh", CONFIG, "P11K_OSC=633 VSCODE_NONCE=testnonce");
    let raw_path = session.state_home.join("raw-nonce");
    session.wait_until(Duration::from_secs(8), wait_for_prompt);
    session.record_output(&raw_path);
    session.send("printf 'ENV=[%s|%s]\\n' \"$P11K_OSC\" \"$VSCODE_NONCE\"");
    let screen = session.wait_until(Duration::from_secs(8), |screen| screen.contains("ENV=[|]"));
    assert!(
        screen.contains("ENV=[|]"),
        "a consumed terminal variable leaked into the command: {screen:?}"
    );
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.contains("D;0") && raw.matches("P;Cwd=").count() >= 1
    });
    let found = markers(&raw, "633");
    assert!(
        found
            .iter()
            .any(|m| m.starts_with("E;") && m.ends_with(";testnonce")),
        "E must carry the nonce: {found:?}"
    );
    assert!(
        found
            .iter()
            .any(|m| m.starts_with("P;Cwd=") && m.ends_with(";testnonce")),
        "Cwd must carry the nonce: {found:?}"
    );
}

#[test]
fn continuation_and_right_prompt_are_marked() {
    for shell in ["zsh", "bash"] {
        let session = Session::start_with_config_and_env(shell, RIGHT_CONFIG, "P11K_OSC=633");
        let raw_path = session.state_home.join(format!("raw-multiline-{shell}"));
        session.wait_until(Duration::from_secs(8), wait_for_prompt);
        session.record_output(&raw_path);
        session.send_text("echo 'a");
        session.send_key("Enter");
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
            let found = markers(raw, "633");
            found.iter().any(|m| m == "F") && found.iter().any(|m| m == "G")
        });
        assert!(
            markers(&raw, "633").iter().any(|m| m == "F"),
            "{shell}: the continuation prompt did not appear: {raw:?}"
        );
        session.send_text("b'");
        session.send_key("Enter");
        // `D;0` is written by the prompt hook before the prompt and its right prompt print.
        // Wait for the markers that follow it so a loaded machine cannot cut the capture short
        // between the status marker and the right-prompt bounds.
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
            let Some(last) = raw.rfind("D;0") else {
                return false;
            };
            let tail = &raw[last..];
            if shell == "zsh" {
                tail.contains("]633;H") && tail.contains("]633;I")
            } else {
                tail.contains("]633;B") || tail.contains("]633;A")
            }
        });
        let found = markers(&raw, "633");
        assert!(
            found.iter().any(|m| m == "E;echo 'a\\x0ab';"),
            "{shell}: the multiline command line must be escaped: {found:?}"
        );
        assert!(
            found.iter().any(|m| m == "F") && found.iter().any(|m| m == "G"),
            "{shell}: continuation prompt must be bounded by F/G: {found:?}"
        );
        if shell == "zsh" {
            assert!(
                found.iter().any(|m| m == "H") && found.iter().any(|m| m == "I"),
                "{shell}: right prompt must be bounded by H/I: {found:?}"
            );
        }
    }
}

#[test]
fn fish_right_prompt_is_marked() {
    let session = Session::start_with_config_and_env("fish", RIGHT_CONFIG, "P11K_OSC=633");
    let raw_path = session.state_home.join("raw-right-fish");
    session.wait_until(Duration::from_secs(8), wait_for_prompt);
    session.record_output(&raw_path);
    session.send("echo right");
    let raw =
        session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| raw.contains("D;0"));
    let found = markers(&raw, "633");
    assert!(
        found.iter().any(|m| m == "H") && found.iter().any(|m| m == "I"),
        "fish right prompt must be bounded by H/I: {found:?}"
    );
}

#[test]
fn environment_reporting_emits_single_variables() {
    for shell in ["zsh", "fish", "pwsh", "bash"] {
        let session = Session::start_with_config_and_env(
            shell,
            CONFIG,
            "P11K_OSC=633 VSCODE_NONCE=envnonce VSCODE_SHELL_ENV_REPORTING=P11K_TEST_ENV P11K_TEST_ENV='hello;world\\x'",
        );
        let raw_path = session.state_home.join(format!("raw-env-{shell}"));
        session.wait_until(Duration::from_secs(8), wait_for_prompt);
        session.record_output(&raw_path);
        session.send("echo env");
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
            raw.contains("EnvSingleEnd")
        });
        let screen = session.screen();
        assert!(
            !screen.contains("local: can only be used in a function"),
            "{shell}: environment setup failed: {screen:?}"
        );
        let found = markers(&raw, "633");
        assert!(
            found.iter().any(|m| m == "EnvSingleStart;1;envnonce"),
            "{shell}: missing EnvSingleStart with nonce: {found:?}"
        );
        assert!(
            found
                .iter()
                .any(|m| m == "EnvSingleEntry;P11K_TEST_ENV;hello\\x3bworld\\\\x;envnonce"),
            "{shell}: missing escaped environment value with nonce: {found:?}"
        );
        assert!(
            found.iter().any(|m| m == "EnvSingleEnd;envnonce"),
            "{shell}: missing EnvSingleEnd with nonce: {found:?}"
        );
    }
}

#[test]
fn no_theme_still_pairs_the_prompt_markers() {
    let session = Session::spawn(Some("zsh"), None, Some("P11K_OSC=633"), false, &[], None);
    let raw_path = session.state_home.join("raw-noconfig");
    session.wait_until(Duration::from_secs(8), |screen| screen.contains('❯'));
    session.record_output(&raw_path);
    session.send("false");
    let _ = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;1").count() >= 1
    });
    session.send("echo 'NEXT-MARK'");
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;0").count() >= 1
    });
    let found = markers(&raw, "633");
    let d1 = position(&found, "D;1").expect("D after the failed command");
    let a = position(&found, "A").expect("A on the next prompt");
    let b = position(&found, "B").expect("B after the next prompt");
    let c = found
        .iter()
        .rposition(|m| m == "C")
        .expect("C before the second command");
    let d0 = position(&found, "D;0").expect("D after the second command");
    assert!(
        d1 < a && a < b && b < c && c < d0,
        "A/B/C/D out of order: {found:?}"
    );
}

fn between(found: &[String], start: usize, end: usize, wanted: &[&str]) -> Vec<String> {
    found[start + 1..end]
        .iter()
        .filter(|marker| wanted.contains(&marker.as_str()))
        .cloned()
        .collect()
}

#[test]
fn violent_resize_after_commands_keeps_one_marker_set() {
    for shell in ["zsh", "fish", "pwsh", "bash"] {
        let session = Session::start_with_config_and_env(shell, RIGHT_CONFIG, "P11K_OSC=633");
        let raw_path = session.state_home.join(format!("raw-violent-idle-{shell}"));
        session.wait_until(Duration::from_secs(8), wait_for_prompt);
        session.record_output(&raw_path);
        session.send("false");
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
            let found = markers(raw, "633");
            let Some(d1) = position(&found, "D;1") else {
                return false;
            };
            found[d1 + 1..].iter().any(|marker| marker == "B")
        });
        assert!(
            markers(&raw, "633").iter().any(|marker| marker == "D;1"),
            "{shell}: `false` did not finish: {raw:?}"
        );
        let seen = session.wait_until(Duration::from_secs(8), |screen| prompts_ready(screen, 2));
        assert!(
            prompts_ready(&seen, 2),
            "{shell}: the prompt after `false` was not ready: {seen:?}"
        );
        session.send("echo 'FIRST-OK'");
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
            let found = markers(raw, "633");
            let Some(d0) = position(&found, "D;0") else {
                return false;
            };
            found[d0 + 1..].iter().any(|marker| marker == "B")
        });
        assert!(
            markers(&raw, "633").iter().any(|marker| marker == "D;0"),
            "{shell}: FIRST-OK did not finish: {raw:?}"
        );
        let seen = session.wait_until(Duration::from_secs(8), |screen| {
            prompts_ready(screen, 3) && screen.contains("FIRST-OK")
        });
        assert!(
            prompts_ready(&seen, 3) && seen.contains("FIRST-OK"),
            "{shell}: the prompt after FIRST-OK was not ready: {seen:?}"
        );
        session.send_text("echo 'BURST-OK'");
        session.wait_until(Duration::from_secs(5), |screen| {
            screen.contains("echo 'BURST-OK'")
        });
        let b_before = std::fs::read_to_string(&raw_path)
            .map(|raw| {
                markers(&raw, "633")
                    .iter()
                    .filter(|marker| *marker == "B")
                    .count()
            })
            .unwrap_or(0);
        session.resize_burst(&[(40, 24), (100, 24), (55, 24), (90, 24), (60, 24), (100, 24)]);
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            screen.contains("echo 'BURST-OK'") && screen.contains("IN>")
        });
        assert!(
            screen.contains("echo 'BURST-OK'"),
            "{shell}: rapid resize lost the typed buffer: {screen:?}"
        );
        // pwsh redraws its prompt after the resize and emits fresh A/B markers; wait for them
        // before submitting so Enter cannot race the redraw on a loaded machine.
        if shell == "pwsh" {
            let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(10), |raw| {
                markers(raw, "633")
                    .iter()
                    .filter(|marker| *marker == "B")
                    .count()
                    > b_before
            });
            assert!(
                markers(&raw, "633")
                    .iter()
                    .filter(|marker| *marker == "B")
                    .count()
                    > b_before,
                "{shell}: the resize redraw did not emit a new B marker: {raw:?}"
            );
        }
        session.send_key("Enter");
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(10), |raw| {
            let found = markers(raw, "633");
            let d0: Vec<usize> = found
                .iter()
                .enumerate()
                .filter(|(_, marker)| *marker == "D;0")
                .map(|(index, _)| index)
                .collect();
            let Some(last) = d0.last() else {
                return false;
            };
            d0.len() >= 2 && found[last + 1..].iter().any(|marker| marker == "B")
        });
        let raw = std::fs::read_to_string(&raw_path).unwrap_or(raw);
        let found = markers(&raw, "633");
        assert_eq!(
            found.iter().filter(|m| **m == "E;false;").count(),
            1,
            "{shell}: first command line: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "C").count(),
            3,
            "{shell}: one C per command: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "D;1").count(),
            1,
            "{shell}: one failed status: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "D;0").count(),
            2,
            "{shell}: one success status per success: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| m.starts_with("E;")).count(),
            3,
            "{shell}: one E per command: {found:?}"
        );
        assert!(
            found
                .iter()
                .any(|m| m.starts_with("E;") && m.contains("BURST-OK")),
            "{shell}: the command after the resize was not reported: {found:?}"
        );
        let a_count = found.iter().filter(|m| **m == "A").count();
        let b_count = found.iter().filter(|m| **m == "B").count();
        if shell == "fish" {
            // fish redraws B for every prompt redraw; the engine emits A only when it repaints
            // (a burst ending at the original size may not), so a redraw can have B without A.
            assert!(
                b_count >= 2 && a_count >= 1,
                "{shell}: missing prompt markers: {found:?}"
            );
        } else {
            assert_eq!(a_count, b_count, "{shell}: unpaired A/B: {found:?}");
            assert!(a_count >= 2, "{shell}: missing prompt markers: {found:?}");
        }
        if matches!(shell, "zsh" | "fish") {
            assert_eq!(
                found.iter().filter(|m| **m == "H").count(),
                found.iter().filter(|m| **m == "I").count(),
                "{shell}: unpaired H/I: {found:?}"
            );
        } else {
            assert!(
                !found.iter().any(|m| m == "H" || m == "I"),
                "{shell}: unexpected right-prompt markers: {found:?}"
            );
        }
        // Every command has exactly one C and one D; no prompt or right-prompt marker appears
        // inside a running command.
        let c_positions: Vec<usize> = found
            .iter()
            .enumerate()
            .filter(|(_, m)| *m == "C")
            .map(|(i, _)| i)
            .collect();
        let d_positions: Vec<usize> = found
            .iter()
            .enumerate()
            .filter(|(_, m)| m.starts_with("D;"))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(c_positions.len(), 3, "{shell}: {found:?}");
        assert_eq!(d_positions.len(), 3, "{shell}: {found:?}");
        for (c, d) in c_positions.iter().zip(&d_positions) {
            assert!(c < d, "{shell}: C after D: {found:?}");
            let inside = between(&found, *c, *d, &["A", "B", "H", "I", "F", "G"]);
            assert!(
                inside.is_empty(),
                "{shell}: prompt markers inside a command: {found:?}"
            );
        }
        assert!(found.iter().any(|m| m == "D;1"), "{shell}: {found:?}");
        assert!(
            found.iter().filter(|m| **m == "D;0").count() == 2,
            "{shell}: {found:?}"
        );
        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: engine did not exit"
        );
    }
}

#[test]
fn violent_resize_during_a_command_keeps_one_lifecycle() {
    for shell in ["zsh", "fish", "pwsh", "bash"] {
        let session = Session::start_with_config_and_env(shell, RIGHT_CONFIG, "P11K_OSC=633");
        let raw_path = session
            .state_home
            .join(format!("raw-violent-running-{shell}"));
        session.wait_until(Duration::from_secs(8), wait_for_prompt);
        session.record_output(&raw_path);
        session.send("printf 'ONE\\n'; sleep 1; printf 'TWO\\n'");
        let seen = session.wait_until(Duration::from_secs(2), |screen| {
            screen.lines().any(|line| line.trim() == "ONE")
        });
        assert!(
            seen.lines().any(|line| line.trim() == "ONE"),
            "{shell}: the command output did not start before the resize: {seen:?}"
        );
        session.resize_burst(&[(40, 24), (100, 24), (55, 24), (90, 24), (60, 24), (100, 24)]);
        // Wait for the prompt that follows the command; a fixed sleep after D;0 is too tight
        // when the machine is busy and makes the marker-order checks flaky.
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(12), |raw| {
            let found = markers(raw, "633");
            let Some(d) = position(&found, "D;0") else {
                return false;
            };
            found
                .iter()
                .skip(d + 1)
                .filter(|m| **m == "A" || **m == "B")
                .count()
                >= 2
        });
        let found = markers(&raw, "633");
        assert_eq!(
            found.iter().filter(|m| m.starts_with("E;")).count(),
            1,
            "{shell}: one command line: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "C").count(),
            1,
            "{shell}: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "D;0").count(),
            1,
            "{shell}: {found:?}"
        );
        assert!(
            found
                .iter()
                .any(|m| m.starts_with("E;") && m.contains("sleep 1") && m.contains("TWO")),
            "{shell}: the full command line must be reported: {found:?}"
        );
        let c = position(&found, "C").expect("C");
        let d = position(&found, "D;0").expect("D;0");
        assert!(c < d, "{shell}: C after D: {found:?}");
        let inside = between(&found, c, d, &["A", "B", "H", "I", "F", "G"]);
        assert!(
            inside.is_empty(),
            "{shell}: prompt/right-prompt markers emitted while the command ran: {found:?}"
        );
        let after_d: Vec<usize> = found
            .iter()
            .enumerate()
            .filter(|(i, m)| *i > d && (**m == "A" || **m == "B"))
            .map(|(i, _)| i)
            .collect();
        assert!(
            after_d.len() >= 2,
            "{shell}: the next prompt markers must follow D: {found:?}"
        );
        let a_positions: Vec<usize> = found
            .iter()
            .enumerate()
            .filter(|(_, m)| **m == "A")
            .map(|(i, _)| i)
            .collect();
        let b_positions: Vec<usize> = found
            .iter()
            .enumerate()
            .filter(|(_, m)| **m == "B")
            .map(|(i, _)| i)
            .collect();
        assert!(
            a_positions.iter().all(|a| *a > d) && b_positions.iter().all(|b| *b > d),
            "{shell}: A/B before the command finished: {found:?}"
        );
        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: engine did not exit"
        );
    }
}

#[test]
fn violent_resize_during_a_multiline_command_keeps_continuation_markers() {
    for shell in ["zsh", "bash"] {
        let session = Session::start_with_config_and_env(shell, RIGHT_CONFIG, "P11K_OSC=633");
        let raw_path = session
            .state_home
            .join(format!("raw-violent-multiline-{shell}"));
        session.wait_until(Duration::from_secs(8), wait_for_prompt);
        session.record_output(&raw_path);
        session.send_text("echo 'a");
        session.send_key("Enter");
        let _ = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
            markers(raw, "633").iter().any(|m| m == "F")
        });
        session.resize_burst(&[(40, 24), (100, 24), (55, 24), (90, 24), (60, 24), (100, 24)]);
        let _ = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
            markers(raw, "633").iter().filter(|m| **m == "F").count() >= 2
        });
        session.send_text("b'");
        session.send_key("Enter");
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(10), |raw| {
            let found = markers(raw, "633");
            let Some(done) = position(&found, "D;0") else {
                return false;
            };
            found[done + 1..].iter().any(|marker| marker == "B")
        });
        let raw = std::fs::read_to_string(&raw_path).unwrap_or(raw);
        let found = markers(&raw, "633");
        assert!(
            position(&found, "D;0").is_some(),
            "{shell}: the multiline command did not finish: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| m.starts_with("E;")).count(),
            1,
            "{shell}: one command line: {found:?}"
        );
        assert!(
            found
                .iter()
                .any(|m| m.starts_with("E;") && m.contains("a\\x0ab")),
            "{shell}: multiline command line must be escaped as one E: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "C").count(),
            1,
            "{shell}: {found:?}"
        );
        assert_eq!(
            found.iter().filter(|m| **m == "D;0").count(),
            1,
            "{shell}: {found:?}"
        );
        let f_count = found.iter().filter(|m| **m == "F").count();
        let g_count = found.iter().filter(|m| **m == "G").count();
        assert_eq!(f_count, g_count, "{shell}: unpaired F/G: {found:?}");
        assert!(
            f_count >= 2,
            "{shell}: continuation markers missing: {found:?}"
        );
        let d = position(&found, "D;0").expect("D;0");
        assert!(
            found
                .iter()
                .enumerate()
                .filter(|(_, m)| **m == "A" || **m == "B")
                .all(|(i, _)| i > d),
            "{shell}: A/B before the multiline command finished: {found:?}"
        );
        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: engine did not exit"
        );
    }
}

#[test]
fn bash_compound_subshell_history_and_multiline_commands_report_full_lines() {
    let session = Session::start_with_config_and_env("bash", RIGHT_CONFIG, "P11K_OSC=633");
    let raw_path = session.state_home.join("raw-bash-compound");
    session.wait_until(Duration::from_secs(8), wait_for_prompt);
    session.record_output(&raw_path);
    let mut done = 0usize;
    let commands = [
        "(echo SUB)",
        "echo a && echo b",
        "HISTIGNORE='echo *'",
        "echo hidden",
        "set +o history",
        "echo nohist",
        "set -o history",
        "echo visible",
    ];
    for command in commands {
        session.send(command);
        done += 1;
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
            raw.matches("D;0").count() >= done
        });
        assert!(
            raw.matches("D;0").count() >= done,
            "bash: command did not finish: {command:?}"
        );
    }
    for line in ["for i in 1 2", "do", "echo $i", "done"] {
        session.send_text(line);
        session.send_key("Enter");
        if line != "done" {
            let screen = session.wait_until(Duration::from_secs(8), |screen| screen.contains(line));
            assert!(
                screen.contains(line),
                "bash: continuation line {line:?} did not appear: {screen:?}"
            );
        }
    }
    done += 1;
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;0").count() >= done
            && markers(raw, "633")
                .iter()
                .any(|m| m.as_str() == "P;HasRichCommandDetection=True")
    });
    let raw = std::fs::read_to_string(&raw_path).unwrap_or(raw);
    let found = markers(&raw, "633");
    let e: Vec<&String> = found.iter().filter(|m| m.starts_with("E;")).collect();
    assert_eq!(e.len(), 9, "bash: one E per command: {found:?}");
    assert!(
        e[0].starts_with("E;(echo SUB)"),
        "bash: subshell: {found:?}"
    );
    assert!(
        e[1].starts_with("E;echo a && echo b"),
        "bash: && list: {found:?}"
    );
    assert!(e[2].starts_with("E;HISTIGNORE='echo *'"), "bash: {found:?}");
    assert!(
        e[3].starts_with("E;echo hidden"),
        "bash: a HISTIGNORE command must not reuse the previous history line: {found:?}"
    );
    assert!(e[4].starts_with("E;set +o history"), "bash: {found:?}");
    assert!(
        e[5].starts_with("E;echo nohist"),
        "bash: history-off command: {found:?}"
    );
    assert!(e[6].starts_with("E;set -o history"), "bash: {found:?}");
    assert!(e[7].starts_with("E;echo visible"), "bash: {found:?}");
    assert!(
        e[8].starts_with("E;for i in 1 2") && e[8].contains("do echo $i") && e[8].contains("done"),
        "bash: multiline for must keep its full line: {found:?}"
    );
    assert_eq!(
        found.iter().filter(|m| **m == "C").count(),
        9,
        "bash: one C per command: {found:?}"
    );
    assert_eq!(
        found.iter().filter(|m| **m == "D;0").count(),
        9,
        "bash: one status per command: {found:?}"
    );
    assert!(
        found.iter().any(|m| m == "P;HasRichCommandDetection=True"),
        "bash: rich detection must stay advertised: {found:?}"
    );
    session.send("exit");
    assert!(session.wait_for_exit(Duration::from_secs(10)));
}

#[test]
fn bash_runtime_debug_override_falls_back_without_rich() {
    let session = Session::start_with_config_and_env("bash", RIGHT_CONFIG, "P11K_OSC=633");
    let raw_path = session.state_home.join("raw-bash-override");
    session.wait_until(Duration::from_secs(8), wait_for_prompt);
    session.record_output(&raw_path);
    session.send("true");
    let _ = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;0").count() >= 1
    });
    session.send("trap ':' DEBUG");
    let _ = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;0").count() >= 2
    });
    session.send("false");
    let _ = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;1").count() >= 1
    });
    session.send("echo AFTER-LOST");
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;0").count() >= 3
            && markers(raw, "633")
                .iter()
                .filter(|m| **m == "P;HasRichCommandDetection=False")
                .count()
                >= 2
    });
    let raw = std::fs::read_to_string(&raw_path).unwrap_or(raw);
    let found = markers(&raw, "633");
    let e: Vec<&String> = found.iter().filter(|m| m.starts_with("E;")).collect();
    assert_eq!(
        e.len(),
        2,
        "bash: only true and the trap override should report E: {found:?}"
    );
    assert!(e[0].starts_with("E;true"), "bash: {found:?}");
    assert!(e[1].starts_with("E;trap ':' DEBUG"), "bash: {found:?}");
    assert_eq!(
        found.iter().filter(|m| **m == "C").count(),
        4,
        "bash: fallback commands must still report C from PS0: {found:?}"
    );
    assert_eq!(
        found.iter().filter(|m| **m == "D;1").count(),
        1,
        "bash: {found:?}"
    );
    assert_eq!(
        found.iter().filter(|m| **m == "D;0").count(),
        3,
        "bash: {found:?}"
    );
    assert_eq!(
        found
            .iter()
            .filter(|m| **m == "P;HasRichCommandDetection=True")
            .count(),
        1,
        "bash: rich detection must stop being advertised after losing DEBUG: {found:?}"
    );
    assert!(
        found
            .iter()
            .filter(|m| **m == "P;HasRichCommandDetection=False")
            .count()
            >= 2,
        "bash: the PS0 fallback must tell VS Code to downgrade rich detection: {found:?}"
    );
    session.send("exit");
    assert!(session.wait_for_exit(Duration::from_secs(10)));
}

#[test]
fn fish_multiline_resize_keeps_prompt_markers_paired() {
    let session = Session::start_with_config_and_env("fish", RIGHT_CONFIG, "P11K_OSC=633");
    let raw_path = session.state_home.join("raw-fish-multiline-resize");
    session.wait_until(Duration::from_secs(8), wait_for_prompt);
    session.record_output(&raw_path);
    session.send_text("echo 'a");
    session.send_key("Enter");
    let prompt = session.wait_until(Duration::from_secs(8), |screen| screen.contains("echo 'a"));
    assert!(
        prompt.contains("echo 'a"),
        "fish: continuation did not show: {prompt:?}"
    );
    session.resize_burst(&[(40, 24), (100, 24), (60, 24), (100, 24)]);
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(10), |raw| {
        markers(raw, "633").iter().any(|marker| marker == "B")
    });
    assert!(
        markers(&raw, "633").iter().any(|marker| marker == "B"),
        "fish: the continuation redraw did not emit B: {raw:?}"
    );
    session.send_text("b'");
    session.send_key("Enter");
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(10), |raw| {
        let found = markers(raw, "633");
        let done = found.iter().filter(|m| **m == "D;0").count();
        let started = found.iter().filter(|m| **m == "A").count();
        let ended = found.iter().filter(|m| **m == "B").count();
        done >= 1 && started >= 1 && ended >= 2
    });
    let raw = std::fs::read_to_string(&raw_path).unwrap_or(raw);
    let found = markers(&raw, "633");
    assert_eq!(
        found.iter().filter(|m| m.starts_with("E;")).count(),
        1,
        "fish: one E for the multiline command: {found:?}"
    );
    assert!(
        found
            .iter()
            .any(|m| m.starts_with("E;") && m.contains("a\\x0ab")),
        "fish: multiline command line: {found:?}"
    );
    assert_eq!(
        found.iter().filter(|m| **m == "C").count(),
        1,
        "fish: {found:?}"
    );
    assert_eq!(
        found.iter().filter(|m| **m == "D;0").count(),
        1,
        "fish: {found:?}"
    );
    assert!(
        !found.iter().any(|m| m == "F" || m == "G"),
        "fish has no continuation markers: {found:?}"
    );
    let a = found.iter().filter(|m| **m == "A").count();
    let b = found.iter().filter(|m| **m == "B").count();
    // The continuation redraw emits B only (engine A is ignored while Running), so B moves the
    // command start/decoration to the continuation line; A after D starts the next prompt.
    assert_eq!(a, 1, "fish: only the next prompt should emit A: {found:?}");
    assert!(b >= 2, "fish: each continuation redraw emits B: {found:?}");
    assert_eq!(
        found.iter().filter(|m| **m == "H").count(),
        found.iter().filter(|m| **m == "I").count(),
        "fish: unpaired H/I: {found:?}"
    );
    session.send("exit");
    assert!(session.wait_for_exit(Duration::from_secs(10)));
}

#[test]
fn bash_subshell_compounds_report_once() {
    let session = Session::start_with_config_and_env("bash", RIGHT_CONFIG, "P11K_OSC=633");
    let raw_path = session.state_home.join("raw-bash-subshell-compounds");
    session.wait_until(Duration::from_secs(8), wait_for_prompt);
    session.record_output(&raw_path);
    let commands = [
        "(echo a); echo b",
        "(echo a) && echo b",
        "(echo a) | cat",
        "(echo a); (echo b)",
    ];
    for (index, command) in commands.iter().enumerate() {
        session.send(command);
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
            raw.matches("D;0").count() > index
        });
        assert!(
            raw.matches("D;0").count() > index,
            "bash: command did not finish: {command:?}"
        );
    }
    let raw = std::fs::read_to_string(&raw_path).unwrap_or_default();
    let found = markers(&raw, "633");
    let e: Vec<&String> = found.iter().filter(|m| m.starts_with("E;")).collect();
    assert_eq!(e.len(), 4, "bash: each compound reports one E: {found:?}");
    assert!(
        e[0].starts_with("E;(echo a)\\x3b echo b"),
        "bash: (a); b: {found:?}"
    );
    assert!(
        e[1].starts_with("E;(echo a) && echo b"),
        "bash: (a) && b: {found:?}"
    );
    assert!(
        e[2].starts_with("E;(echo a) | cat"),
        "bash: (a) | cat: {found:?}"
    );
    assert!(
        e[3].starts_with("E;(echo a)\\x3b (echo b)"),
        "bash: two subshells: {found:?}"
    );
    assert_eq!(
        found.iter().filter(|m| **m == "C").count(),
        4,
        "bash: one C per compound: {found:?}"
    );
    assert_eq!(
        found.iter().filter(|m| **m == "D;0").count(),
        4,
        "bash: one status per compound: {found:?}"
    );
    session.send("exit");
    assert!(session.wait_for_exit(Duration::from_secs(10)));
}

#[test]
fn bash_history_time_format_stays_out_of_e() {
    let session = Session::start_with_config_and_env("bash", RIGHT_CONFIG, "P11K_OSC=633");
    let raw_path = session.state_home.join("raw-bash-histtime");
    session.wait_until(Duration::from_secs(8), wait_for_prompt);
    session.record_output(&raw_path);
    session.send("HISTTIMEFORMAT='%F %T '");
    let _ = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;0").count() >= 1
    });
    session.send("echo hello && echo bye");
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;0").count() >= 2
    });
    let raw = std::fs::read_to_string(&raw_path).unwrap_or(raw);
    let found = markers(&raw, "633");
    let e: Vec<&String> = found.iter().filter(|m| m.starts_with("E;")).collect();
    assert_eq!(e.len(), 2, "bash: one E per command: {found:?}");
    assert_eq!(
        e[1], "E;echo hello && echo bye;",
        "bash: HISTTIMEFORMAT must not leak into the command line: {found:?}"
    );
    session.send("exit");
    assert!(session.wait_for_exit(Duration::from_secs(10)));
}

#[test]
fn bash_with_user_debug_trap_at_init_keeps_the_ps0_fallback() {
    // A real trap in the user rc must be seen through the sourced prompt.rc; without functrace the
    // probe's command substitution would not inherit it and p11k would overwrite the user trap.
    let session =
        Session::start_with_config_env_rc("bash", RIGHT_CONFIG, "P11K_OSC=633", "trap ':' DEBUG\n");
    let raw_path = session.state_home.join("raw-bash-user-debug-init");
    session.wait_until(Duration::from_secs(8), wait_for_prompt);
    session.record_output(&raw_path);
    session.send("false");
    let _ = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;1").count() >= 1
    });
    session.send("echo AFTER-USER-DEBUG");
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;0").count() >= 1
            && markers(raw, "633")
                .iter()
                .any(|m| m.as_str() == "P;HasRichCommandDetection=False")
    });
    let raw = std::fs::read_to_string(&raw_path).unwrap_or(raw);
    let found = markers(&raw, "633");
    assert!(
        !found.iter().any(|m| m.starts_with("E;")),
        "bash: a user DEBUG trap must keep the PS0 fallback without E: {found:?}"
    );
    assert!(
        !found.iter().any(|m| m == "P;HasRichCommandDetection=True"),
        "bash: a user DEBUG trap must not be reported as rich: {found:?}"
    );
    assert!(
        found.iter().any(|m| m == "P;HasRichCommandDetection=False"),
        "bash: the fallback must report HasRich=False: {found:?}"
    );
    assert_eq!(
        found.iter().filter(|m| **m == "C").count(),
        2,
        "bash: PS0 must still report C for both commands: {found:?}"
    );
    assert!(found.iter().any(|m| m == "D;1"), "bash: {found:?}");
    assert!(found.iter().any(|m| m == "D;0"), "bash: {found:?}");
    session.send("exit");
    assert!(session.wait_for_exit(Duration::from_secs(10)));
}
