mod common;

use std::time::Duration;

use common::*;

const CONFIG: &str = r#"
version = 1

[layout]
left = [[{ text = "TERM-HEADER:" }, "dir"]]
right = []
"#;

#[test]
fn bash_starts_with_a_degraded_terminal_and_still_works() {
    let session = Session::start_with_term_with_config("bash", "dumb", CONFIG);

    let seen = session.screen_until("no usable terminfo entry", 1, Duration::from_secs(10));
    assert!(
        seen.contains("terminal type \"dumb\""),
        "the warning did not name the degraded TERM; screen: {seen:?}"
    );

    let seen = session.screen_until("TERM-HEADER:", 1, Duration::from_secs(10));
    assert!(
        seen.contains("TERM-HEADER:"),
        "the header was not drawn after the warning; screen: {seen:?}"
    );

    let seen = session.screen_until("❯", 1, Duration::from_secs(10));
    assert!(
        seen.contains("❯"),
        "the shell did not reach its prompt; screen: {seen:?}"
    );

    session.send("echo TERM-DEGRADED");
    let seen = session.screen_until("TERM-DEGRADED", 2, Duration::from_secs(5));
    assert!(
        seen.contains("TERM-DEGRADED"),
        "the shell did not run a command; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
}
