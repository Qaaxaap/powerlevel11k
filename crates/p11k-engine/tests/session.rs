mod common;

use std::time::Duration;

use common::*;

#[test]
fn a_clean_exit_removes_the_run_directory() {
    let session = Session::start(Some("zsh"));
    session.screen_until("❯", 1, Duration::from_secs(10));

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );

    let state = session.state_home.join("p11k");
    let runs = std::fs::read_dir(&state)
        .expect("read the state directory")
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("run-"))
        .count();
    assert_eq!(runs, 0, "a clean exit left a run directory behind");
}

#[test]
fn an_unwritable_state_dir_still_starts_a_shell() {
    let session = Session::start_with_env("XDG_STATE_HOME=/proc");

    // The warning is printed before the fallback shell starts. Wait for all of it before typing:
    // input that arrives first can share its line and wrap the message at the pane edge.
    let warning = session.wait_until(Duration::from_secs(10), |screen| {
        screen.replace('\n', "").contains("without the p11k prompt")
    });
    assert!(
        warning
            .replace('\n', "")
            .contains("without the p11k prompt"),
        "an unwritable state directory should explain the fallback; screen: {warning:?}"
    );

    session.send(&format!("echo {MARKER}"));
    let seen = session.screen_until(MARKER, 2, Duration::from_secs(5));
    assert!(
        seen.matches(MARKER).count() >= 2,
        "the fallback shell did not round-trip; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(5)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
}
