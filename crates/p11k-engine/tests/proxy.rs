//! End-to-end tests: run the engine inside tmux and assert on the rendered screen.
//!
//! tmux is the terminal here rather than a bare pty. The shell asks the terminal questions
//! (cursor position, terminfo), and a pty that never answers changes what the shell draws. The
//! pane is also the rendered screen, which is what a user sees.

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const SESSION: &str = "engine";
const MARKER: &str = "p11k-round-trip-marker";

static SOCKET_SEQ: AtomicUsize = AtomicUsize::new(0);

fn socket_name() -> String {
    format!(
        "p11k-proxy-{}-{}",
        std::process::id(),
        SOCKET_SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

fn assert_on_path(program: &str) {
    let found = std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()));
    assert!(
        found,
        "`{program}` is not on PATH: the devShell provides it (flake.nix), so this is an \
         environment problem rather than an engine one"
    );
}

fn tmux(socket: &str, args: &[&str]) -> Output {
    Command::new("tmux")
        .arg("-L")
        .arg(socket)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("tmux cannot run (the devShell provides it): {error}"))
}

fn screen(socket: &str) -> String {
    let out = tmux(socket, &["capture-pane", "-p", "-t", SESSION]);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Poll the rendered pane until `needle` has appeared `count` times, or the timeout expires.
fn screen_until(socket: &str, needle: &str, count: usize, timeout: Duration) -> String {
    let start = Instant::now();
    loop {
        let current = screen(socket);
        if current.matches(needle).count() >= count || start.elapsed() >= timeout {
            return current;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

struct Session {
    socket: String,
    zdotdir: PathBuf,
    state_home: PathBuf,
}

impl Session {
    fn start() -> Self {
        assert_on_path("tmux");
        assert_on_path("zsh");

        let socket = socket_name();
        // A case that panicked before Drop left its server behind.
        let _ = tmux(&socket, &["kill-server"]);

        let zdotdir = std::env::temp_dir().join(format!("p11k-test-{socket}"));
        std::fs::create_dir_all(&zdotdir).unwrap();
        // An empty ZDOTDIR makes zsh run zsh-newuser-install, which consumes the first keystroke
        // sent to the pane. A .zshrc with only a comment keeps the directory independent of the
        // user's configuration without turning the shell into a first-run wizard.
        std::fs::write(zdotdir.join(".zshrc"), "# p11k test\n").unwrap();
        let state_home = std::env::temp_dir().join(format!("p11k-state-{socket}"));
        std::fs::create_dir_all(&state_home).unwrap();
        let cwd = std::env::current_dir().unwrap();

        // ZDOTDIR keeps the inner zsh away from the user's rc. `exec` makes the pane die with the
        // engine, so the session ends at the same moment. XDG_STATE_HOME keeps the log out of the
        // developer's own state directory.
        let command = format!(
            "cd '{}' && ZDOTDIR='{}' XDG_STATE_HOME='{}' P11K_LOG=info exec '{}'",
            cwd.display(),
            zdotdir.display(),
            state_home.display(),
            env!("CARGO_BIN_EXE_p11k")
        );
        let out = tmux(
            &socket,
            &[
                "new-session",
                "-d",
                "-s",
                SESSION,
                "-x",
                "80",
                "-y",
                "24",
                "-e",
                "TERM=screen",
                &command,
            ],
        );
        assert!(
            out.status.success(),
            "tmux new-session failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        Self {
            socket,
            zdotdir,
            state_home,
        }
    }

    fn send(&self, text: &str) {
        tmux(&self.socket, &["send-keys", "-t", SESSION, "-l", text]);
        tmux(&self.socket, &["send-keys", "-t", SESSION, "Enter"]);
    }

    fn screen(&self) -> String {
        screen(&self.socket)
    }

    fn screen_until(&self, needle: &str, count: usize, timeout: Duration) -> String {
        screen_until(&self.socket, needle, count, timeout)
    }

    fn wait_for_exit(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let out = tmux(&self.socket, &["has-session", "-t", SESSION]);
            if !out.status.success() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = tmux(&self.socket, &["kill-server"]);
        let _ = std::fs::remove_dir_all(&self.zdotdir);
        let _ = std::fs::remove_dir_all(&self.state_home);
    }
}

#[test]
fn echo_round_trips_and_exit_ends_the_engine() {
    let session = Session::start();

    session.send(&format!("echo {MARKER}"));

    // The command echo and its output are two separate occurrences on the rendered screen.
    let seen = session.screen_until(MARKER, 2, Duration::from_secs(5));
    assert!(
        seen.matches(MARKER).count() >= 2,
        "the command did not round-trip; screen: {seen:?}"
    );

    session.send("printf '%s\\n' \"$P11K_LOG_FILE\"");
    let seen = session.screen_until("p11k-engine.log", 1, Duration::from_secs(5));
    assert!(
        seen.contains("/logs/"),
        "P11K_LOG_FILE does not name the session log; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(5)),
        "the engine did not exit after `exit`; screen: {:?}",
        session.screen()
    );

    let log = engine_log(&session.state_home);
    assert!(log.contains("engine exit"), "log: {log:?}");
    let first = log.lines().next().unwrap_or_default();
    assert!(
        first.starts_with('[') && first.contains("] [INFO] engine start"),
        "unexpected log header: {first:?}"
    );
}

/// The engine keeps one log per session under `p11k/logs`.
fn engine_log(state_home: &std::path::Path) -> String {
    let logs = std::fs::read_dir(state_home.join("p11k/logs")).expect("log directory");
    for entry in logs.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|extension| extension == "log") {
            return std::fs::read_to_string(path).expect("read the engine log");
        }
    }
    panic!("no engine log under {}", state_home.display());
}
