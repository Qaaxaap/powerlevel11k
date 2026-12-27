//! In-place header refreshes while the editable input extends over multiple rows. The engine
//! tracks the terminal geometry, so the repaint starts at the header top and restores the cursor
//! even when it is below the first input row.

#![cfg(feature = "test-segments")]

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::*;

const ASYNC_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "H>" }, { segment = "__test_async" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "IN>" }]]
right = []

[segments.__test_async.behavior]
delay-ms = 0
text = "ASYNC"
loading = "LOADING"
"#;

fn header(screen: &str) -> Option<&str> {
    screen
        .lines()
        .find(|line| line.trim_start().starts_with("H>"))
}

fn header_count(screen: &str) -> usize {
    screen.lines().filter(|line| line.contains("H>")).count()
}

fn count(screen: &str, character: char) -> usize {
    screen.chars().filter(|&c| c == character).count()
}

fn utf8_locale() -> &'static str {
    if cfg!(target_os = "macos") {
        "LANG='en_US.UTF-8' LC_ALL='en_US.UTF-8'"
    } else {
        "LANG='C.UTF-8' LC_ALL='C.UTF-8'"
    }
}

fn start_gated(
    shell: &str,
    config: &str,
    cols: u16,
    rows: u16,
) -> (Session, tempfile::TempDir, PathBuf) {
    start_gated_with_env(shell, config, cols, rows, "")
}

fn start_gated_with_env(
    shell: &str,
    config: &str,
    cols: u16,
    rows: u16,
    extra_env: &str,
) -> (Session, tempfile::TempDir, PathBuf) {
    let gate_dir = tempfile::tempdir().expect("gate tempdir");
    let gate = gate_dir.path().join("gate");
    let env = format!(
        "P11K_TEST_ASYNC_GATE='{}' {extra_env} {}",
        gate.display(),
        utf8_locale()
    );
    let session = Session::start_with_config_env_and_size(shell, config, &env, cols, rows);
    (session, gate_dir, gate)
}

fn wait_for_loading(session: &Session, needle: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header(screen).is_some_and(|line| line.contains("LOADING")) && screen.contains(needle)
    });
    assert!(
        header(&screen).is_some_and(|line| line.contains("LOADING")),
        "the loading header did not appear; screen: {screen:?}"
    );
    screen
}

fn wait_for_z(session: &Session, expected: usize) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        count(screen, 'Z') == expected
    });
    assert_eq!(
        count(&screen, 'Z'),
        expected,
        "the input did not render all Z characters; screen: {screen:?}"
    );
    screen
}

fn release(gate: &std::path::Path) {
    std::fs::write(gate, "go").expect("release async gate");
}

fn wait_for_async_header(session: &Session, expected_z: usize, context: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_count(screen) == 1
            && count(screen, 'Z') == expected_z
            && header(screen).is_some_and(|line| line.contains("ASYNC"))
    });
    assert_eq!(
        count(&screen, 'Z'),
        expected_z,
        "{context}: the typed input was changed; screen: {screen:?}"
    );
    assert_eq!(
        header_count(&screen),
        1,
        "{context}: the header was duplicated; screen: {screen:?}"
    );
    assert!(
        header(&screen).is_some_and(|line| line.contains("ASYNC")),
        "{context}: the wrapped input did not receive the async header; screen: {screen:?}"
    );
    screen
}

/// Wrapped input keeps the async header refresh safe: the repaint moves up over the input rows,
/// so the header updates and the typed buffer stays intact.
#[test]
fn wrapped_input_updates_the_async_header_without_touching_the_input() {
    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let (session, _gate_dir, gate) = start_gated(shell, ASYNC_CONFIG, 80, 12);
        wait_for_loading(&session, "IN>");
        session.send_text(&"Z".repeat(100));
        wait_for_z(&session, 100);
        release(&gate);
        wait_for_async_header(&session, 100, shell);
    }
}

/// Input that fills a row exactly stays on that row under the terminal's pending wrap. Both the
/// exact fill and the wrapped row below it repaint from the true header top.
#[test]
fn exact_fill_updates_the_async_header_without_touching_the_input() {
    for shell in ["zsh", "pwsh"] {
        for n in [74, 75] {
            let (session, _gate_dir, gate) = start_gated(shell, ASYNC_CONFIG, 80, 12);
            wait_for_loading(&session, "IN>");
            session.send_text(&"Z".repeat(n));
            wait_for_z(&session, n);
            release(&gate);
            wait_for_async_header(&session, n, &format!("{shell} {n} Z"));
        }
    }
}

/// A resize can reflow the header into extra rows. The redraw removes those rows and later
/// in-place refreshes use the post-removal prompt row, so the input and history stay intact.
#[test]
fn wrapped_resize_updates_the_async_header_safely() {
    let fill = "F".repeat(60);
    let config = format!(
        r#"
version = 1

[layout]
left = [[{{ text = "H>" }}, {{ segment = "__test_async" }}], [{{ text = "{fill}" }}]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{{ text = "IN>" }}]]
right = []

[segments.__test_async.behavior]
delay-ms = 0
text = "ASYNC"
loading = "LOADING"
"#
    );
    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let (session, _gate_dir, gate) = start_gated(shell, &config, 80, 12);
        wait_for_loading(&session, "IN>");
        session.send_text(&"Z".repeat(100));
        wait_for_z(&session, 100);
        session.resize(40, 12);
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            count(screen, 'Z') == 100
                && header_count(screen) == 1
                && header(screen).is_some_and(|line| line.contains("LOADING"))
        });
        assert_eq!(
            count(&screen, 'Z'),
            100,
            "{shell}: the resize redraw changed the wrapped input; {screen:?}"
        );
        assert_eq!(
            header_count(&screen),
            1,
            "{shell}: the resize redraw left an extra header; {screen:?}"
        );
        release(&gate);
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            header_count(screen) == 1
                && count(screen, 'Z') == 100
                && header(screen).is_some_and(|line| line.contains("ASYNC"))
        });
        assert_eq!(
            count(&screen, 'Z'),
            100,
            "{shell}: the refresh after resize changed the wrapped input; {screen:?}"
        );
        assert_eq!(
            header_count(&screen),
            1,
            "{shell}: the refresh after resize left an extra header; {screen:?}"
        );
    }
}

/// pwsh F12 redraws the prompt without submitting. With wrapped input it must redraw from the
/// first input row so the old header is replaced instead of left above a second one.
#[test]
fn pwsh_f12_redraws_wrapped_input_from_the_first_row() {
    let (session, _gate_dir, gate) = start_gated("pwsh", ASYNC_CONFIG, 80, 12);
    wait_for_loading(&session, "IN>");
    session.send_text(&"Z".repeat(100));
    wait_for_z(&session, 100);
    session.send_key("F12");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        count(screen, 'Z') == 100
            && header_count(screen) == 1
            && header(screen).is_some_and(|line| line.contains("LOADING"))
    });
    assert_eq!(
        count(&screen, 'Z'),
        100,
        "F12 changed the wrapped input; {screen:?}"
    );
    assert_eq!(
        header_count(&screen),
        1,
        "F12 left an extra header; {screen:?}"
    );
    assert!(
        screen.contains(" IN> "),
        "F12 lost the input prompt; {screen:?}"
    );
    release(&gate);
    wait_for_async_header(&session, 100, "pwsh F12");
}

/// A left prompt longer than the terminal wraps the prompt itself. The repaint still starts at
/// the header top and leaves the wrapped prompt intact.
#[test]
fn a_wrapped_left_prompt_updates_the_async_header_safely() {
    let prompt = "X".repeat(70);
    let config = format!(
        r#"
version = 1

[layout]
left = [[{{ text = "H>" }}, {{ segment = "__test_async" }}]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{{ text = "{prompt}" }}]]
right = []

[segments.__test_async.behavior]
delay-ms = 0
text = "ASYNC"
loading = "LOADING"
"#
    );
    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let (session, _gate_dir, gate) = start_gated(shell, &config, 60, 12);
        let screen = wait_for_loading(&session, "X");
        let prompt_chars = count(&screen, 'X');
        assert!(
            prompt_chars > 0,
            "{shell}: the wrapped prompt was not visible; {screen:?}"
        );
        assert_eq!(
            header_count(&screen),
            1,
            "{shell}: initial header was duplicated; {screen:?}"
        );
        release(&gate);
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            header_count(screen) == 1
                && count(screen, 'X') == prompt_chars
                && header(screen).is_some_and(|line| line.contains("ASYNC"))
        });
        assert_eq!(
            count(&screen, 'X'),
            prompt_chars,
            "{shell}: the wrapped prompt was changed; {screen:?}"
        );
        assert_eq!(
            header_count(&screen),
            1,
            "{shell}: header was duplicated; {screen:?}"
        );
        assert!(
            header(&screen).is_some_and(|line| line.contains("ASYNC")),
            "{shell}: async refresh used the wrapped prompt position; {screen:?}"
        );
    }
}

/// Without `layout.input` the shell keeps its default prompt. Tracking uses the terminal output
/// instead of an ack field that is absent in this configuration.
#[test]
fn no_input_layout_updates_the_async_header_safely() {
    let config = r#"
version = 1

[layout]
left = [[{ text = "H>" }, { segment = "__test_async" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.__test_async.behavior]
delay-ms = 0
text = "ASYNC"
loading = "LOADING"
"#;
    let (session, _gate_dir, gate) = start_gated("pwsh", config, 80, 12);
    wait_for_loading(&session, "❯");
    session.send_text(&"Z".repeat(79));
    wait_for_z(&session, 79);
    release(&gate);
    wait_for_async_header(&session, 79, "default prompt");
}

/// zsh applies a bracketed paste as one editing step. The tracker must follow the terminal
/// output of the paste, not an editing-state snapshot written before it.
#[test]
fn zsh_bracketed_paste_updates_the_async_header_safely() {
    let (session, _gate_dir, gate) = start_gated("zsh", ASYNC_CONFIG, 80, 12);
    wait_for_loading(&session, "IN>");
    session.send_bracketed_paste(&"Z".repeat(100));
    wait_for_z(&session, 100);
    release(&gate);
    wait_for_async_header(&session, 100, "zsh bracketed paste");
}

/// Full-width input wraps by display columns, not bytes. The terminal model must count the same
/// cells as the terminal when it computes the cursor offset.
#[test]
fn wide_input_updates_the_async_header_without_touching_the_input() {
    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let (session, _gate_dir, gate) = start_gated(shell, ASYNC_CONFIG, 80, 12);
        wait_for_loading(&session, "IN>");
        session.send_text(&"中".repeat(40));
        let screen =
            session.wait_until(Duration::from_secs(10), |screen| count(screen, '中') == 40);
        assert_eq!(
            count(&screen, '中'),
            40,
            "{shell}: wide input did not render completely; {screen:?}"
        );
        release(&gate);
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            header_count(screen) == 1
                && count(screen, '中') == 40
                && header(screen).is_some_and(|line| line.contains("ASYNC"))
        });
        assert_eq!(
            count(&screen, '中'),
            40,
            "{shell}: wide input was changed by the header refresh; {screen:?}"
        );
        assert_eq!(
            header_count(&screen),
            1,
            "{shell}: header was duplicated; {screen:?}"
        );
        assert!(
            header(&screen).is_some_and(|line| line.contains("ASYNC")),
            "{shell}: wide wrapped input did not receive the async header; {screen:?}"
        );
    }
}

fn visible_ready(screen: &str, cols: u16, label: &str, suffix: &str) -> bool {
    let lines: Vec<&str> = screen.lines().collect();
    let headers: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| line.contains("H>").then_some(index))
        .collect();
    let Some(&current) = headers.last() else {
        return false;
    };
    // Two adjacent header rows mean an old current header survived above the new one.
    if headers.windows(2).any(|pair| pair[1] == pair[0] + 1) {
        return false;
    }
    if !lines[current].contains(label) {
        return false;
    }
    let Some(fill_row) = lines.get(current + 1) else {
        return false;
    };
    let Some(input_row) = lines.get(current + 2) else {
        return false;
    };
    if fill_row.trim() != "F".repeat(usize::from(cols) - 1)
        || !input_row.trim_start().starts_with("IN>")
    {
        return false;
    }
    let history = ["history-one", "history-two", "history-three"];
    let Some(first_header) = headers.first() else {
        return false;
    };
    for name in history {
        let Some(index) = lines.iter().position(|line| line.trim() == name) else {
            return false;
        };
        if index > current || (headers.len() > 1 && index > *first_header) {
            return false;
        }
    }
    let input: String = lines
        .iter()
        .skip(current + 2)
        .flat_map(|line| line.chars())
        .collect();
    let input = input.trim();
    input == format!("IN> {}{suffix}", "Z".repeat(160))
}

fn check_visible(screen: &str, cols: u16, label: &str, suffix: &str, context: &str) {
    let lines: Vec<&str> = screen.lines().collect();
    let headers: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| line.contains("H>").then_some(index))
        .collect();
    assert!(
        !headers.is_empty(),
        "{context}: no header in viewport; screen: {screen:?}"
    );
    assert!(
        !headers.windows(2).any(|pair| pair[1] == pair[0] + 1),
        "{context}: an old current header remained above the new one; screen: {screen:?}"
    );
    let current = *headers.last().expect("current header");
    assert!(
        lines[current].contains(label),
        "{context}: current header does not show {label}; screen: {screen:?}"
    );
    let fill_row = lines
        .get(current + 1)
        .expect("fill row after the current header");
    assert_eq!(
        fill_row.trim(),
        "F".repeat(usize::from(cols) - 1),
        "{context}: current header fill row is wrong; screen: {screen:?}"
    );
    // History may scroll into scrollback as the viewport follows the prompt. Any history lines
    // still visible must stay above the current header and in order; the scrollback check below
    // asserts all three history lines remain complete.
    let history_names = ["history-one", "history-two", "history-three"];
    let mut previous = None;
    for (index, line) in lines.iter().enumerate() {
        if let Some(position) = history_names.iter().position(|name| line.trim() == *name) {
            assert!(
                index < current,
                "{context}: history line {line:?} is below the current header; screen: {screen:?}"
            );
            if let Some(previous) = previous {
                assert!(
                    position > previous,
                    "{context}: visible history moved out of order; screen: {screen:?}"
                );
            }
            previous = Some(position);
        }
    }
    let input: String = lines
        .iter()
        .skip(current + 2)
        .flat_map(|line| line.chars())
        .collect();
    assert_eq!(
        input.trim(),
        format!("IN> {}{suffix}", "Z".repeat(160)),
        "{context}: input changed; screen: {screen:?}"
    );
}

/// Scrollback keeps the user history complete and ordered. Old p11k headers in scrollback are
/// diagnostic only; the visible viewport carries the single current header assertion.
fn check_scrollback(session: &Session, context: &str) {
    let full = session.screen_with_history();
    let lines: Vec<&str> = full.lines().map(str::trim).collect();
    let mut previous = None;
    for name in ["history-one", "history-two", "history-three"] {
        let index = lines
            .iter()
            .position(|line| *line == name)
            .unwrap_or_else(|| panic!("{context}: scrollback lost {name}; history: {full:?}"));
        if let Some(previous) = previous {
            assert!(
                index == previous + 1,
                "{context}: {name} is not adjacent and ordered in scrollback; history: {full:?}"
            );
        }
        previous = Some(index);
    }
    let header_count = lines.iter().filter(|line| line.contains("H>")).count();
    assert!(
        header_count >= 2,
        "{context}: history header or current header missing in scrollback; history: {full:?}"
    );
    eprintln!("{context}: scrollback header lines = {header_count} (diagnostic)");
    assert_eq!(
        full.chars().filter(|&c| c == 'Z').count(),
        160,
        "{context}: scrollback input lost characters; history: {full:?}"
    );
}

fn wait_resized_visible(
    session: &Session,
    cols: u16,
    label: &str,
    suffix: &str,
    context: &str,
) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        visible_ready(screen, cols, label, suffix)
    });
    check_visible(&screen, cols, label, suffix, context);
    check_scrollback(session, context);
    screen
}

fn type_history_and_input(session: &Session) {
    wait_for_loading(session, "IN>");
    session.send_text("printf 'history-one\\nhistory-two\\nhistory-three\\n'");
    session.send_key("Enter");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen.lines().any(|line| line.trim() == "history-three")
    });
    assert!(
        screen.lines().any(|line| line.trim() == "history-three"),
        "fish: history did not render; screen: {screen:?}"
    );
    session.send_text(&"Z".repeat(160));
    session.wait_until(Duration::from_secs(10), |screen| {
        screen.chars().filter(|&c| c == 'Z').count() == 160
    });
}

const RESIZE_FILL_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "H>" }, { segment = "__test_async" }], [{ text = "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "IN>" }]]
right = []

[segments.__test_async.behavior]
delay-ms = 0
text = "ASYNC"
loading = "LOADING"
"#;

/// Repeated wrapped resizes keep the visible viewport exact, keep history complete in
/// scrollback, and then replace the loading header with the async header after the gate releases.
#[test]
fn repeated_wrapped_resizes_keep_history_and_input() {
    let (session, _gate_dir, gate) = start_gated("fish", RESIZE_FILL_CONFIG, 92, 24);
    type_history_and_input(&session);
    for (cols, phase) in [(45, "narrow shrink"), (92, "narrow grow")] {
        session.resize(cols, 24);
        wait_resized_visible(
            &session,
            cols,
            "LOADING",
            "",
            &format!("fish: {phase} at {cols} columns"),
        );
    }
    for round in 0..3 {
        for (cols, phase) in [(69, "shrink"), (92, "grow")] {
            session.resize(cols, 24);
            wait_resized_visible(
                &session,
                cols,
                "LOADING",
                "",
                &format!("fish: round {round} {phase} at {cols} columns"),
            );
        }
    }
    release(&gate);
    wait_resized_visible(
        &session,
        92,
        "ASYNC",
        "",
        "fish: async refresh after repeated resizes",
    );
}

/// The resize curves from the protocol checklist, including a late shrink to 45 columns.
#[test]
fn fish_resize_curves_keep_viewport_and_scrollback() {
    for curve in [
        &[69u16, 92, 69, 92, 45][..],
        &[45, 69, 92][..],
        &[45, 92][..],
    ] {
        let (session, _gate_dir, _gate) = start_gated("fish", RESIZE_FILL_CONFIG, 92, 24);
        type_history_and_input(&session);
        for &cols in curve {
            session.resize(cols, 24);
            wait_resized_visible(
                &session,
                cols,
                "LOADING",
                "",
                &format!("fish curve {curve:?} at {cols} columns"),
            );
        }
    }
}

/// With fish's own reflow handler disabled, the WINCH handler reports the resize generation and
/// the engine updates only the header. A later cached prompt signal from a keypress must refresh
/// the header again without damaging the input or history.
#[test]
fn fish_reflow_disabled_resize_and_cached_prompt_signal_keep_screen() {
    let (session, _gate_dir, gate) =
        start_gated_with_env("fish", RESIZE_FILL_CONFIG, 92, 24, "fish_handle_reflow=0");
    type_history_and_input(&session);
    for &cols in &[45u16, 92, 69, 92, 45] {
        session.resize(cols, 24);
        wait_resized_visible(
            &session,
            cols,
            "LOADING",
            "",
            &format!("fish reflow=0 at {cols} columns"),
        );
    }
    session.send_text("K");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        visible_ready(screen, 45, "LOADING", "K")
    });
    check_visible(
        &screen,
        45,
        "LOADING",
        "K",
        "fish reflow=0 cached prompt signal",
    );
    release(&gate);
    wait_resized_visible(
        &session,
        45,
        "ASYNC",
        "K",
        "fish reflow=0 async refresh after cached prompt signal",
    );
}

/// Hard newlines and fish's auto-indented continuation lines survive resizing and the async
/// header refresh; the engine recomputes segment rows from the command line on every repaint.
#[test]
fn fish_multiline_resize_keeps_segments_and_async_header() {
    let (session, _gate_dir, gate) = start_gated("fish", ASYNC_CONFIG, 80, 24);
    wait_for_loading(&session, "IN>");
    session.send_text("if true");
    session.send_key("Enter");
    session.send_text("echo hi");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen.contains("if true") && screen.contains("echo hi")
    });
    assert!(
        screen.contains("if true") && screen.contains("echo hi"),
        "fish: multiline input did not render; screen: {screen:?}"
    );
    for cols in [50u16, 100, 60, 80] {
        session.resize(cols, 24);
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            screen.contains("if true")
                && screen.contains("echo hi")
                && header_count(screen) == 1
                && header(screen).is_some_and(|line| line.contains("LOADING"))
        });
        assert_eq!(
            header_count(&screen),
            1,
            "fish multiline at {cols}: extra header; screen: {screen:?}"
        );
        assert!(
            screen.contains("if true") && screen.contains("echo hi"),
            "fish multiline at {cols}: input lost; screen: {screen:?}"
        );
    }
    release(&gate);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen.contains("if true")
            && screen.contains("echo hi")
            && header_count(screen) == 1
            && header(screen).is_some_and(|line| line.contains("ASYNC"))
    });
    assert_eq!(
        header_count(&screen),
        1,
        "fish multiline async: extra header; screen: {screen:?}"
    );
    assert!(
        screen.contains("if true") && screen.contains("echo hi"),
        "fish multiline async: input lost; screen: {screen:?}"
    );
}
