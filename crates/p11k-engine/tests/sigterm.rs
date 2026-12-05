//! A SIGTERM must be caught after raw mode is entered.
//!
//! The engine installs its handler before `RawMode::enter`. To prove the ordering, stop the
//! engine right after `RawMode::enter` returns, send SIGTERM while it is stopped, then continue.
//! A handler installed before raw mode catches the signal, restores the pty and exits with 143.
//! The old ordering (raw mode first) is killed by the default action and never reaches the
//! assertion.

#![cfg(target_os = "linux")]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{assert_on_path, socket_name, tmux};

struct Cleanup {
    socket: String,
    root: PathBuf,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = tmux(&self.socket, &["kill-server"]);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn write(path: &Path, content: &str) {
    std::fs::write(path, content)
        .unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
}

fn tty_state(tty: &str) -> String {
    let output = Command::new("stty")
        .args(["-F", tty, "-g"])
        .output()
        .expect("run stty");
    assert!(
        output.status.success(),
        "stty failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[test]
fn a_sigterm_after_raw_mode_is_caught() {
    assert_on_path("gdb");
    assert_on_path("tmux");
    assert_on_path("zsh");
    assert_on_path("timeout");
    assert_on_path("stty");

    let socket = socket_name();
    let root = std::env::temp_dir().join(format!("p11k-sigterm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("test directory");
    let cleanup = Cleanup {
        socket: socket.clone(),
        root: root.clone(),
    };

    let home = root.join("home");
    let state = root.join("state");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(&state).expect("state");
    write(&home.join(".zshrc"), "");
    write(&root.join("empty.rc"), "");

    let pane = tmux(
        &socket,
        &[
            "new-session",
            "-d",
            "-P",
            "-F",
            "#{pane_tty}",
            "-s",
            "sigterm",
            "-x",
            "80",
            "-y",
            "24",
            "sleep",
            "30",
        ],
    );
    assert!(
        pane.status.success(),
        "tmux new-session failed: {}",
        String::from_utf8_lossy(&pane.stderr)
    );
    let tty = String::from_utf8_lossy(&pane.stdout).trim().to_string();
    assert!(tty.starts_with("/dev/pts/"), "unexpected pane tty: {tty}");
    let before = tty_state(&tty);

    let script = root.join("gdb.cmd");
    write(
        &script,
        &format!(
            "\
set pagination off
set confirm off
set inferior-tty {tty}
handle SIGTERM nostop noprint pass
break p11k_engine::pty::RawMode::enter
run --shell zsh
finish
python
import os, signal
os.kill(gdb.selected_inferior().pid, signal.SIGTERM)
end
continue
python
try:
    print(\"P11K_EXIT\", int(gdb.parse_and_eval(\"$_exitcode\")))
except Exception as error:
    print(\"P11K_EXIT_ERROR\", error)
end
quit
"
        ),
    );

    let output = Command::new("timeout")
        .args([
            "20s",
            "gdb",
            "-batch",
            "-x",
            script.to_str().expect("script path"),
            "--args",
            env!("CARGO_BIN_EXE_p11k"),
        ])
        .env("HOME", &home)
        .env("XDG_STATE_HOME", &state)
        .env("P11K_USER_RC", root.join("empty.rc"))
        .env("P11K_LOG", "info")
        .env("TERM", "screen")
        .env_remove("P11K_ENGINE")
        .output()
        .expect("run gdb");

    let after = tty_state(&tty);
    drop(cleanup);

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    assert!(
        output.status.success(),
        "gdb failed or timed out: {combined}"
    );
    assert!(
        combined.contains("P11K_EXIT 143"),
        "SIGTERM was not caught after raw mode: {combined}"
    );
    assert!(
        !combined.contains("P11K_EXIT_ERROR"),
        "the engine did not exit cleanly: {combined}"
    );
    assert_eq!(
        before, after,
        "the pty termios changed across the SIGTERM: before={before:?} after={after:?}"
    );
}
