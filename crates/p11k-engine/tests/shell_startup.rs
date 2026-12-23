mod common;

use std::time::Duration;

use common::*;

#[test]
fn round_trips_in_every_supported_shell() {
    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let session = Session::start(Some(shell));

        // pwsh loads a .NET runtime and PSReadLine before its first prompt. Typing earlier loses
        // the Enter key, so the next line is appended to the unfinished command.
        let seen = session.screen_until("❯", 1, Duration::from_secs(10));
        assert!(
            seen.contains("❯"),
            "{shell}: the prompt did not appear; screen: {seen:?}"
        );

        session.send(&format!("echo {MARKER}"));
        // The command echo and its output are two separate occurrences on the rendered screen.
        let seen = session.screen_until(MARKER, 2, Duration::from_secs(10));
        assert!(
            seen.matches(MARKER).count() >= 2,
            "{shell}: the command did not round-trip; screen: {seen:?}"
        );
        let ready =
            session.wait_for_prompt_after(Duration::from_secs(10), |line| line.trim() == MARKER);
        assert!(
            ready.lines().any(|line| line.trim_start().starts_with('❯')),
            "{shell}: the next prompt did not appear; screen: {ready:?}"
        );

        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: the engine did not exit after `exit`; screen: {:?}",
            session.screen()
        );

        let log = engine_log(&session.state_home);
        assert!(log.contains("engine exit"), "{shell}: log: {log:?}");
    }
}

#[test]
fn an_unusable_shell_falls_back_to_sh_with_a_warning() {
    let session = Session::start(None);

    session.send(&format!("echo {MARKER}"));
    let seen = session.screen_until(MARKER, 2, Duration::from_secs(5));
    assert!(
        seen.matches(MARKER).count() >= 2,
        "the unknown shell did not round-trip; screen: {seen:?}"
    );
    let seen = session.screen();
    let flat = seen.replace('\n', "");
    assert!(
        flat.contains("gunmu") && flat.contains("/bin/sh") && flat.contains("is not executable"),
        "the fallback warning did not name both shells and the reason; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(5)),
        "the engine did not exit after `exit`; screen: {:?}",
        session.screen()
    );

    let log = engine_log(&session.state_home);
    assert!(log.contains("engine exit"), "log: {log:?}");
}

#[test]
fn an_unknown_but_executable_shell_starts_itself() {
    let session = Session::start_with_env("SHELL=/bin/sh");

    session.send(&format!("echo {MARKER}"));
    let seen = session.screen_until(MARKER, 2, Duration::from_secs(5));
    assert!(
        seen.matches(MARKER).count() >= 2,
        "the unknown shell did not round-trip; screen: {seen:?}"
    );
    let seen = session.screen();
    let flat = seen.replace('\n', "");
    assert!(
        flat.contains("/bin/sh") && flat.contains("is not one of"),
        "the unknown-shell warning did not name /bin/sh; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(5)),
        "the engine did not exit after `exit`; screen: {:?}",
        session.screen()
    );
}

#[test]
fn an_empty_shell_falls_back_with_a_warning() {
    let session = Session::start_with_env("SHELL=");

    session.send(&format!("echo {MARKER}"));
    let seen = session.screen_until(MARKER, 2, Duration::from_secs(5));
    assert!(
        seen.matches(MARKER).count() >= 2,
        "the fallback shell did not round-trip; screen: {seen:?}"
    );
    assert!(
        session.screen().contains("$SHELL is not set"),
        "an empty $SHELL should explain the fallback; screen: {:?}",
        session.screen()
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(5)),
        "the engine did not exit after `exit`; screen: {:?}",
        session.screen()
    );
}

/// `$SHELL` is a path that is not on PATH. The engine has to start that path, not `zsh` from PATH.
#[test]
fn the_requested_shell_path_is_started() {
    let dir = std::env::temp_dir().join(format!("p11k-custom-shell-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("zsh");
    std::fs::write(
        &script,
        "#!/bin/sh\nprintf 'p11k-custom-shell\\n'\nexec /bin/sh\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let session = Session::start_with_env(&format!("SHELL={}", script.display()));

    let seen = session.screen_until("p11k-custom-shell", 1, Duration::from_secs(5));
    assert!(
        seen.contains("p11k-custom-shell"),
        "the engine did not start the $SHELL path; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(5)),
        "the engine did not exit after `exit`; screen: {:?}",
        session.screen()
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// A user rc that resets the prompt on every precmd must not replace the placeholder prompt.
#[test]
fn the_prompt_survives_a_user_precmd() {
    for (shell, rc) in [
        ("zsh", "precmd() { PROMPT='user> ' }\n"),
        ("bash", "PROMPT_COMMAND='PS1=\"user$ \"'\n"),
    ] {
        let session = Session::start_with_rc(Some(shell), Some(rc));

        let seen = session.screen_until("❯", 1, Duration::from_secs(10));
        assert!(
            seen.contains("❯"),
            "{shell}: the p11k prompt did not appear; screen: {seen:?}"
        );
        assert!(
            !seen.contains("user>") && !seen.contains("user$ "),
            "{shell}: the user precmd replaced the prompt; screen: {seen:?}"
        );

        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: the engine did not exit; screen: {:?}",
            session.screen()
        );
    }
}
