//! Asynchronous segment execution, cache, timer and input-row snapshot behaviour.
//!
//! Uses the feature-gated `__test_async*` segments; the test binary is built with
//! `test-segments` by `cargo xtask test`.

#![cfg(feature = "test-segments")]

mod common;

use std::time::Duration;

use common::*;

const BASIC: &str = r#"
version = 1

[layout]
left = [[{ text = "H>" }, { segment = "__test_async" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "I>" }, { segment = "__test_async" }]]
right = []

[segments.__test_async.behavior]
delay-ms = 1500
text = "ASYNC"
loading = "LOADING"
"#;

/// The same shape with the result held behind `P11K_TEST_ASYNC_GATE`. The test observes the
/// loading state, then releases the gate; no wall-clock delay is involved.
const LOADING: &str = r#"
version = 1

[layout]
left = [[{ text = "H>" }, { segment = "__test_async" }]]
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
"#;

const TTL: &str = r#"
version = 1

[layout]
left = [[{ text = "T>" }, { segment = "__test_async_ttl" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "I>" }, { segment = "__test_async_ttl" }]]
right = []

[segments.__test_async_ttl.behavior]
delay-ms = 80
ttl-ms = 1000
text = "TICK"
"#;

const TTL_KEEP: &str = r#"
version = 1

[layout]
left = [[{ text = "T>" }, { segment = "__test_async_ttl" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "I>" }, { segment = "__test_async_ttl" }]]
right = []

[segments.__test_async_ttl.behavior]
delay-ms = 50
ttl-ms = 60000
text = "KEEP"
"#;

const FAIL: &str = r#"
version = 1

[layout]
left = [[{ text = "F>" }, { segment = "__test_async_fail" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "I>" }, { segment = "__test_async_fail" }]]
right = []

[segments.__test_async_fail.behavior]
delay-ms = 50
"#;

const INDEPENDENT: &str = r#"
version = 1

[layout]
left = [[{ text = "H>" }, { segment = "__test_async" }, { text = "|" }, { segment = "__test_async_ttl" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.__test_async.behavior]
delay-ms = 100
text = "SLOW"

[segments.__test_async_ttl.behavior]
delay-ms = 20
ttl-ms = 250
text = "FAST"
"#;

const RECOVER: &str = r#"
version = 1

[layout]
left = [[{ text = "R>" }, { segment = "__test_async_recover" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "I>" }, { segment = "__test_async_recover" }]]
right = []

[segments.__test_async_recover.behavior]
delay-ms = 50
fail-first = 1
text = "RECOVER"
"#;

const LATE_FAIL: &str = r#"
version = 1

[layout]
left = [[{ text = "L>" }, { segment = "__test_async_late_fail" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "I>" }, { segment = "__test_async_late_fail" }]]
right = []

[segments.__test_async_late_fail.behavior]
delay-ms = 50
succeed-first = 1
text = "ONCE"
"#;

const INPUT_ONLY: &str = r#"
version = 1

[layout]
left = [[{ text = "HONLY>" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "I>" }, { segment = "__test_async" }]]
right = []

[segments.__test_async.behavior]
delay-ms = 400
text = "INONLY"
"#;

fn header_line<'a>(screen: &'a str, prefix: &str) -> Option<&'a str> {
    screen
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with(prefix))
}

fn input_line(screen: &str) -> Option<&str> {
    header_line(screen, "I>")
}

fn start(shell: &str, config: &str) -> Session {
    start_with_env(shell, config, "")
}

fn start_with_env(shell: &str, config: &str, extra_env: &str) -> Session {
    let env = format!("P11K_OSC=633 {extra_env}");
    if shell == "bash-ble" {
        let ble = std::env::var("P11K_TEST_BLESH")
            .expect("P11K_TEST_BLESH must point at ble.sh (set by the devShell and nix check)");
        let rc = format!("mkdir -p \"$HOME/.cache\"\nsource '{ble}'\n");
        Session::start_with_config_env_rc("bash", config, &env, &rc)
    } else {
        Session::start_with_config_and_env(shell, config, &env)
    }
}

/// Every shell must show the loading header immediately, keep the typed buffer through the async
/// header repaint, and use the completed result in the input row only on the next prompt.
#[test]
fn async_header_repaints_without_touching_the_input_line() {
    for shell in ["zsh", "bash", "fish", "pwsh", "bash-ble"] {
        // Hold the computation behind a gate until the loading header has been observed.
        let gate_dir = tempfile::tempdir().expect("gate tempdir");
        let gate = gate_dir.path().join("gate");
        let gate_env = format!("P11K_TEST_ASYNC_GATE='{}'", gate.display());
        let session = start_with_env(shell, LOADING, &gate_env);
        let screen = session.wait_until(Duration::from_secs(14), |screen| {
            header_line(screen, "H>").is_some_and(|line| line.contains("LOADING"))
                && input_line(screen).is_some()
        });
        let header = header_line(&screen, "H>").unwrap_or("");
        assert!(
            header.contains("LOADING"),
            "{shell}: the header did not show the loading state; screen: {screen:?}"
        );
        assert!(
            input_line(&screen).is_some_and(|line| !line.contains("LOADING")),
            "{shell}: the input row must not show the loading state; screen: {screen:?}"
        );
        assert!(
            !header.contains("ASYNC@"),
            "{shell}: the result arrived before the loading state was observed; screen: {screen:?}"
        );

        session.send_text("echo typed");
        let screen = session.wait_until(Duration::from_secs(8), |screen| {
            input_line(screen).is_some_and(|line| line.contains("echo typed"))
        });
        assert!(
            input_line(&screen).is_some_and(|line| line.contains("echo typed")),
            "{shell}: the typed buffer was not preserved before the result; screen: {screen:?}"
        );
        std::fs::write(&gate, "go").expect("release async gate");
        let screen = session.wait_until(Duration::from_secs(8), |screen| {
            header_line(screen, "H>").is_some_and(|line| line.contains("ASYNC@"))
        });
        let header = header_line(&screen, "H>").unwrap_or("");
        assert!(
            header.contains("ASYNC@"),
            "{shell}: the header did not repaint with the result; screen: {screen:?}"
        );
        assert!(
            input_line(&screen)
                .is_some_and(|line| line.contains("echo typed") && !line.contains("ASYNC@")),
            "{shell}: the input row changed during the async repaint; screen: {screen:?}"
        );

        session.send_key("Enter");
        let screen = session.wait_until(Duration::from_secs(8), |screen| {
            input_line(screen).is_some_and(|line| line.contains("ASYNC@"))
        });
        assert!(
            input_line(&screen).is_some_and(|line| line.contains("ASYNC@")),
            "{shell}: the next prompt did not use the completed result in the input row; screen: {screen:?}"
        );
        assert!(
            header_line(&screen, "H>")
                .is_some_and(|line| line.contains("ASYNC@") && !line.contains("LOADING")),
            "{shell}: the loading header survived the next prompt; screen: {screen:?}"
        );
    }
}

/// A TTL starts a new computation while the prompt is idle; the header repaints without a
/// prompt and the input row keeps showing the previous completed result until the next prompt.
#[test]
fn ttl_timer_repaints_the_header_while_idle() {
    let count = |screen: &str| -> Option<u64> {
        let line = header_line(screen, "T>")?;
        let rest = line.split("TICK#").nth(1)?;
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    };
    let session = start("zsh", TTL);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        count(screen).is_some() && input_line(screen).is_some()
    });
    let first = count(&screen).expect("the first TTL result did not appear");
    assert!(first >= 1, "the TTL attempt counter is zero: {screen:?}");
    assert!(
        input_line(&screen).is_some_and(|line| !line.contains("TICK#")),
        "the input row should start empty; screen: {screen:?}"
    );

    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        count(screen).is_some_and(|attempt| attempt > first)
    });
    let second = count(&screen).expect("the TTL timer did not produce another result");
    assert!(
        second > first,
        "the TTL timer did not repaint the header; screen: {screen:?}"
    );
    assert!(
        input_line(&screen).is_some_and(|line| !line.contains("TICK#")),
        "a timer repaint must not update the input row; screen: {screen:?}"
    );

    session.send("true");
    let screen = session.wait_until(Duration::from_secs(8), |screen| {
        input_line(screen).is_some_and(|line| line.contains("TICK#"))
    });
    assert!(
        input_line(&screen).is_some_and(|line| line.contains("TICK#")),
        "the next prompt did not use the latest completed result; screen: {screen:?}"
    );
}

/// A fresh TTL cache serves the same result on the next prompt without recomputing; a cwd change
/// invalidates it and computes the new key.
#[test]
fn ttl_cache_keeps_a_fresh_result_until_the_key_changes() {
    let count = |screen: &str| -> Option<u64> {
        let line = header_line(screen, "T>")?;
        let rest = line.split("KEEP#").nth(1)?;
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    };
    let session = start("zsh", TTL_KEEP);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen, "T>").is_some_and(|line| line.contains("KEEP#1@"))
    });
    assert!(
        header_line(&screen, "T>").is_some_and(|line| line.contains("KEEP#1@")),
        "the first cached result did not appear: {screen:?}"
    );
    let before = count(&screen).expect("attempt number");
    session.send("true");
    let screen = session.wait_until(Duration::from_secs(8), |screen| {
        input_line(screen).is_some_and(|line| line.contains("KEEP#"))
    });
    assert!(
        input_line(&screen).is_some_and(|line| line.contains("KEEP#1@")),
        "the input row did not use the cached result; screen: {screen:?}"
    );
    // The TTL segment has delay-ms = 50: if the same-key prompt incorrectly started a new
    // computation, the retained cached value would still read KEEP#1 immediately; wait past the
    // delay and check that the attempt number did not change.
    let screen = session.wait_until(Duration::from_millis(250), |screen| {
        count(screen) != Some(before)
    });
    let after = count(&screen).expect("attempt number after settling");
    assert_eq!(
        after, before,
        "a fresh TTL cache recomputed on a prompt with the same key; screen: {screen:?}"
    );

    // `/tmp` is a symlink to `/private/tmp` on macOS; the shell reports the physical path.
    let tmp = std::fs::canonicalize("/tmp").expect("canonical temp dir");
    let tmp = tmp.display().to_string();
    session.send(&format!("cd {tmp}"));
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen, "T>")
            .is_some_and(|line| line.contains("KEEP#") && line.contains(&format!("@{tmp}")))
    });
    assert!(
        header_line(&screen, "T>")
            .is_some_and(|line| line.contains("KEEP#") && line.contains(&format!("@{tmp}"))),
        "a cwd change did not invalidate the cache; screen: {screen:?}"
    );
}

/// A failed computation is hidden by the engine (the segment's render hook would return text),
/// leaves the prompt usable, and logs the failure.
#[test]
fn failed_async_segment_is_hidden_and_the_prompt_still_works() {
    let session = start("zsh", FAIL);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen.contains("F>") && screen.contains("I>")
    });
    assert!(
        screen.contains("F>"),
        "the prompt did not appear: {screen:?}"
    );
    let screen = session.wait_until(Duration::from_millis(300), |screen| {
        screen.contains("FAILED-TEXT")
    });
    assert!(
        !screen.contains("FAILED-TEXT"),
        "the engine called render for a failed entry: {screen:?}"
    );
    // Use output that cannot be produced by echoing the input line.
    session.send("printf 'RESULT-%s\\n' $((6*7))");
    let screen = session.wait_until(Duration::from_secs(8), |screen| {
        screen.contains("RESULT-42")
    });
    assert!(
        screen.contains("RESULT-42"),
        "the prompt did not execute the command: {screen:?}"
    );
    let screen = session.wait_until(Duration::from_secs(8), |screen| {
        header_line(screen, "F>").is_some_and(|line| !line.contains("FAILED-TEXT"))
            && input_line(screen).is_some()
    });
    assert!(
        !header_line(&screen, "F>")
            .unwrap_or("")
            .contains("FAILED-TEXT"),
        "the failed segment was painted after the next prompt: {screen:?}"
    );
    let log = engine_log(&session.state_home);
    assert!(
        log.contains("failed"),
        "the failed computation was not logged: {log}"
    );
}

/// A failed first attempt is retried on the next prompt and then succeeds.
#[test]
fn a_failed_segment_recovers_on_the_next_prompt() {
    let session = start("zsh", RECOVER);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        screen.contains("R>") && screen.contains("I>")
    });
    assert!(
        screen.contains("R>"),
        "the prompt did not appear: {screen:?}"
    );
    let screen = session.wait_until(Duration::from_millis(300), |screen| {
        screen.contains("RECOVER#")
    });
    assert!(
        !screen.contains("RECOVER#"),
        "the failed first attempt was shown: {screen:?}"
    );
    session.send("true");
    let screen = session.wait_until(Duration::from_secs(8), |screen| {
        header_line(screen, "R>").is_some_and(|line| line.contains("RECOVER#2@"))
    });
    assert!(
        header_line(&screen, "R>").is_some_and(|line| line.contains("RECOVER#2@")),
        "the retry did not succeed: {screen:?}"
    );
    // The retry repaints the header; the input row is a prompt-time snapshot, so the next
    // prompt is the one that carries the recovered result.
    session.send("true");
    let screen = session.wait_until(Duration::from_secs(8), |screen| {
        input_line(screen).is_some_and(|line| line.contains("RECOVER#2@"))
    });
    assert!(
        input_line(&screen).is_some_and(|line| line.contains("RECOVER#2@")),
        "the input row did not use the recovered result: {screen:?}"
    );
}

/// A failure after a successful result clears the old result; the header hides immediately and
/// the next prompt's input row is empty.
#[test]
fn a_late_failure_clears_the_completed_result() {
    let session = start("zsh", LATE_FAIL);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen, "L>").is_some_and(|line| line.contains("ONCE#1@"))
    });
    assert!(
        header_line(&screen, "L>").is_some_and(|line| line.contains("ONCE#1@")),
        "the first result did not appear: {screen:?}"
    );
    session.send("true");
    // The prompt-time input snapshot still carries ONCE#1 while the second attempt is pending;
    // when it fails, the header must hide the old value.
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen, "L>").is_some_and(|line| !line.contains("ONCE#"))
    });
    assert!(
        !header_line(&screen, "L>").unwrap_or("").contains("ONCE#"),
        "the old result survived a failed refresh in the header: {screen:?}"
    );
    session.send("true");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        input_line(screen).is_some_and(|line| !line.contains("ONCE#"))
            && header_line(screen, "L>").is_some_and(|line| !line.contains("ONCE#"))
    });
    let input = input_line(&screen).unwrap_or("");
    assert!(
        !input.contains("ONCE#"),
        "the next input row still carried the cleared result: {screen:?}"
    );
    assert!(
        !header_line(&screen, "L>").unwrap_or("").contains("ONCE#"),
        "the header still carried the cleared result: {screen:?}"
    );
}

const KEYED_LAST_KNOWN: &str = r#"
version = 1

[layout]
left = [[{ text = "K>" }, { segment = "__test_async_ttl" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.__test_async_ttl.behavior]
delay-ms = 3000
ttl-ms = 60000
text = "K"
"#;

/// Returning to a previously seen cwd restores that key's last completed result while the
/// refresh is pending, then replaces it with the new computation's result. A key with no
/// remembered result stays empty while pending.
#[test]
fn returning_to_a_previous_cwd_restores_its_last_known_result() {
    let other = tempfile::tempdir().expect("temporary directory");
    let other = std::fs::canonicalize(other.path()).expect("canonical other cwd");
    let old_cwd = std::env::current_dir().expect("test cwd");
    let old_marker = format!("K#1@{}", old_cwd.display());
    let new_marker = format!("K#3@{}", old_cwd.display());
    let other_marker = format!("K#2@{}", other.display());

    let session = Session::start_with_config_and_env("zsh", KEYED_LAST_KNOWN, "P11K_OSC=633");
    let screen = session.wait_until(Duration::from_secs(15), |screen| {
        header_line(screen, "K>").is_some_and(|line| line.contains(&old_marker))
    });
    assert!(
        header_line(&screen, "K>").is_some_and(|line| line.contains(&old_marker)),
        "the first cwd result did not load: {screen:?}"
    );

    session.send(&format!("cd '{}'", other.display()));
    let screen = session.wait_until(Duration::from_secs(15), |screen| {
        header_line(screen, "K>").is_some_and(|line| line.contains(&other_marker))
    });
    assert!(
        header_line(&screen, "K>").is_some_and(|line| line.contains(&other_marker)),
        "the other cwd result did not load: {screen:?}"
    );

    // Returning to the first cwd shows its remembered result before the 3-second refresh
    // finishes. Without the per-key last-known entry, only the new result could appear.
    session.send(&format!("cd '{}'", old_cwd.display()));
    let screen = session.wait_until(Duration::from_secs(15), |screen| {
        header_line(screen, "K>").is_some_and(|line| line.contains(&old_marker))
    });
    assert!(
        header_line(&screen, "K>").is_some_and(|line| line.contains(&old_marker)),
        "the remembered result for the previous cwd was not restored: {screen:?}"
    );
    let screen = session.wait_until(Duration::from_secs(15), |screen| {
        header_line(screen, "K>").is_some_and(|line| line.contains(&new_marker))
    });
    assert!(
        header_line(&screen, "K>").is_some_and(|line| line.contains(&new_marker)),
        "the refresh result did not replace the remembered result: {screen:?}"
    );
    assert!(
        !header_line(&screen, "K>")
            .unwrap_or("")
            .contains(&old_marker),
        "the stale result stayed after the refresh completed: {screen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
}

/// Changing the cwd while a computation is in flight drops the old result and the new prompt
/// shows only the result for its own directory.
#[test]
fn changing_cwd_drops_the_old_async_result() {
    let old_cwd = std::env::current_dir().expect("test cwd");
    let old_marker = format!("ASYNC@{}", old_cwd.display());
    let session = start("zsh", BASIC);
    let raw_path = session.state_home.join("raw-stale");
    session.record_output(&raw_path);
    session.wait_until(Duration::from_secs(2), |_| raw_path.exists());
    assert!(raw_path.exists(), "tmux did not start the output recorder");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen, "H>").is_some_and(|line| line.contains("LOADING"))
    });
    assert!(
        header_line(&screen, "H>").is_some_and(|line| line.contains("LOADING")),
        "the first prompt did not load: {screen:?}"
    );
    let tmp = std::fs::canonicalize("/tmp").expect("canonical temp dir");
    let tmp = tmp.display().to_string();
    session.send(&format!("cd {tmp}"));
    let marker = format!("ASYNC@{tmp}");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen, "H>").is_some_and(|line| line.contains(&marker))
    });
    let header = header_line(&screen, "H>").unwrap_or("");
    assert!(
        header.contains(&marker),
        "the new cwd result did not appear: {screen:?}"
    );
    assert!(
        !header.contains(&old_marker),
        "the old cwd result was painted after the cwd changed: {screen:?}"
    );
    // The raw recorder is a second path from the screen; wait for the new result there too.
    // Raw output is monotonic, so once the new marker is recorded any earlier stale marker
    // would already be in the file.
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(10), |raw| {
        raw.contains(&marker)
    });
    assert!(
        raw.contains(&marker),
        "the new cwd result did not reach the raw recorder: {raw:?}"
    );
    assert!(
        !raw.contains(&old_marker),
        "the old cwd result was emitted at some point after the cwd changed: {raw:?}"
    );
}

/// The fast behavior's timer produces a second result while the slow behavior is still pending.
/// The deterministic "two workers" proof is the runtime unit test; this checks the same property
/// through a real prompt with a short TTL timer.
#[test]
fn independent_async_segments_do_not_block_each_other() {
    let gate_dir = tempfile::tempdir().expect("gate tempdir");
    let gate = gate_dir.path().join("gate");
    let env = format!("P11K_OSC=633 P11K_TEST_ASYNC_GATE='{}'", gate.display());
    let session = Session::start_with_config_and_env("zsh", INDEPENDENT, &env);
    let screen = session.wait_until(Duration::from_secs(8), |screen| {
        header_line(screen, "H>").is_some_and(|line| line.contains("FAST#2@"))
    });
    let header = header_line(&screen, "H>").unwrap_or("");
    assert!(
        header.contains("FAST#2@"),
        "the fast segment's timer did not run while the slow one was pending: {screen:?}"
    );
    assert!(
        !header.contains("SLOW@"),
        "the slow segment should still be pending: {screen:?}"
    );
    std::fs::write(&gate, "go").expect("release slow gate");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen, "H>").is_some_and(|line| line.contains("SLOW@"))
    });
    assert!(
        header_line(&screen, "H>").is_some_and(|line| line.contains("SLOW@")),
        "the slow segment never finished: {screen:?}"
    );
}

/// An asynchronous segment used only in the input row never paints a header; its result appears
/// in the next prompt's input row.
#[test]
fn input_only_async_segment_uses_the_next_prompt_snapshot() {
    let session = start("zsh", INPUT_ONLY);
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen, "HONLY>").is_some() && input_line(screen).is_some()
    });
    assert!(
        header_line(&screen, "HONLY>").is_some(),
        "the static header did not appear: {screen:?}"
    );
    assert!(
        !screen.contains("INONLY@"),
        "the input-only async result was painted: {screen:?}"
    );
    let screen = session.wait_until(Duration::from_millis(700), |screen| {
        screen.contains("INONLY@")
    });
    assert!(
        !screen.contains("INONLY@"),
        "the input-only async result appeared without a new prompt: {screen:?}"
    );
    session.send("true");
    let screen = session.wait_until(Duration::from_secs(8), |screen| {
        input_line(screen).is_some_and(|line| line.contains("INONLY@"))
    });
    assert!(
        input_line(&screen).is_some_and(|line| line.contains("INONLY@")),
        "the next prompt did not use the input-only result: {screen:?}"
    );
    assert!(
        header_line(&screen, "HONLY>").is_some_and(|line| !line.contains("INONLY@")),
        "the input-only result appeared in the header: {screen:?}"
    );
}

/// A fast plain-bash fallback command must not leave the next prompt in the Running phase: its
/// PS0 command-start marker can overtake the next announce, and generation matching keeps it from
/// being attributed to the new prompt. A TTL timer must still repaint the header while the next
/// prompt is editable.
#[test]
fn a_fast_fallback_command_keeps_the_next_prompt_editable() {
    let session =
        Session::start_with_config_env_rc("bash", TTL, "P11K_OSC=633", "bash_preexec_imported=1\n");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen, "T>").is_some_and(|line| line.contains("TICK#"))
    });
    let count = |screen: &str| -> Option<u64> {
        let line = header_line(screen, "T>")?;
        let rest = line.split("TICK#").nth(1)?;
        rest.chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .ok()
    };
    let before = count(&screen).expect("initial TICK attempt");
    session.send("true");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        input_line(screen).is_some_and(|line| line.contains("TICK#"))
    });
    assert!(
        input_line(&screen).is_some_and(|line| line.contains("TICK#")),
        "the next prompt did not return with the input snapshot: {screen:?}"
    );
    session.send_text("echo x");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        input_line(screen).is_some_and(|line| line.contains("echo x"))
            && count(screen).is_some_and(|attempt| attempt > before)
    });
    assert!(
        count(&screen).is_some_and(|attempt| attempt > before),
        "the next prompt was not editable after the fast fallback command: {screen:?}"
    );
    assert!(
        input_line(&screen).is_some_and(|line| line.contains("echo x")),
        "the TTL repaint did not preserve the typed buffer: {screen:?}"
    );
}

/// Commands accepted without an Enter byte (pwsh Ctrl-O and the plain-bash PS0 fallback) must
/// leave the editable prompt phase before a TTL timer fires; the header must not repaint over
/// command output, and the next prompt shows the refreshed result.
#[test]
fn command_accept_paths_suppress_async_timers() {
    let cases: [(&str, Option<&str>, &str); 2] = [
        ("pwsh", None, "PWSH-DONE"),
        ("bash", Some("bash_preexec_imported=1\n"), "BASH-DONE"),
    ];
    for (shell, rc, done) in cases {
        let session = match rc {
            Some(rc) => Session::start_with_config_env_rc(shell, TTL, "P11K_OSC=633", rc),
            None => Session::start_with_config_and_env(shell, TTL, "P11K_OSC=633"),
        };
        let screen = session.wait_until(Duration::from_secs(12), |screen| {
            header_line(screen, "T>").is_some_and(|line| line.contains("TICK#"))
                && input_line(screen).is_some()
        });
        let first = header_line(&screen, "T>")
            .and_then(|line| line.split("TICK#").nth(1))
            .and_then(|rest| {
                rest.chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>()
                    .parse::<u64>()
                    .ok()
            })
            .expect("initial TICK attempt");
        session.send_text(&format!("sleep 1.2; echo {done}"));
        session.send_key("C-o");
        let during_attempt = |screen: &str| -> Option<u64> {
            header_line(screen, "T>")
                .and_then(|line| line.split("TICK#").nth(1))
                .and_then(|rest| {
                    rest.chars()
                        .take_while(char::is_ascii_digit)
                        .collect::<String>()
                        .parse::<u64>()
                        .ok()
                })
        };
        // The command sleeps 1.2 s and the TTL is 1 s. If the accepted command failed to
        // suppress the timer, the header changes before `done`; otherwise `done` arrives first
        // with the header still on the first attempt. No fixed observation window is needed.
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            during_attempt(screen).is_some_and(|attempt| attempt != first)
                || screen.lines().any(|line| line.trim() == done)
        });
        let during = header_line(&screen, "T>")
            .and_then(|line| line.split("TICK#").nth(1))
            .and_then(|rest| {
                rest.chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>()
                    .parse::<u64>()
                    .ok()
            })
            .unwrap_or(0);
        assert_eq!(
            during, first,
            "{shell}: a TTL timer repainted the header while the command was running: {screen:?}"
        );
        assert!(
            screen.lines().any(|line| line.trim() == done),
            "{shell}: the command did not finish before the probe ended: {screen:?}"
        );
        let screen = session.wait_until(Duration::from_secs(10), |screen| {
            input_line(screen).is_some_and(|line| line.contains("TICK#"))
        });
        assert!(
            input_line(&screen).is_some_and(|line| line.contains("TICK#")),
            "{shell}: the next prompt did not use the timer result: {screen:?}"
        );
    }
}

const ENV_KEY: &str = r#"
version = 1

[layout]
left = [[{ text = "H>" }, { segment = "__test_async" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[segments.__test_async.behavior]
delay-ms = 30
text = "ASYNCENV"
env = "P11K_TEST_ENV"
"#;

/// The async key and the worker computation both read the prompt-time environment snapshot:
/// an export changes the key, recomputes, and the header shows the new value; an unset clears it
/// even though the engine started with a value.
#[test]
fn async_key_and_compute_see_the_prompt_environment() {
    // The result includes the full cwd before the environment value. Size the pane before the
    // engine starts so the first header is never clipped and no later resize is needed.
    let session = Session::start_with_config_env_and_size(
        "zsh",
        ENV_KEY,
        "P11K_OSC=633 P11K_TEST_ENV=initial",
        220,
        24,
    );
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen, "H>").is_some_and(|line| line.contains("P11K_TEST_ENV=initial"))
    });
    assert!(
        header_line(&screen, "H>").is_some_and(|line| line.contains("P11K_TEST_ENV=initial")),
        "the async result did not use the initial prompt snapshot; screen: {screen:?}"
    );

    session.send("export P11K_TEST_ENV=changed");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen, "H>").is_some_and(|line| line.contains("P11K_TEST_ENV=changed"))
    });
    assert!(
        header_line(&screen, "H>").is_some_and(|line| line.contains("P11K_TEST_ENV=changed")),
        "the async result did not recompute from the changed prompt snapshot; screen: {screen:?}"
    );

    session.send("unset P11K_TEST_ENV");
    let screen = session.wait_until(Duration::from_secs(10), |screen| {
        header_line(screen, "H>").is_some_and(|line| {
            line.contains("P11K_TEST_ENV=")
                && !line.contains("P11K_TEST_ENV=initial")
                && !line.contains("P11K_TEST_ENV=changed")
        })
    });
    assert!(
        header_line(&screen, "H>").is_some_and(|line| {
            line.contains("P11K_TEST_ENV=")
                && !line.contains("P11K_TEST_ENV=initial")
                && !line.contains("P11K_TEST_ENV=changed")
        }),
        "the async result kept the startup value after unset; screen: {screen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
}
