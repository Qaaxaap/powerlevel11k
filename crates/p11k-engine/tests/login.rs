mod common;

use std::time::Duration;

use common::*;

/// A login shell reads the user's .zprofile, .zlogin and .zlogout once, in that order.
#[test]
fn login_shell_reads_profile_login_and_logout() {
    let session = Session::start_login(
        "zsh",
        &[
            (".zprofile", "echo profile >> \"$HOME/p11k-log\"\n"),
            (".zlogin", "echo login >> \"$HOME/p11k-log\"\n"),
            (".zlogout", "echo logout >> \"$HOME/p11k-log\"\n"),
        ],
    );

    let seen = session.screen_until("❯", 1, Duration::from_secs(10));
    assert!(
        seen.contains("❯"),
        "the login shell did not prompt; screen: {seen:?}"
    );

    // Round-trip one command so pwsh has switched PSReadLine back to raw mode before `exit`;
    // a prompt on screen alone can precede the line editor accepting Enter.
    session.send("echo LOGIN-READY");
    let ready =
        session.wait_for_prompt_after(Duration::from_secs(10), |line| line.contains("LOGIN-READY"));
    assert!(
        ready.lines().any(|line| line.trim_start().starts_with('❯')),
        "the login shell did not return to a prompt; screen: {ready:?}"
    );
    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );

    let log = std::fs::read_to_string(session.state_home.join("home/p11k-log"))
        .expect("the login files wrote the marker");
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        ["profile", "login", "logout"],
        "unexpected login file order"
    );
}

/// A login bash reads .bash_profile and .bash_logout. The profile sources the engine rc through
/// P11K_RC, because bash does not read --rcfile in login mode.
#[test]
fn login_bash_loads_the_engine_rc_from_the_profile() {
    let session = Session::start_login(
        "bash",
        &[
            (
                ".bash_profile",
                "echo profile >> \"$HOME/p11k-log\"\n[[ -r \"${P11K_RC:-}\" ]] && source \"$P11K_RC\"\n",
            ),
            (".bash_logout", "echo logout >> \"$HOME/p11k-log\"\n"),
        ],
    );

    let seen = session.screen_until("❯", 1, Duration::from_secs(10));
    assert!(
        seen.contains("❯"),
        "the login bash did not load the engine prompt; screen: {seen:?}"
    );

    // Round-trip one command so pwsh has switched PSReadLine back to raw mode before `exit`;
    // a prompt on screen alone can precede the line editor accepting Enter.
    session.send("echo LOGIN-READY");
    let ready =
        session.wait_for_prompt_after(Duration::from_secs(10), |line| line.contains("LOGIN-READY"));
    assert!(
        ready.lines().any(|line| line.trim_start().starts_with('❯')),
        "the login shell did not return to a prompt; screen: {ready:?}"
    );
    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );

    let log = std::fs::read_to_string(session.state_home.join("home/p11k-log"))
        .expect("the login files wrote the marker");
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        ["profile", "logout"],
        "unexpected bash login file order"
    );
}

/// A login pwsh runs /etc/profile and ~/.profile through /bin/sh, then the template sets prompt.
#[test]
fn login_pwsh_runs_the_unix_profile() {
    let session = Session::start_login(
        "pwsh",
        &[(".profile", "echo profile >> \"$HOME/p11k-log\"\n")],
    );

    let seen = session.screen_until("❯", 1, Duration::from_secs(10));
    assert!(
        seen.contains("❯"),
        "the login pwsh did not load the engine prompt; screen: {seen:?}"
    );

    // Round-trip one command so pwsh has switched PSReadLine back to raw mode before `exit`;
    // a prompt on screen alone can precede the line editor accepting Enter.
    session.send("echo LOGIN-READY");
    let ready =
        session.wait_for_prompt_after(Duration::from_secs(10), |line| line.contains("LOGIN-READY"));
    assert!(
        ready.lines().any(|line| line.trim_start().starts_with('❯')),
        "the login shell did not return to a prompt; screen: {ready:?}"
    );
    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );

    let log = std::fs::read_to_string(session.state_home.join("home/p11k-log"))
        .expect("the unix profile wrote the marker");
    assert!(
        log.contains("profile"),
        "unexpected pwsh login log: {log:?}"
    );
}

/// fish loads the user config in login mode, then --init-command installs the engine prompt.
#[test]
fn login_fish_loads_the_user_config_and_the_prompt() {
    let session = Session::start_login(
        "fish",
        &[(
            ".config/fish/config.fish",
            "echo fish-login >> \"$HOME/p11k-log\"\n",
        )],
    );

    let seen = session.screen_until("❯", 1, Duration::from_secs(10));
    assert!(
        seen.contains("❯"),
        "the login fish did not load the engine prompt; screen: {seen:?}"
    );

    // Round-trip one command so pwsh has switched PSReadLine back to raw mode before `exit`;
    // a prompt on screen alone can precede the line editor accepting Enter.
    session.send("echo LOGIN-READY");
    let ready =
        session.wait_for_prompt_after(Duration::from_secs(10), |line| line.contains("LOGIN-READY"));
    assert!(
        ready.lines().any(|line| line.trim_start().starts_with('❯')),
        "the login shell did not return to a prompt; screen: {ready:?}"
    );
    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );

    let log = std::fs::read_to_string(session.state_home.join("home/p11k-log"))
        .expect("the fish config wrote the marker");
    assert!(
        log.contains("fish-login"),
        "unexpected fish login log: {log:?}"
    );
}
