mod common;

use std::time::{Duration, Instant};

use common::*;

const CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "TOP-MARK" }], [{ text = "BOTTOM-MARK" }]]
right = [[{ text = "RIGHT-MARK" }]]
prompt-add-newline = 1
show-ruler = true

[layout.input]
left = [[{ text = "IN>" }]]
right = [[{ text = "RP" }]]
"#;

const SHELLS: [&str; 4] = ["zsh", "bash", "fish", "pwsh"];

fn header_width(screen: &str) -> Option<usize> {
    screen
        .lines()
        .rev()
        .find(|line| line.contains("TOP-MARK") && line.contains("RIGHT-MARK"))
        .map(|line| line.chars().count())
}

fn header_count(screen: &str) -> usize {
    screen
        .lines()
        .filter(|line| line.contains("TOP-MARK") && line.contains("RIGHT-MARK"))
        .count()
}

fn latest_header_row(lines: &[&str]) -> Option<usize> {
    lines
        .iter()
        .rposition(|line| line.contains("TOP-MARK") && line.contains("RIGHT-MARK"))
}

/// A header that includes the blank row from `prompt-add-newline`, the ruler, the top row and
/// the bottom row. A short terminal clips the blank row; growing back must restore it through a
/// fresh ack, not leave the clipped header on screen.
fn full_header(screen: &str) -> bool {
    let lines: Vec<&str> = screen.lines().collect();
    let Some(header) = latest_header_row(&lines) else {
        return false;
    };
    header >= 2 && lines[header - 1].contains('─') && lines[header - 2].trim().is_empty()
}

fn latest_input_row(lines: &[&str]) -> Option<usize> {
    lines
        .iter()
        .rposition(|line| line.contains("IN>") && line.contains("echo typed-buffer"))
}

fn assert_single_header(shell: &str, stage: &str, screen: &str) {
    assert_eq!(
        screen.matches("TOP-MARK").count(),
        1,
        "{shell}: {stage} left a stray TOP-MARK; screen: {screen:?}"
    );
    assert_eq!(
        screen.matches("BOTTOM-MARK").count(),
        1,
        "{shell}: {stage} left a stray BOTTOM-MARK; screen: {screen:?}"
    );
    assert_eq!(
        screen.matches("RIGHT-MARK").count(),
        1,
        "{shell}: {stage} left a stray RIGHT-MARK; screen: {screen:?}"
    );
    assert_eq!(
        screen.lines().filter(|line| line.contains('─')).count(),
        1,
        "{shell}: {stage} left a stray ruler; screen: {screen:?}"
    );
}

fn single_header(screen: &str) -> bool {
    header_count(screen) == 1
        && screen.matches("TOP-MARK").count() == 1
        && screen.matches("BOTTOM-MARK").count() == 1
        && screen.matches("RIGHT-MARK").count() == 1
        && screen.lines().filter(|line| line.contains('─')).count() == 1
}

/// Submit the typed buffer, wait for its output and the next prompt, then exit. Cleanup must
/// not send `exit` right after `cancel_line`: Ctrl-C takes a round trip through the shell, and
/// the first `exit` byte can join the old buffer while the rest reaches the new prompt.
fn submit_and_exit(session: &Session, shell: &str, output: &str) {
    session.send_key("Enter");
    let seen = session.wait_until(Duration::from_secs(10), |screen| {
        let lines: Vec<&str> = screen.lines().collect();
        let Some(output_row) = lines.iter().rposition(|line| line.contains(output)) else {
            return false;
        };
        let Some(input_row) = lines.iter().rposition(|line| line.contains("IN>")) else {
            return false;
        };
        output_row < input_row && !lines[input_row].contains("echo")
    });
    let lines: Vec<&str> = seen.lines().collect();
    let output_row = lines.iter().rposition(|line| line.contains(output));
    let input_row = lines.iter().rposition(|line| line.contains("IN>"));
    assert!(
        matches!((output_row, input_row), (Some(out), Some(input)) if out < input),
        "{shell}: the typed buffer did not run and return to a prompt; screen: {seen:?}"
    );
    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(30)),
        "{shell}: the engine did not exit; screen: {:?}",
        session.screen()
    );
}

/// Poll the pane including scrollback until the predicate holds, or the timeout expires.
fn wait_until_history(
    session: &Session,
    timeout: Duration,
    predicate: impl Fn(&str) -> bool,
) -> String {
    let start = Instant::now();
    loop {
        let current = session.screen_with_history();
        if predicate(&current) || start.elapsed() >= timeout {
            return current;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Whether the history contains the last output marker followed by the next prompt.
fn output_then_prompt(history: &str) -> bool {
    let mut saw_output = false;
    for line in history.lines() {
        if line.contains("OUT-8") {
            saw_output = true;
        } else if saw_output && line.contains("IN>") {
            return true;
        }
    }
    false
}

/// Run a command with output in a short terminal and grow the terminal. The prompt printed after
/// that command starts in the short terminal and reserves a clipped header height. The protocol's
/// known limit says bash, zsh and fish keep the clipped layout, or restored old rows, until the
/// next prompt when such a terminal grows; only command output and a prompt are guaranteed, so
/// those are what this test checks.
fn output_survives_short_grow(shell: &str, start: (u16, u16), short: (u16, u16), grow: (u16, u16)) {
    // Markers are not emitted without a protocol selection; enable OSC 133 so the grow redraw
    // can be waited for through parsed prompt markers.
    let session =
        Session::start_with_config_env_and_size(shell, CONFIG, "P11K_OSC=133", start.0, start.1);
    let raw_path = session
        .state_home
        .join(format!("raw-short-grow-{shell}-{}-{}", start.0, grow.1));
    let seen = session.wait_until(Duration::from_secs(10), |screen| {
        header_width(screen).is_some() && screen.contains("IN>")
    });
    let initial = header_width(&seen)
        .unwrap_or_else(|| panic!("{shell}: the initial header did not render; screen: {seen:?}"));
    let side_margin = usize::from(start.0) - initial;
    session.record_output(&raw_path);

    if (start.0, start.1) != short {
        session.resize(short.0, short.1);
        let seen = session.wait_until(Duration::from_secs(10), |screen| {
            header_width(screen) == Some(usize::from(short.0) - side_margin)
                && screen.contains("IN>")
        });
        assert_eq!(
            header_width(&seen),
            Some(usize::from(short.0) - side_margin),
            "{shell}: the header was not repainted at the short width; screen: {seen:?}"
        );
    }

    session.send("printf 'OUT-%s\\n' 1 2 3 4 5 6 7 8");
    let history = wait_until_history(&session, Duration::from_secs(10), output_then_prompt);
    assert!(
        output_then_prompt(&history),
        "{shell}: the command output did not appear before the next prompt; history: {history:?}"
    );
    // Resize once the next prompt has been painted, so the terminal grows at a settled prompt
    // rather than while the output is still being written.
    let seen = session.wait_until(Duration::from_secs(10), |screen| {
        screen.contains("IN>") && single_header(screen)
    });
    assert!(
        seen.contains("IN>") && single_header(&seen),
        "{shell}: the next prompt did not settle; screen: {seen:?}"
    );

    let b_before = std::fs::read_to_string(&raw_path)
        .map(|raw| {
            osc_payloads(&raw, "133")
                .iter()
                .filter(|marker| *marker == "B")
                .count()
        })
        .unwrap_or(0);
    session.resize(grow.0, grow.1);
    // Wait for the pane to actually have the grown number of rows before sending input, so
    // `exit` cannot race the resize repaint on a slow machine.
    let seen = session.wait_until(Duration::from_secs(10), |screen| {
        screen.contains("OUT-1")
            && screen.contains("IN>")
            && screen.lines().count() >= usize::from(grow.1)
    });
    assert!(
        seen.contains("OUT-1")
            && seen.contains("IN>")
            && seen.lines().count() >= usize::from(grow.1),
        "{shell}: the prompt or command output vanished after growing; screen: {seen:?}"
    );
    let history = session.screen_with_history();
    for index in 1..=8 {
        assert!(
            history.contains(&format!("OUT-{index}")),
            "{shell}: output line OUT-{index} vanished after growing from a short terminal; history: {history:?}"
        );
    }

    // pwsh redraws its prompt and emits fresh prompt markers after a grow; wait for them so
    // `exit` cannot race PSReadLine's resize redraw on a loaded machine.
    if shell == "pwsh" {
        let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(10), |raw| {
            osc_payloads(raw, "133")
                .iter()
                .filter(|marker| *marker == "B")
                .count()
                > b_before
        });
        assert!(
            osc_payloads(&raw, "133")
                .iter()
                .filter(|marker| *marker == "B")
                .count()
                > b_before,
            "{shell}: the grow redraw did not emit a new prompt marker: {raw:?}"
        );
    }
    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(30)),
        "{shell}: the engine did not exit; screen: {:?}",
        session.screen()
    );
}

/// A resize repaints the header in place at the new width and leaves the typed buffer on the
/// input row. pwsh has no resize event, so this also covers its F12/InvokePrompt redraw path: the
/// test never sends a key itself, and repeated width changes must not leave extra headers behind.
#[test]
fn resize_repaints_the_header_and_keeps_the_typed_buffer() {
    for shell in SHELLS {
        let session = Session::start_with_config_and_size(shell, CONFIG, 100, 24);

        let seen = session.wait_until(Duration::from_secs(10), |screen| {
            header_width(screen).is_some() && screen.contains("IN>")
        });
        let initial = header_width(&seen).unwrap_or_else(|| {
            panic!("{shell}: the initial header did not render; screen: {seen:?}")
        });
        let side_margin = 100 - initial;

        session.send_text("echo typed-buffer");
        let seen = session.wait_until(Duration::from_secs(5), |screen| {
            screen.contains("echo typed-buffer")
        });
        assert!(
            seen.contains("echo typed-buffer"),
            "{shell}: the buffer did not appear; screen: {seen:?}"
        );

        session.resize(60, 24);
        let seen = session.wait_until(Duration::from_secs(10), |screen| {
            header_width(screen) == Some(60 - side_margin)
                && single_header(screen)
                && screen.contains("echo typed-buffer")
        });
        assert_eq!(
            header_width(&seen),
            Some(60 - side_margin),
            "{shell}: the narrow header was not repainted; screen: {seen:?}"
        );
        assert_eq!(
            header_count(&seen),
            1,
            "{shell}: the narrow resize left extra headers; screen: {seen:?}"
        );
        assert_single_header(shell, "narrow resize", &seen);
        let lines: Vec<&str> = seen.lines().collect();
        let header = latest_header_row(&lines).expect("a header row");
        let input = latest_input_row(&lines).expect("the input row with the buffer");
        assert!(
            header < input,
            "{shell}: the header is not above the input row; screen: {seen:?}"
        );

        // Increasing the width step by step must repaint in place. A pwsh prompt that reprints
        // its leading blank rows on every redraw would leave one header per step here.
        for cols in [70u16, 80, 90, 100] {
            let expected = usize::from(cols) - side_margin;
            session.resize(cols, 24);
            let seen = session.wait_until(Duration::from_secs(10), |screen| {
                header_width(screen) == Some(expected)
                    && single_header(screen)
                    && screen.contains("echo typed-buffer")
            });
            assert_eq!(
                header_width(&seen),
                Some(expected),
                "{shell}: the {cols}-column header was not repainted; screen: {seen:?}"
            );
            assert_eq!(
                header_count(&seen),
                1,
                "{shell}: growing to {cols} columns left extra headers; screen: {seen:?}"
            );
            assert_single_header(shell, &format!("resize to {cols} columns"), &seen);
        }

        // Shrinking below the declared header height clips the header. The shell has already
        // reserved the old rows, so the engine paints the shorter header in place; growing back
        // stays within the same reservation.
        session.resize(100, 4);
        let seen = session.wait_until(Duration::from_secs(10), |screen| {
            header_width(screen) == Some(100 - side_margin)
                && single_header(screen)
                && screen.contains("echo typed-buffer")
        });
        let lines: Vec<&str> = seen.lines().collect();
        assert_single_header(shell, "short terminal", &seen);
        let header = latest_header_row(&lines).expect("the short header row");
        let input = latest_input_row(&lines).expect("the short input row");
        assert!(
            header < input,
            "{shell}: the short header is not above the input row; screen: {seen:?}"
        );
        assert!(
            lines[header].contains("TOP-MARK") && lines[header].contains("RIGHT-MARK"),
            "{shell}: the short header row lost its content; screen: {seen:?}"
        );

        session.resize(100, 24);
        let seen = session.wait_until(Duration::from_secs(10), |screen| {
            header_width(screen) == Some(100 - side_margin)
                && single_header(screen)
                && screen.contains("echo typed-buffer")
        });
        assert_eq!(
            header_width(&seen),
            Some(100 - side_margin),
            "{shell}: the header did not recover after growing back; screen: {seen:?}"
        );
        assert_single_header(shell, "grow back", &seen);

        submit_and_exit(&session, shell, "typed-buffer");
    }
}

/// A tmux pane with `TERM=xterm-kitty` is still a reflowing terminal: tmux consumes the OSC 133
/// markers and reflows the prompt itself. The common repaint path must remove the reflowed rows
/// and leave one header; it must not depend on the terminal name.
#[test]
fn a_reflowing_terminal_inside_tmux_keeps_one_header() {
    let session = Session::start_with_term_with_config("fish", "xterm-kitty", CONFIG);
    let seen = session.wait_until(Duration::from_secs(10), |screen| {
        header_width(screen).is_some() && screen.contains("IN>")
    });
    let initial = header_width(&seen)
        .unwrap_or_else(|| panic!("the initial header did not render; screen: {seen:?}"));
    let side_margin = usize::from(default_size().0) - initial;

    session.send_text("echo typed-buffer");
    let seen = session.wait_until(Duration::from_secs(5), |screen| {
        screen.contains("echo typed-buffer")
    });
    assert!(
        seen.contains("echo typed-buffer"),
        "the buffer did not appear; screen: {seen:?}"
    );

    session.resize(60, 24);
    let seen = session.wait_until(Duration::from_secs(10), |screen| {
        header_width(screen) == Some(60 - side_margin)
            && single_header(screen)
            && screen.contains("echo typed-buffer")
    });
    assert_eq!(
        header_width(&seen),
        Some(60 - side_margin),
        "the narrow header was not repainted; screen: {seen:?}"
    );
    assert_single_header("fish", "tmux with xterm-kitty", &seen);

    submit_and_exit(&session, "fish", "typed-buffer");
}

/// Shrinking below the header height and growing back to the original wider width must leave a
/// complete header. bash, fish and pwsh can leave old clipped rows above it in a terminal that
/// restores scrollback rows when its height grows; see the known limit in
/// docs/design/protocol.md, so only zsh is asserted to have a single header after the restore.
#[test]
fn short_terminal_grow_keeps_the_header() {
    for shell in SHELLS {
        let session = Session::start_with_config_and_size(shell, CONFIG, 100, 24);
        let seen = session.wait_until(Duration::from_secs(10), |screen| {
            header_width(screen).is_some() && screen.contains("IN>")
        });
        let initial = header_width(&seen).unwrap_or_else(|| {
            panic!("{shell}: the initial header did not render; screen: {seen:?}")
        });
        let side_margin = 100 - initial;

        session.send_text("echo typed-buffer");
        let seen = session.wait_until(Duration::from_secs(5), |screen| {
            screen.contains("echo typed-buffer")
        });
        assert!(
            seen.contains("echo typed-buffer"),
            "{shell}: the buffer did not appear; screen: {seen:?}"
        );

        session.resize(60, 4);
        let seen = session.wait_until(Duration::from_secs(10), |screen| {
            header_width(screen) == Some(60 - side_margin)
                && single_header(screen)
                && screen.contains("echo typed-buffer")
        });
        assert_single_header(shell, "short narrow terminal", &seen);
        assert!(
            seen.contains("echo typed-buffer"),
            "{shell}: the short terminal lost the buffer; screen: {seen:?}"
        );

        session.resize(100, 24);
        let seen = session.wait_until(Duration::from_secs(10), |screen| {
            header_width(screen) == Some(100 - side_margin)
                && screen.contains("echo typed-buffer")
                && full_header(screen)
        });
        assert_eq!(
            header_width(&seen),
            Some(100 - side_margin),
            "{shell}: the header did not recover after growing back; screen: {seen:?}"
        );
        assert!(
            full_header(&seen),
            "{shell}: the restored header kept the clipped short-terminal shape; screen: {seen:?}"
        );
        assert!(
            seen.contains("echo typed-buffer"),
            "{shell}: growing back lost the buffer; screen: {seen:?}"
        );
        let lines: Vec<&str> = seen.lines().collect();
        let header = latest_header_row(&lines).expect("the restored header row");
        let input = latest_input_row(&lines).expect("the restored input row");
        assert!(
            header < input,
            "{shell}: the restored header is not above the input row; screen: {seen:?}"
        );
        assert!(
            lines[header].contains("TOP-MARK") && lines[header].contains("RIGHT-MARK"),
            "{shell}: the restored header row lost its content; screen: {seen:?}"
        );
        if shell == "zsh" {
            assert_single_header(shell, "grown back from a short terminal", &seen);
        }

        submit_and_exit(&session, shell, "typed-buffer");
    }
}

/// Growing a terminal after its prompt was created in a clipped header must preserve command
/// output above the prompt. This covers both a prompt created at the short size and a prompt
/// shrunk before the command runs; pwsh has to print the extra leading rows the taller terminal
/// needs so its new header does not cover the last output line.
#[test]
fn short_terminal_grow_keeps_command_output() {
    for shell in SHELLS {
        // Started in the short terminal: the header cannot grow without a new prompt request.
        output_survives_short_grow(shell, (60, 4), (60, 4), (60, 24));
        // Started tall, so the full header height is already reserved.
        output_survives_short_grow(shell, (100, 24), (60, 4), (60, 24));
    }
}

/// A resize burst must not clear command output that already sits above the header, and a
/// pending prompt rendered for an intermediate size must be re-rendered at the final width.
#[test]
fn rapid_resize_keeps_existing_output() {
    for shell in SHELLS {
        // Start narrower than the final width so the wait below proves the resize was actually
        // repainted, not just the old screen still being on display.
        let session = Session::start_with_config_and_size(shell, CONFIG, 80, 24);
        let seen = session.wait_until(Duration::from_secs(10), |screen| {
            header_width(screen).is_some() && screen.contains("IN>")
        });
        let initial = header_width(&seen).unwrap_or_else(|| {
            panic!("{shell}: the initial header did not render; screen: {seen:?}")
        });
        let side_margin = 80 - initial;

        session.send("echo RAPID-OUTPUT");
        let seen = session.wait_until(Duration::from_secs(10), |screen| {
            let lines: Vec<&str> = screen.lines().collect();
            let Some(output) = lines.iter().rposition(|line| line.trim() == "RAPID-OUTPUT") else {
                return false;
            };
            lines[output + 1..].iter().any(|line| line.contains("IN>"))
        });
        assert!(
            seen.lines().any(|line| line.trim() == "RAPID-OUTPUT"),
            "{shell}: the command output did not appear; screen: {seen:?}"
        );
        session.send_text("echo buffer");
        session.wait_until(Duration::from_secs(5), |screen| {
            screen.contains("echo buffer")
        });

        session.resize_burst(&[(40, 24), (100, 24)]);
        let seen = session.wait_until(Duration::from_secs(10), |screen| {
            header_width(screen) == Some(100 - side_margin) && screen.contains("echo buffer")
        });
        assert_eq!(
            header_width(&seen),
            Some(100 - side_margin),
            "{shell}: the rapid resize did not settle at the final width; screen: {seen:?}"
        );
        let history = session.screen_with_history();
        assert!(
            history.matches("RAPID-OUTPUT").count() >= 2,
            "{shell}: the command echo or output vanished from history; history: {history:?}"
        );
        // Two prompts ran: the startup prompt and the prompt after the command. A third header
        // means a whole old header survived the resize; a mismatched BOTTOM, RIGHT or ruler means
        // only some of its reflowed rows did.
        let headers = history.matches("TOP-MARK").count();
        assert_eq!(
            headers, 2,
            "{shell}: the resize burst left extra or missing headers in history; history: {history:?}"
        );
        assert_eq!(
            history.matches("BOTTOM-MARK").count(),
            headers,
            "{shell}: a stray BOTTOM-MARK survived; history: {history:?}"
        );
        assert_eq!(
            history.matches("RIGHT-MARK").count(),
            headers,
            "{shell}: a stray RIGHT-MARK survived; history: {history:?}"
        );
        assert_eq!(
            history.lines().filter(|line| line.contains('─')).count(),
            headers,
            "{shell}: a stray ruler survived; history: {history:?}"
        );

        submit_and_exit(&session, shell, "buffer");
    }
}
