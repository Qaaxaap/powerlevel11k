//! A program that stops reading stdin must not block the engine loop.

#![cfg(feature = "test-segments")]

mod common;

use std::time::{Duration, Instant};

use common::*;
use rustix::process::{Pid, Signal, kill_process};

#[test]
fn blocked_pty_writer_keeps_sigterm_responsive() {
    let session = Session::start(Some("zsh"));
    let prompt = session.screen_until("❯", 1, Duration::from_secs(10));
    assert!(
        prompt.contains('❯'),
        "the zsh prompt did not appear: {prompt:?}"
    );

    session.send("printf 'BACKPRESSURE_STARTED\\n'; sleep 30");
    let started = session.wait_until(Duration::from_secs(10), |screen| {
        screen.contains("BACKPRESSURE_STARTED")
    });
    assert!(
        started.contains("BACKPRESSURE_STARTED"),
        "the foreground command did not start: {started:?}"
    );

    // The foreground sleep never reads the pty. This paste is much larger than the pty input
    // buffer, so a blocking write would park the engine in write_all before it can poll SIGTERM.
    let chunk = "x".repeat(4096);
    for _ in 0..16 {
        session.send_text(&chunk);
    }
    // Wait until the paste has reached the pty input buffer and the echoed output has settled.
    // At that point the engine has hit backpressure from the foreground sleep.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut previous = None;
    loop {
        let count = session.screen_with_history().matches('x').count();
        if count >= 1000 && previous == Some(count) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the paste did not reach the pty input buffer: {count} echoed bytes"
        );
        previous = Some(count);
        std::thread::sleep(Duration::from_millis(50));
    }

    let pid = Pid::from_raw(session.engine_pid() as i32).expect("valid engine pid");
    kill_process(pid, Signal::TERM).expect("send SIGTERM to the engine");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "engine did not exit after SIGTERM while the pty was blocked: {:?}",
        session.screen()
    );
}
