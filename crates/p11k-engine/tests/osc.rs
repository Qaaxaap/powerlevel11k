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
    let prefix = format!("\x1b]{proto};");
    let bytes = raw.as_bytes();
    let prefix = prefix.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index + prefix.len() <= bytes.len() {
        if &bytes[index..index + prefix.len()] == prefix {
            let start = index + prefix.len();
            let mut end = start;
            while end < bytes.len()
                && bytes[end] != 0x07
                && !(bytes[end] == 0x1b && bytes.get(end + 1) == Some(&b'\\'))
            {
                end += 1;
            }
            if end < bytes.len() {
                out.push(String::from_utf8_lossy(&bytes[start..end]).into_owned());
                index = end + 1;
                continue;
            }
        }
        index += 1;
    }
    out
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
fn run_commands(session: &Session) -> String {
    let state_home = &session.state_home;
    let raw_path = state_home.join("raw-osc");
    let _ = std::fs::remove_file(&raw_path);
    session.wait_until(Duration::from_secs(8), |screen| {
        screen.contains("TOP-MARK") && screen.contains("IN>")
    });
    session.record_output(&raw_path);
    std::thread::sleep(Duration::from_millis(100));
    session.send("false");
    session.wait_until(Duration::from_secs(8), |screen| {
        screen
            .lines()
            .filter(|line| line.contains("TOP-MARK"))
            .count()
            >= 2
    });
    session.send("echo 'a;b\\c'");
    let screen = session.wait_until(Duration::from_secs(8), |screen| screen.contains("a;b\\c"));
    assert!(
        screen.contains("a;b\\c"),
        "the second command did not run: {screen:?}"
    );
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;0").count() >= 1 && raw.matches("D;1").count() >= 1
    });
    std::thread::sleep(Duration::from_millis(150));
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
        let raw = run_commands(&session);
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
        let raw = run_commands(&session);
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
    let raw = run_commands(&session);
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
        std::thread::sleep(Duration::from_millis(100));
        session.send("false");
        let screen =
            session.wait_until(Duration::from_secs(8), |screen| screen.contains("❯ false"));
        assert!(
            screen.contains("❯ false"),
            "{shell}: the prompt did not fold: {screen:?}"
        );
        let raw = session
            .wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| raw.contains("D;1"));
        // Let the next normal prompt's A/B markers reach the recording file.
        std::thread::sleep(Duration::from_millis(300));
        let raw = std::fs::read_to_string(&raw_path).unwrap_or(raw);
        let found = markers(&raw, "633");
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
        std::thread::sleep(Duration::from_millis(100));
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
    std::thread::sleep(Duration::from_millis(100));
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
    std::thread::sleep(Duration::from_millis(100));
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
    std::thread::sleep(Duration::from_millis(100));
    session.send("sh -c 'exit 7'");
    let _ = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;1").count() >= 1
    });
    session.send("Get-Item /definitely-not-there");
    let _ = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;1").count() >= 2
    });
    session.send("true");
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| {
        raw.matches("D;0").count() >= 1
    });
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
    std::thread::sleep(Duration::from_millis(100));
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
        std::thread::sleep(Duration::from_millis(100));
        session.send_text("echo 'a");
        session.send_key("Enter");
        std::thread::sleep(Duration::from_millis(200));
        session.send_text("b'");
        session.send_key("Enter");
        let raw = session
            .wait_for_raw_output(&raw_path, Duration::from_secs(8), |raw| raw.contains("D;0"));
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
    std::thread::sleep(Duration::from_millis(100));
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
        std::thread::sleep(Duration::from_millis(100));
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
    session.wait_until(Duration::from_secs(8), |screen| screen.contains("❯ "));
    session.record_output(&raw_path);
    std::thread::sleep(Duration::from_millis(100));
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
