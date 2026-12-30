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

const TTL_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "H>" }, { segment = "__test_async" }, { text = "|" }, { segment = "__test_async_ttl" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "I>" }, { segment = "__test_async" }]]
right = []

[segments.__test_async.behavior]
delay-ms = 0
text = "ASYNC"
loading = "LOADING"

[segments.__test_async_ttl.behavior]
delay-ms = 100
ttl-ms = 400
text = "TICK"
"#;

const EDIT_CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "H>" }, { segment = "__test_prompt_state" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "IN>" }]]
right = []
"#;

fn header(screen: &str) -> Option<&str> {
    screen
        .lines()
        .find(|line| line.trim_start().starts_with("H>"))
}

fn input_line(screen: &str) -> Option<&str> {
    screen
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with("I>"))
}

fn header_count(screen: &str) -> usize {
    screen.lines().filter(|line| line.contains("H>")).count()
}

fn count(screen: &str, character: char) -> usize {
    screen.chars().filter(|&c| c == character).count()
}

/// Input characters that form a sequence too long to occur in a header or repository path. Tests
/// match the complete buffer rather than counting individual characters across the pane.
const INPUT_CYCLE: &str = "BEFJMRUVXZ";

fn input_chars(count: usize) -> String {
    INPUT_CYCLE.chars().cycle().take(count).collect()
}

fn flat(screen: &str) -> String {
    screen
        .chars()
        .filter(|&character| character != '\n' && character != '\r')
        .collect()
}

fn has_input(screen: &str, input: &str) -> bool {
    flat(screen).contains(input)
}

fn has_input_row(screen: &str, prefix: &str) -> bool {
    screen
        .lines()
        .any(|line| line.trim_start().starts_with(prefix))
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

fn wait_for_input(session: &Session, input: &str, prefix: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        has_input(screen, input) && has_input_row(screen, prefix)
    });
    assert!(
        has_input(&screen, input) && has_input_row(&screen, prefix),
        "the input did not render completely; screen: {screen:?}"
    );
    screen
}

fn release(gate: &std::path::Path) {
    std::fs::write(gate, "go").expect("release async gate");
}

fn tick_count(screen: &str) -> Option<u64> {
    let screen = flat(screen);
    let rest = screen.split("TICK#").nth(1)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn wait_for_async_header(session: &Session, input: &str, prefix: &str, context: &str) -> String {
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_count(screen) == 1
            && has_input(screen, input)
            && has_input_row(screen, prefix)
            && header(screen).is_some_and(|line| line.contains("ASYNC"))
    });
    assert!(
        has_input(&screen, input),
        "{context}: the typed input was changed; screen: {screen:?}"
    );
    assert!(
        has_input_row(&screen, prefix),
        "{context}: the input prompt disappeared; screen: {screen:?}"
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
        let input = input_chars(100);
        session.send_text(&input);
        wait_for_input(&session, &input, "IN>");
        release(&gate);
        wait_for_async_header(&session, &input, "IN>", shell);
    }
}

/// Input that fills a row exactly stays on that row under the terminal's pending wrap. Both the
/// exact fill and the wrapped row below it repaint from the true header top.
#[test]
fn exact_fill_updates_the_async_header_without_touching_the_input() {
    for shell in ["zsh", "bash", "fish", "pwsh"] {
        for n in [74, 75] {
            let (session, _gate_dir, gate) = start_gated(shell, ASYNC_CONFIG, 80, 12);
            wait_for_loading(&session, "IN>");
            let input = input_chars(n);
            session.send_text(&input);
            wait_for_input(&session, &input, "IN>");
            release(&gate);
            wait_for_async_header(&session, &input, "IN>", &format!("{shell} {n} input chars"));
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
        let screen = if shell == "fish" {
            // Fish truncates an overlong prompt instead of wrapping it: the visible prompt starts
            // with an ellipsis and keeps a bounded prefix of the X characters.
            let screen = session.wait_until(Duration::from_secs(10), |screen| {
                header(screen).is_some_and(|line| line.contains("LOADING"))
                    && screen
                        .lines()
                        .any(|line| line.trim_start().starts_with('…'))
                    && count(screen, 'X') >= 50
            });
            assert!(
                screen
                    .lines()
                    .any(|line| line.trim_start().starts_with('…'))
                    && count(&screen, 'X') >= 50,
                "{shell}: the truncated prompt was not rendered; {screen:?}"
            );
            screen
        } else {
            let screen = wait_for_input(&session, &prompt, "X");
            assert_eq!(
                count(&screen, 'X'),
                prompt.chars().count(),
                "{shell}: the wrapped prompt was not rendered completely; {screen:?}"
            );
            screen
        };
        let fish_prompt = if shell == "fish" {
            let line = screen
                .lines()
                .find(|line| line.trim_start().starts_with('…'))
                .map(|line| line.trim_end().to_owned())
                .expect("fish renders the ellipsis prompt");
            let visible = line.trim_start();
            let mut chars = visible.chars();
            assert_eq!(
                chars.next(),
                Some('…'),
                "{shell}: the truncated prompt must start with an ellipsis; screen: {screen:?}"
            );
            assert!(
                chars.clone().all(|character| character == 'X'),
                "{shell}: the truncated prompt must contain only ellipsis and X; screen: {screen:?}"
            );
            assert!(
                chars.filter(|&character| character == 'X').count() >= 50,
                "{shell}: the truncated prompt is too short; screen: {screen:?}"
            );
            Some(line)
        } else {
            None
        };
        let initial_prompt_chars = count(&screen, 'X');
        assert_eq!(
            header_count(&screen),
            1,
            "{shell}: initial header was duplicated; {screen:?}"
        );
        release(&gate);
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            header_count(screen) == 1
                && count(screen, 'X') == initial_prompt_chars
                && if shell == "fish" {
                    fish_prompt.as_deref().is_some_and(|expected| {
                        screen.lines().any(|line| line.trim_end() == expected)
                    })
                } else {
                    has_input(screen, &prompt) && has_input_row(screen, "X")
                }
                && header(screen).is_some_and(|line| line.contains("ASYNC"))
        });
        assert_eq!(
            count(&screen, 'X'),
            initial_prompt_chars,
            "{shell}: the wrapped prompt was changed; {screen:?}"
        );
        if shell == "fish" {
            assert!(
                fish_prompt
                    .as_deref()
                    .is_some_and(|expected| screen.lines().any(|line| line.trim_end() == expected)),
                "{shell}: the truncated prompt was not intact; {screen:?}"
            );
        } else {
            assert!(
                has_input(&screen, &prompt),
                "{shell}: the wrapped prompt was not intact; {screen:?}"
            );
        }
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
    let input = input_chars(79);
    session.send_text(&input);
    wait_for_input(&session, &input, "❯");
    release(&gate);
    wait_for_async_header(&session, &input, "❯", "default prompt");
}

/// zsh applies a bracketed paste as one editing step. The tracker must follow the terminal
/// output of the paste, not an editing-state snapshot written before it.
#[test]
fn zsh_bracketed_paste_updates_the_async_header_safely() {
    let (session, _gate_dir, gate) = start_gated("zsh", ASYNC_CONFIG, 80, 12);
    wait_for_loading(&session, "IN>");
    let input = input_chars(100);
    session.send_bracketed_paste(&input);
    wait_for_input(&session, &input, "IN>");
    release(&gate);
    wait_for_async_header(&session, &input, "IN>", "zsh bracketed paste");
}

/// Full-width input wraps by display columns, not bytes. The terminal model must count the same
/// cells as the terminal when it computes the cursor offset.
#[test]
fn wide_input_updates_the_async_header_without_touching_the_input() {
    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let (session, _gate_dir, gate) = start_gated(shell, ASYNC_CONFIG, 80, 12);
        wait_for_loading(&session, "IN>");
        let input = "中".repeat(40);
        session.send_text(&input);
        wait_for_input(&session, &input, "IN>");
        release(&gate);
        let screen = wait_for_async_header(&session, &input, "IN>", shell);
        assert_eq!(
            count(&screen, '中'),
            input.chars().count(),
            "{shell}: wide input was changed by the header refresh; screen: {screen:?}"
        );
    }
}

/// TTL timer repaints while the input is wrapped and before the async gate opens, then the next
/// prompt uses the completed async result in the input row. The timer must neither change the
/// typed input nor move the cursor away from its end.
#[test]
fn wrapped_input_survives_a_ttl_refresh_and_shows_the_result_on_the_next_prompt() {
    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let cwd = std::env::current_dir().expect("cwd");
        let cwd_width = cwd.to_string_lossy().chars().count();
        let cols = u16::try_from(cwd_width.saturating_mul(2).saturating_add(90))
            .unwrap_or(600)
            .max(160);
        let rows = 12;
        let input = input_chars(usize::from(cols) + 30);
        let (session, _gate_dir, gate) = start_gated(shell, TTL_CONFIG, cols, rows);
        wait_for_loading(&session, "I>");
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            tick_count(screen).is_some() && input_line(screen).is_some()
        });
        assert!(
            tick_count(&screen).is_some(),
            "{shell}: the first TTL result did not appear; screen: {screen:?}"
        );

        session.send_text(&input);
        wait_for_input(&session, &input, "I>");
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            tick_count(screen).is_some()
                && has_input(screen, &input)
                && header(screen).is_some_and(|line| line.contains("LOADING"))
        });
        let baseline_tick = tick_count(&screen).expect("TTL tick after typing");
        assert!(
            !header(&screen).is_some_and(|line| line.contains("ASYNC")),
            "{shell}: ASYNC appeared before the gate was released; screen: {screen:?}"
        );

        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            tick_count(screen).is_some_and(|attempt| attempt > baseline_tick)
                && has_input(screen, &input)
                && has_input_row(screen, "I>")
                && header_count(screen) == 1
                && header(screen).is_some_and(|line| line.contains("LOADING"))
        });
        assert!(
            tick_count(&screen).is_some_and(|attempt| attempt > baseline_tick),
            "{shell}: the TTL timer did not repaint the wrapped-input screen; screen: {screen:?}"
        );
        assert!(
            has_input(&screen, &input),
            "{shell}: a TTL refresh changed the wrapped input; screen: {screen:?}"
        );
        assert_eq!(
            header_count(&screen),
            1,
            "{shell}: a TTL refresh duplicated the header; screen: {screen:?}"
        );

        release(&gate);
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            header_count(screen) == 1
                && has_input(screen, &input)
                && has_input_row(screen, "I>")
                && header(screen)
                    .is_some_and(|line| line.contains("ASYNC") && line.contains("TICK#"))
        });
        assert!(
            has_input(&screen, &input),
            "{shell}: the async refresh changed the wrapped input; screen: {screen:?}"
        );
        assert_eq!(
            header_count(&screen),
            1,
            "{shell}: the async refresh duplicated the header; screen: {screen:?}"
        );

        session.send_text("q");
        wait_for_input(&session, &format!("{input}q"), "I>");

        session.send_key("Enter");
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            input_line(screen).is_some_and(|line| line.contains("ASYNC"))
        });
        assert!(
            input_line(&screen).is_some_and(|line| line.contains("ASYNC")),
            "{shell}: the next prompt input row did not use the completed async result; screen: {screen:?}"
        );
    }
}

/// A live editing-state update repaints the header without a new prompt. The repaint must use
/// the same cursor offset as async and TTL refreshes when the input is wrapped.
#[test]
fn wrapped_input_survives_an_edit_state_refresh() {
    let cwd = std::env::current_dir().expect("cwd");
    let cwd_width = cwd.to_string_lossy().chars().count();
    let cols = u16::try_from(cwd_width.saturating_add(360))
        .unwrap_or(600)
        .max(320);
    let input = input_chars(usize::from(cols) + 30);
    let session =
        Session::start_with_config_env_rc_and_size("zsh", EDIT_CONFIG, "", "setopt vi", cols, 12);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header(screen).is_some_and(|line| line.contains("keymap=viins"))
            && has_input_row(screen, "IN>")
    });
    assert!(
        header(&screen).is_some_and(|line| line.contains("keymap=viins")),
        "the initial insert-mode state did not render; screen: {screen:?}"
    );

    session.send_text(&input);
    wait_for_input(&session, &input, "IN>");

    session.send_key("Escape");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_count(screen) == 1
            && has_input(screen, &input)
            && has_input_row(screen, "IN>")
            && header(screen).is_some_and(|line| line.contains("keymap=vicmd"))
    });
    assert!(
        header(&screen).is_some_and(|line| line.contains("keymap=vicmd")),
        "the command-mode header did not render; screen: {screen:?}"
    );
    assert!(
        has_input(&screen, &input),
        "the edit-state refresh changed the wrapped input; screen: {screen:?}"
    );
    assert!(
        has_input_row(&screen, "IN>"),
        "the edit-state refresh removed the input prompt; screen: {screen:?}"
    );
    assert_eq!(
        header_count(&screen),
        1,
        "the edit-state refresh duplicated the header; screen: {screen:?}"
    );

    session.send_text("a");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_count(screen) == 1
            && has_input(screen, &input)
            && has_input_row(screen, "IN>")
            && header(screen).is_some_and(|line| line.contains("keymap=viins"))
    });
    assert!(
        header(&screen).is_some_and(|line| line.contains("keymap=viins")),
        "returning to insert mode did not repaint the header; screen: {screen:?}"
    );
    assert!(
        has_input(&screen, &input),
        "returning to insert mode changed the wrapped input; screen: {screen:?}"
    );
    session.send_text("q");
    wait_for_input(&session, &format!("{input}q"), "IN>");
}
