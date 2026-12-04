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
        Self::spawn(shell, None, env, false, &[])
    }

    fn start_with_config(shell: &str, config: &str) -> Self {
        Self::spawn(
            Some(shell),
            None,
            None,
            false,
            &[(".config/p11k/config.toml", config)],
        )
    }

    /// Start without `--shell` and with a caller-supplied environment assignment.
    fn start_with_env(env: &str) -> Self {
        Self::spawn(None, None, Some(env), false, &[])
    }

    /// Start with `P11K_USER_RC` pointing at `rc` instead of `/dev/null`.
    fn start_with_rc(shell: Option<&str>, rc: Option<&str>) -> Self {
        Self::spawn(shell, rc, None, false, &[])
    }

    /// Start a login shell with files written into an isolated HOME.
    fn start_login(shell: &str, files: &[(&str, &str)]) -> Self {
        Self::spawn(Some(shell), None, None, true, files)
    }

    fn spawn(
        shell: Option<&str>,
        rc: Option<&str>,
        env_override: Option<&str>,
        login: bool,
        home_files: &[(&str, &str)],
    ) -> Self {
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
                    None => {
                        let path = state_home.join("empty.rc");
                        std::fs::write(&path, "").unwrap();
                        format!("P11K_USER_RC='{}'", path.display())
                    }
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

        let home = state_home.join("home");
        std::fs::create_dir_all(&home).unwrap();
        // zsh runs its newuser-install wizard when HOME has no .zshrc, and the wizard consumes
        // the first keystrokes. The tests need a plain interactive shell.
        std::fs::write(home.join(".zshrc"), "").unwrap();
        for (name, content) in home_files {
            let path = home.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, content).unwrap();
        }
        let login_arg = if login { " --login" } else { "" };
        let command = format!(
            "cd '{}' && unset ZDOTDIR XDG_CONFIG_HOME && HOME='{}' XDG_STATE_HOME='{}' P11K_LOG=info P11K_LANG=en {env} exec '{}'{}{}",
            cwd.display(),
            home.display(),
            state_home.display(),
            env!("CARGO_BIN_EXE_p11k"),
            shell_arg,
            login_arg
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
fn a_recursive_launch_reports_and_exits() {
    let session = Session::start_with_env("P11K_ENGINE=1 SHELL=/bin/sh");

    let seen = session.screen_until("recursive launch detected", 1, Duration::from_secs(10));
    assert!(
        seen.contains("recursive launch detected"),
        "the recursive launch was not reported; screen: {seen:?}"
    );
    assert!(
        seen.contains("shell rc"),
        "the hint should name the shell rc; screen: {seen:?}"
    );
    assert!(
        !seen.contains("--shell sh"),
        "the hint must not suggest a --shell value clap rejects; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(5)),
        "the fallback shell did not exit; screen: {:?}",
        session.screen()
    );
}

#[test]
fn the_recursion_fallback_drops_env() {
    let env_file = std::env::temp_dir().join(format!("p11k-env-{}", std::process::id()));
    std::fs::write(&env_file, "echo ENV-LEAK > \"$HOME/env-leak\"\n").unwrap();

    let session = Session::start_with_env(&format!(
        "P11K_ENGINE=1 SHELL=dash ENV={}",
        env_file.display()
    ));
    let seen = session.screen_until("recursive launch detected", 1, Duration::from_secs(10));
    assert!(
        seen.contains("recursive launch detected"),
        "the recursive launch was not reported; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(5)),
        "the fallback shell did not exit; screen: {:?}",
        session.screen()
    );
    assert!(
        !session.state_home.join("home/env-leak").exists(),
        "the clean shell inherited ENV and sourced it"
    );

    let _ = std::fs::remove_file(&env_file);
}

#[test]
fn the_engine_clears_the_recursion_marker() {
    let session = Session::start(Some("zsh"));
    session.screen_until("❯", 1, Duration::from_secs(10));

    session.send("printf 'MARKER:%s\\n' \"${P11K_ENGINE-unset}\"");
    let seen = session.screen_until("MARKER:unset", 1, Duration::from_secs(5));
    assert!(
        seen.contains("MARKER:unset"),
        "the prompt hook did not clear P11K_ENGINE; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
}

#[test]
fn the_engine_exports_its_log_path() {
    let session = Session::start(Some("zsh"));
    session.screen_until("❯", 1, Duration::from_secs(10));

    session.send("printf 'PATHMARK:%s\\n' \"$P11K_LOG_FILE\"");
    let seen = session.screen_until("PATHMARK:/", 1, Duration::from_secs(5));
    let flat = seen.replace('\n', "");
    assert!(
        flat.contains("PATHMARK:/") && flat.contains("p11k/logs/p11k-engine-"),
        "P11K_LOG_FILE did not point at the session log; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
    let log = engine_log(&session.state_home);
    assert!(log.contains("engine start"), "log: {log:?}");
}

#[test]
fn the_header_shows_the_cwd_above_the_prompt() {
    const CONFIG: &str = r#"
version = 1

[layout]
left = [["dir"]]
right = []
"#;

    let name = std::env::current_dir()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();

    for shell in ["zsh", "bash", "fish", "pwsh"] {
        let session = Session::start_with_config(shell, CONFIG);

        let seen = session.screen_until(&name, 1, Duration::from_secs(10));
        assert!(
            seen.contains(&name),
            "{shell}: the header did not show cwd; screen: {seen:?}"
        );
        let seen = session.screen_until("❯", 1, Duration::from_secs(5));
        let header_line = seen
            .lines()
            .position(|line| line.contains(&name))
            .expect("header line");
        let prompt_line = seen
            .lines()
            .position(|line| line.contains('❯'))
            .expect("prompt line");
        assert!(
            header_line < prompt_line,
            "{shell}: the header is not above the prompt; screen: {seen:?}"
        );

        session.send("cd /tmp");
        session.send("echo HEADER-CWD");
        let seen = session.screen_until("HEADER-CWD", 2, Duration::from_secs(5));
        assert!(
            seen.lines().any(|line| line.trim() == "/tmp"),
            "{shell}: the header did not follow cd; screen: {seen:?}"
        );

        session.send("exit");
        assert!(
            session.wait_for_exit(Duration::from_secs(10)),
            "{shell}: the engine did not exit; screen: {:?}",
            session.screen()
        );
    }
}

#[test]
fn no_config_means_no_header() {
    let name = std::env::current_dir()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();

    let session = Session::start(Some("zsh"));
    let seen = session.screen_until("❯", 1, Duration::from_secs(10));
    assert!(
        !seen.contains(&name),
        "a header was drawn without a config; screen: {seen:?}"
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
}

#[test]
fn a_clean_exit_removes_the_run_directory() {
    let session = Session::start(Some("zsh"));
    session.screen_until("❯", 1, Duration::from_secs(10));

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );

    let state = session.state_home.join("p11k");
    let runs = std::fs::read_dir(&state)
        .expect("read the state directory")
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("run-"))
        .count();
    assert_eq!(runs, 0, "a clean exit left a run directory behind");
}

#[test]
fn an_unwritable_state_dir_still_starts_a_shell() {
    let session = Session::start_with_env("XDG_STATE_HOME=/proc");

    session.send(&format!("echo {MARKER}"));
    let seen = session.screen_until(MARKER, 2, Duration::from_secs(5));
    assert!(
        seen.matches(MARKER).count() >= 2,
        "the fallback shell did not round-trip; screen: {seen:?}"
    );
    assert!(
        session.screen().contains("without the p11k prompt"),
        "an unwritable state directory should explain the fallback; screen: {:?}",
        session.screen()
    );

    session.send("exit");
    assert!(
        session.wait_for_exit(Duration::from_secs(5)),
        "the engine did not exit; screen: {:?}",
        session.screen()
    );
}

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
