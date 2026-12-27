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
    let gate_dir = tempfile::tempdir().expect("gate tempdir");
    let gate = gate_dir.path().join("gate");
    let env = format!(
        "P11K_TEST_ASYNC_GATE='{}' {}",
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

fn wait_for_history(
    session: &Session,
    timeout: Duration,
    predicate: impl Fn(&str) -> bool,
) -> String {
    let start = std::time::Instant::now();
    loop {
        let current = session.screen_with_history();
        if predicate(&current) || start.elapsed() >= timeout {
            return current;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Repeated wrapped resizes keep the history above the prompt, the current header, and the
/// input buffer together. The fish prompt repaints on WINCH; the header removal waits for the
/// cursor reply so rows that belong to history are not deleted.
#[test]
fn repeated_wrapped_resizes_keep_history_and_input() {
    let fill = "F".repeat(120);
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
    let header_ready = |screen: &str, cols: u16, label: &str| {
        let lines: Vec<&str> = screen.lines().collect();
        let headers: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| line.contains("H>").then_some(index))
            .collect();
        if headers.len() != 2 || !lines[headers[1]].contains(label) {
            return false;
        }
        let current = headers[1];
        let Some(fill_row) = lines.get(current + 1) else {
            return false;
        };
        let Some(input_row) = lines.get(current + 2) else {
            return false;
        };
        fill_row.trim() == "F".repeat(usize::from(cols) - 1)
            && input_row.trim_start().starts_with("IN>")
            && ["history-one", "history-two", "history-three"]
                .iter()
                .all(|needle| {
                    lines
                        .iter()
                        .position(|line| line.trim() == *needle)
                        .is_some_and(|index| index < current)
                })
            && screen.chars().filter(|&c| c == 'Z').count() == 160
    };
    let check = |screen: &str, cols: u16, expect_async: bool, context: &str| {
        let lines: Vec<&str> = screen.lines().collect();
        let headers: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| line.contains("H>").then_some(index))
            .collect();
        assert_eq!(
            headers.len(),
            2,
            "{context}: expected the history header and one current header; screen: {screen:?}"
        );
        let current = headers[1];
        let label = if expect_async { "ASYNC" } else { "LOADING" };
        assert!(
            lines[current].contains(label),
            "{context}: the current header does not show {label}; screen: {screen:?}"
        );
        for history in ["history-one", "history-two", "history-three"] {
            let Some(index) = lines.iter().position(|line| line.trim() == history) else {
                panic!("{context}: lost {history}; screen: {screen:?}");
            };
            assert!(
                index < current,
                "{context}: {history} moved below the current header; screen: {screen:?}"
            );
        }
        let fill_row = lines
            .get(current + 1)
            .expect("header fill row after the current header");
        assert_eq!(
            fill_row.trim(),
            "F".repeat(usize::from(cols) - 1),
            "{context}: current header fill row is wrong; screen: {screen:?}"
        );
        let input: String = lines
            .iter()
            .skip(current + 2)
            .flat_map(|line| line.chars())
            .collect();
        let input = input.trim();
        assert_eq!(
            input,
            format!("IN> {}", "Z".repeat(160)),
            "{context}: input changed; screen: {screen:?}"
        );
    };
    let (session, _gate_dir, gate) = start_gated("fish", &config, 92, 24);
    wait_for_loading(&session, "IN>");
    session.send_text("printf 'history-one\\nhistory-two\\nhistory-three\\n'");
    session.send_key("Enter");
    let screen = wait_for_history(&session, Duration::from_secs(10), |screen| {
        screen.lines().any(|line| line.trim() == "history-three")
    });
    assert!(
        screen.lines().any(|line| line.trim() == "history-three"),
        "fish: history did not render; screen: {screen:?}"
    );
    session.send_text(&"Z".repeat(160));
    wait_for_history(&session, Duration::from_secs(10), |screen| {
        screen.chars().filter(|&c| c == 'Z').count() == 160
    });
    for (cols, phase) in [(45, "narrow shrink"), (92, "narrow grow")] {
        session.resize(cols, 24);
        let screen = wait_for_history(&session, Duration::from_secs(10), |screen| {
            header_ready(screen, cols, "LOADING")
        });
        check(
            &screen,
            cols,
            false,
            &format!("fish: {phase} at {cols} columns"),
        );
    }
    for round in 0..3 {
        for (cols, phase) in [(69, "shrink"), (92, "grow")] {
            session.resize(cols, 24);
            let screen = wait_for_history(&session, Duration::from_secs(10), |screen| {
                header_ready(screen, cols, "LOADING")
            });
            check(
                &screen,
                cols,
                false,
                &format!("fish: round {round} {phase} at {cols} columns"),
            );
        }
    }
    release(&gate);
    let screen = wait_for_history(&session, Duration::from_secs(10), |screen| {
        header_ready(screen, 92, "ASYNC")
    });
    check(
        &screen,
        92,
        true,
        "fish: async refresh after repeated resizes",
    );
}
