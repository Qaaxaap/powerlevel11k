mod common;

use std::time::Duration;

use common::*;

#[test]
fn a_recursive_launch_reports_and_exits() {
    let session = Session::start_with_env("P11K_ENGINE=1 SHELL=/bin/sh");

    let seen = session.screen_until("recursive launch detected", 1, Duration::from_secs(10));
    assert!(
        seen.contains("recursive launch detected"),
        "the recursive launch was not reported; screen: {seen:?}"
    );
    assert!(
        seen.contains("shell rc"),
        "the hint should name the shell rc; screen: {seen:?}"
    );
    assert!(
        !seen.contains("--shell sh"),
        "the hint must not suggest a --shell value clap rejects; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(5)),
        "the fallback shell did not exit; screen: {:?}",
        session.screen()
    );
}

#[test]
fn the_recursion_fallback_drops_env() {
    let env_file = std::env::temp_dir().join(format!("p11k-env-{}", std::process::id()));
    std::fs::write(&env_file, "echo ENV-LEAK > \"$HOME/env-leak\"\n").unwrap();

    let session = Session::start_with_env(&format!(
        "P11K_ENGINE=1 SHELL=dash ENV={}",
        env_file.display()
    ));
    let seen = session.screen_until("recursive launch detected", 1, Duration::from_secs(10));
    assert!(
        seen.contains("recursive launch detected"),
        "the recursive launch was not reported; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(5)),
        "the fallback shell did not exit; screen: {:?}",
        session.screen()
    );
    assert!(
        !session.state_home.join("home/env-leak").exists(),
        "the clean shell inherited ENV and sourced it"
    );

    let _ = std::fs::remove_file(&env_file);
}

#[test]
fn the_engine_clears_the_recursion_marker() {
    let session = Session::start(Some("zsh"));
    session.screen_until("❯", 1, Duration::from_secs(10));

    session.send("printf 'MARKER:%s\\n' \"${P11K_ENGINE-unset}\"");
    let seen = session.screen_until("MARKER:unset", 1, Duration::from_secs(5));
    assert!(
        seen.contains("MARKER:unset"),
        "the prompt hook did not clear P11K_ENGINE; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
}
