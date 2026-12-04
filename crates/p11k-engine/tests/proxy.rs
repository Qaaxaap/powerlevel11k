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
    state_home: PathBuf,
}

impl Session {
    /// Start the engine with `--shell <shell>`, or without it when `shell` is `None`.
    ///
    /// `P11K_USER_RC=/dev/null` keeps the template away from the user's rc for every shell.
    /// The pwsh template's `Test-Path -PathType Leaf` rejects the device node, so it sources
    /// nothing either.
    fn start(shell: Option<&str>) -> Self {
        let env = shell.is_none().then_some("SHELL=gunmu");
        Self::spawn(shell, None, env)
    }

    /// Start without `--shell` and with a caller-supplied environment assignment.
    fn start_with_env(env: &str) -> Self {
        Self::spawn(None, None, Some(env))
    }

    /// Start with `P11K_USER_RC` pointing at `rc` instead of `/dev/null`.
    fn start_with_rc(shell: Option<&str>, rc: Option<&str>) -> Self {
        Self::spawn(shell, rc, None)
    }

    fn spawn(shell: Option<&str>, rc: Option<&str>, env_override: Option<&str>) -> Self {
        assert_on_path("tmux");
        let socket = socket_name();
        let state_home = std::env::temp_dir().join(format!("p11k-state-{socket}"));
        std::fs::create_dir_all(&state_home).unwrap();
        let cwd = std::env::current_dir().unwrap();

        let (env, shell_arg) = match shell {
            Some(shell) => {
                assert_on_path(shell);
                let rc = match rc {
                    Some(content) => {
                        let path = state_home.join("test-rc");
                        std::fs::write(&path, content).unwrap();
                        format!("P11K_USER_RC='{}'", path.display())
                    }
                    None => "P11K_USER_RC=/dev/null".to_string(),
                };
                (rc, format!(" --shell {shell}"))
            }
            // No `--shell`: the engine reads $SHELL. `sh` is not one of the four, so the engine
            // starts it without a template and still has to work.
            None => (
                env_override.unwrap_or("SHELL=gunmu").to_string(),
                String::new(),
            ),
        };

        let command = format!(
            "cd '{}' && {env} XDG_STATE_HOME='{}' P11K_LOG=info P11K_LANG=en exec '{}'{}",
            cwd.display(),
            state_home.display(),
            env!("CARGO_BIN_EXE_p11k"),
            shell_arg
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

        Self { socket, state_home }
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
        let _ = std::fs::remove_dir_all(&self.state_home);
    }
}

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
