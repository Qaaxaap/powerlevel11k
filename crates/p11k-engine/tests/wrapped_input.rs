//! In-place async header refreshes while the editable input extends over multiple rows. The
//! engine tracks the terminal geometry, so the repaint starts at the header top and restores the
//! cursor even when it is below the first input row.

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

/// Input characters that do not occur in the layout text, the async header, the repository path,
/// or the fish startup greeting, so a screen count sees only the typed buffer.
const INPUT_CYCLE: &str = "BEFJKMRUVXZ";

fn input_chars(count: usize) -> String {
    INPUT_CYCLE.chars().cycle().take(count).collect()
}

fn input_count(screen: &str) -> usize {
    screen
        .chars()
        .filter(|character| INPUT_CYCLE.contains(*character))
        .count()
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

fn wait_for_input(session: &Session, expected: usize) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        input_count(screen) == expected
    });
    assert_eq!(
        input_count(&screen),
        expected,
        "the input did not render all characters; screen: {screen:?}"
    );
    screen
}

fn release(gate: &std::path::Path) {
    std::fs::write(gate, "go").expect("release async gate");
}

fn wait_for_async_header(session: &Session, expected: usize, context: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_count(screen) == 1
            && input_count(screen) == expected
            && header(screen).is_some_and(|line| line.contains("ASYNC"))
    });
    assert_eq!(
        input_count(&screen),
        expected,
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
        session.send_text(&input_chars(100));
        wait_for_input(&session, 100);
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
            session.send_text(&input_chars(n));
            wait_for_input(&session, n);
            release(&gate);
            wait_for_async_header(&session, n, &format!("{shell} {n} input chars"));
        }
    }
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
    session.send_text(&input_chars(79));
    wait_for_input(&session, 79);
    release(&gate);
    wait_for_async_header(&session, 79, "default prompt");
}

/// zsh applies a bracketed paste as one editing step. The tracker must follow the terminal
/// output of the paste, not an editing-state snapshot written before it.
#[test]
fn zsh_bracketed_paste_updates_the_async_header_safely() {
    let (session, _gate_dir, gate) = start_gated("zsh", ASYNC_CONFIG, 80, 12);
    wait_for_loading(&session, "IN>");
    session.send_bracketed_paste(&input_chars(100));
    wait_for_input(&session, 100);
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
            "{shell}: the header was duplicated; {screen:?}"
        );
        assert!(
            header(&screen).is_some_and(|line| line.contains("ASYNC")),
            "{shell}: wide wrapped input did not receive the async header; {screen:?}"
        );
    }
}
