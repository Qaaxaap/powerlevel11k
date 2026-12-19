//! Regression for test environment isolation. The test harness must not inherit the developer's
//! p11k or VS Code session variables; otherwise a login zsh reads .zlogin/.zlogout from the real
//! HOME or a stray `P11K_OSC`/`TERM_PROGRAM` changes the protocol under test.

mod common;

use std::process::Command;
use std::time::Duration;

use common::*;

/// Run the helper test in a child process that carries the kind of environment a developer's
/// p11k/VSCodium terminal exports.
#[test]
fn leaked_parent_environment_is_isolated() {
    let exe = std::env::current_exe().expect("test binary path");
    let output = Command::new(exe)
        .args(["--exact", "helper_environment_is_isolated"])
        .env("P11K_ENGINE", "1")
        .env("P11K_ZDOTDIR", "/nonexistent/p11k-zdotdir")
        .env("P11K_OSC", "633")
        .env("P11K_ACK", "/nonexistent/p11k-ack")
        .env("P11K_ANNOUNCE", "/nonexistent/p11k-announce")
        .env("ZDOTDIR", "/nonexistent/zdotdir")
        .env("USER_ZDOTDIR", "/nonexistent/user-zdotdir")
        .env("TERM_PROGRAM", "vscode")
        .env("VSCODE_INJECTION", "1")
        .env("VSCODE_NONCE", "leaked-nonce")
        .output()
        .expect("run the isolation helper");
    assert!(
        output.status.success(),
        "the helper failed under a leaked parent environment\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A login zsh started through the harness must see the isolated HOME and the default 133
/// protocol even when the parent process exports p11k/VSCodium variables.
#[test]
fn helper_environment_is_isolated() {
    let session = Session::start_login(
        "zsh",
        &[
            (".zprofile", "echo profile >> \"$HOME/p11k-log\"\n"),
            (".zlogin", "echo login >> \"$HOME/p11k-log\"\n"),
            (".zlogout", "echo logout >> \"$HOME/p11k-log\"\n"),
        ],
    );
    let seen = session.wait_until(Duration::from_secs(10), |screen| screen.contains("❯"));
    assert!(
        seen.contains("❯"),
        "the login shell did not prompt: {seen:?}"
    );

    let raw_path = session.state_home.join("raw-isolation");
    session.record_output(&raw_path);
    std::thread::sleep(Duration::from_millis(100));
    session.send("true");
    let raw = session.wait_for_raw_output(&raw_path, Duration::from_secs(10), |raw| {
        raw.matches("D;0").count() >= 1
    });
    assert!(
        raw.matches("D;0").count() >= 1,
        "the command did not finish: {raw:?}"
    );
    assert!(
        raw.contains("\x1b]133;"),
        "133 markers were not used under the default protocol: {raw:?}"
    );
    assert!(
        !raw.contains("\x1b]633;"),
        "the leaked P11K_OSC/TERM_PROGRAM/VSCODE_* selected 633: {raw:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit"
    );
    let log = std::fs::read_to_string(session.state_home.join("home/p11k-log"))
        .expect("the login files wrote the marker");
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        ["profile", "login", "logout"],
        "the leaked P11K_ZDOTDIR/ZDOTDIR changed where login files were read"
    );
}
