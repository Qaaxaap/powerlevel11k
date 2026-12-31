//! A SIGTERM must be caught after raw mode is entered.
//!
//! The engine installs its handler before `RawMode::enter`. To prove the ordering, the test
//! starts the engine with the test-only `P11K_TEST_RAW_READY` hook, which runs immediately after
//! raw mode is entered and stops the process. The test sends SIGTERM while the process is
//! stopped, resumes it, and checks that the handler restores the pty and exits with 143. A
//! handler installed after raw mode would die from the default signal action and never restore
//! the terminal.
//!
//! The hook lives behind the `test-segments` feature and is absent from release builds. It
//! replaces the former gdb script, so the same ordering is exercised on Linux and macOS.

#![cfg(feature = "test-segments")]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::{assert_on_path, socket_name, tmux};
use rustix::process::{Pid, Signal, kill_process};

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

fn termios_state(tty: &str) -> String {
    // Open the tty as stdin and use `stty -g` without a device flag. GNU and BSD stty both read
    // the terminal from stdin, and their device flags differ (`-F` vs `-f`).
    let device = std::fs::File::open(tty).unwrap_or_else(|error| panic!("open {tty}: {error}"));
    let output = Command::new("stty")
        .arg("-g")
        .stdin(std::process::Stdio::from(device))
        // A controlled environment; stty does not need the developer's variables.
        .env_clear()
        .env("PATH", std::env::var_os("PATH").expect("PATH is set"))
        .output()
        .expect("run stty");
    assert!(
        output.status.success(),
        "stty failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let state = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    #[cfg(target_os = "macos")]
    let state = without_pendin(state);
    state
}

/// macOS reports the `PENDIN` bit in `stty -g`'s `c_lflag` field. The kernel sets it when the
/// tty returns to canonical mode while input is pending; it is not part of raw mode, and a
/// restored terminal can legitimately differ from the baseline only in this bit.
#[cfg(target_os = "macos")]
fn without_pendin(state: String) -> String {
    const PENDIN: u32 = 0x2000_0000;
    let mut fields: Vec<String> = state.split(':').map(str::to_owned).collect();
    if let Some(lflag) = fields.get_mut(3)
        && let Ok(value) = u32::from_str_radix(lflag, 16)
    {
        *lflag = format!("{:x}", value & !PENDIN);
    }
    fields.join(":")
}

fn wait_until(deadline: Instant, what: &str, mut ready: impl FnMut() -> bool) {
    while Instant::now() < deadline {
        if ready() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

#[test]
fn a_sigterm_after_raw_mode_is_caught() {
    assert_on_path("tmux");
    assert_on_path("zsh");
    assert_on_path("stty");
    assert_on_path("sleep");
    assert_on_path("ps");

    let socket = socket_name();
    let root = std::env::temp_dir().join(format!("p11k-sigterm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("test directory");
    let _cleanup = Cleanup {
        socket: socket.clone(),
        root: root.clone(),
    };

    let home = root.join("home");
    let state = root.join("state");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(&state).expect("state");
    write(&home.join(".zshrc"), "");
    let user_rc = root.join("empty.rc");
    // Make the shell ignore SIGHUP so shutdown must escalate to SIGKILL instead of waiting
    // forever after the pty closes.
    write(&user_rc, "trap '' HUP\n");

    let ready = root.join("ready");
    let exit_file = root.join("exit");
    let runner = root.join("run.sh");
    write(
        &runner,
        &format!(
            "#!/bin/sh\n\
             export HOME='{}' XDG_STATE_HOME='{}' P11K_USER_RC='{}'\n\
             export P11K_LOG=info P11K_LANG=en TERM=screen\n\
             export P11K_TEST_RAW_READY='{}'\n\
             # Wait for the test's Enter on the pane pty before starting the engine. This
             # replaces a file-polling loop so there is no sleep or shell spawn in the barrier.
             read -r _\n\
             \"$1\" --shell zsh\n\
             status=$?\n\
             printf '%s\\n' \"$status\" > \"$2\"\n\
             exec sleep 30\n",
            home.display(),
            state.display(),
            user_rc.display(),
            ready.display(),
        ),
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&runner, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    // Start the wrapper in a fresh pane. It blocks reading the pane pty; after the test captures
    // the clean termios, an Enter releases it to start the engine. The wrapper writes the exit
    // status and stays alive after the engine exits so the restored termios can be inspected.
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
            runner.to_str().expect("runner path"),
            env!("CARGO_BIN_EXE_p11k"),
            exit_file.to_str().expect("exit path"),
        ],
    );
    assert!(
        pane.status.success(),
        "tmux new-session failed: {}",
        String::from_utf8_lossy(&pane.stderr)
    );
    let tty = String::from_utf8_lossy(&pane.stdout).trim().to_string();
    assert!(tty.starts_with("/dev/"), "unexpected pane tty: {tty}");
    wait_until(Instant::now() + Duration::from_secs(10), "the pty", || {
        Path::new(&tty).exists()
    });
    let before = termios_state(&tty);
    assert!(!before.is_empty(), "the termios baseline is empty");
    // The runner is blocked in `read` on the pane pty; an empty line releases it to start the
    // engine without a polling loop.
    let sent = tmux(&socket, &["send-keys", "-t", "sigterm", "Enter"]);
    assert!(sent.status.success(), "tmux send-keys failed: {sent:?}");

    wait_until(
        Instant::now() + Duration::from_secs(30),
        "the raw-mode hook",
        || ready.is_file() || exit_file.is_file(),
    );
    assert!(
        ready.is_file(),
        "the engine exited before the raw-mode hook (exit file: {:?}); screen: {:?}",
        std::fs::read_to_string(&exit_file).ok(),
        tmux(&socket, &["capture-pane", "-p", "-t", "sigterm"])
            .stdout
            .escape_ascii()
            .to_string()
    );
    let pid_raw: i32 = std::fs::read_to_string(&ready)
        .expect("read the engine pid")
        .trim()
        .parse()
        .expect("engine pid");
    let pid = Pid::from_raw(pid_raw).expect("valid engine pid");
    // The hook writes the ready file just before it stops itself. Wait for the stopped state
    // before sending SIGTERM/SIGCONT; otherwise the stop can arrive after SIGCONT and leave the
    // engine stopped forever.
    wait_until(
        Instant::now() + Duration::from_secs(10),
        "the engine stop",
        || {
            let output = Command::new("ps")
                .args(["-o", "stat=", "-p", &pid_raw.to_string()])
                .output()
                .expect("run ps");
            output.status.success()
                && String::from_utf8_lossy(&output.stdout)
                    .trim_start()
                    .starts_with('T')
        },
    );
    let raw = termios_state(&tty);
    assert_ne!(
        raw, before,
        "the engine did not enter raw mode: before={before:?} raw={raw:?}"
    );

    // The engine is stopped at the hook. SIGTERM stays pending until SIGCONT; the handler
    // installed before raw mode then runs, restores the terminal and exits with 143.
    kill_process(pid, Signal::TERM).expect("send SIGTERM");
    kill_process(pid, Signal::CONT).expect("send SIGCONT");

    let exit_deadline = Instant::now() + Duration::from_secs(30);
    while !exit_file.is_file() {
        if Instant::now() >= exit_deadline {
            let ps = Command::new("ps")
                .args(["-o", "pid,stat,command", "-p", &pid_raw.to_string()])
                .output()
                .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
                .unwrap_or_else(|error| format!("ps failed: {error}"));
            let log = std::fs::read_dir(state.join("p11k/logs"))
                .ok()
                .and_then(|entries| {
                    entries
                        .flatten()
                        .find(|entry| entry.path().extension().is_some_and(|ext| ext == "log"))
                })
                .and_then(|entry| std::fs::read_to_string(entry.path()).ok())
                .unwrap_or_default();
            panic!(
                "timed out waiting for the engine exit; ps:\n{ps}\nengine log tail:\n{}",
                log.lines().rev().take(20).collect::<Vec<_>>().join("\n")
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let status = std::fs::read_to_string(&exit_file).expect("read the exit status");
    let log = std::fs::read_dir(state.join("p11k/logs"))
        .ok()
        .and_then(|entries| {
            entries
                .flatten()
                .find(|entry| entry.path().extension().is_some_and(|ext| ext == "log"))
        })
        .and_then(|entry| std::fs::read_to_string(entry.path()).ok())
        .unwrap_or_default();
    assert_eq!(
        status.trim(),
        "143",
        "unexpected engine exit status; log:\n{log}\nscreen: {:?}",
        tmux(&socket, &["capture-pane", "-p", "-t", "sigterm"])
            .stdout
            .escape_ascii()
            .to_string()
    );
    let after = termios_state(&tty);
    assert_eq!(
        before, after,
        "the pty termios changed across the SIGTERM: before={before:?} after={after:?}"
    );
}
