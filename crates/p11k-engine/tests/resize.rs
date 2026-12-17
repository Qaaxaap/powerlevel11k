mod common;

use std::time::Duration;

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

        session.cancel_line();
        let seen = session.wait_until(Duration::from_secs(5), |screen| {
            screen
                .lines()
                .rev()
                .find(|line| line.contains("IN>"))
                .is_some_and(|line| !line.contains("echo typed-buffer"))
        });
        assert!(
            seen.lines()
                .rev()
                .find(|line| line.contains("IN>"))
                .is_some_and(|line| !line.contains("echo typed-buffer")),
            "{shell}: the typed buffer was not cancelled; screen: {seen:?}"
        );

        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: the engine did not exit; screen: {:?}",
            session.screen()
        );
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
        let seen = session.screen_until("RAPID-OUTPUT", 2, Duration::from_secs(10));
        assert!(
            seen.matches("RAPID-OUTPUT").count() >= 2,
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

        session.cancel_line();
        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: the engine did not exit; screen: {:?}",
            session.screen()
        );
    }
}
