mod common;

use std::time::Duration;

use common::*;

#[test]
fn a_clean_exit_removes_the_session_directory() {
    let session = Session::start(Some("zsh"));
    let prompt = session.screen_until("❯", 1, Duration::from_secs(10));
    assert!(
        prompt.contains('❯'),
        "the zsh prompt did not appear: {prompt:?}"
    );

    session.send("echo P11K_ENV_MARK=$P11K_ENV");
    let screen = session.wait_for_prompt_after(Duration::from_secs(10), |line| {
        line.contains("P11K_ENV_MARK=/")
    });
    assert!(
        screen.contains("P11K_ENV_MARK=/"),
        "the shell did not report P11K_ENV: {screen:?}"
    );
    let path = screen
        .lines()
        .find_map(|line| {
            let (_, rest) = line.split_once("P11K_ENV_MARK=")?;
            let rest = rest.trim();
            rest.starts_with('/').then(|| rest.to_owned())
        })
        .expect("the shell reported P11K_ENV");
    let env_path = std::path::Path::new(&path);
    let dir = env_path.parent().expect("parent of P11K_ENV");
    assert!(
        dir.is_dir(),
        "the session directory should exist while the engine runs: {}",
        dir.display()
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
    assert!(
        !dir.exists(),
        "a clean exit left the session directory behind: {}",
        dir.display()
    );
}

#[test]
fn an_unusable_session_directory_still_starts_a_shell() {
    // XDG_RUNTIME_DIR is rejected by the runtime-directory check and TMPDIR cannot hold the
    // fallback session directory. The engine must report the fallback and start a clean shell.
    let session = Session::start_with_env("TMPDIR=/proc XDG_RUNTIME_DIR=/proc");

    // The warning is printed before the fallback shell starts. Wait for all of it before typing:
    // input that arrives first can share its line and wrap the message at the pane edge.
    let warning = session.wait_until(Duration::from_secs(10), |screen| {
        screen.replace('\n', "").contains("without the p11k prompt")
    });
    assert!(
        warning
            .replace('\n', "")
            .contains("without the p11k prompt"),
        "an unusable session directory should explain the fallback; screen: {warning:?}"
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
