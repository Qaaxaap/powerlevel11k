//! End-to-end tests: run the engine inside tmux and assert on the rendered screen.
//!
//! tmux is the terminal here rather than a bare pty. The shell asks the terminal questions
//! (cursor position, terminfo), and a pty that never answers changes what the shell draws. The
//! pane is also the rendered screen, which is what a user sees.

#![allow(dead_code)] // Each integration test uses a subset of this shared harness.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

pub(crate) const SESSION: &str = "engine";
pub(crate) const MARKER: &str = "p11k-round-trip-marker";

static SOCKET_SEQ: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn socket_name() -> String {
    format!(
        "p11k-proxy-{}-{}",
        std::process::id(),
        SOCKET_SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// The config file relative to a test HOME. `dirs::config_dir()` is `~/.config` on Linux and
/// `~/Library/Application Support` on macOS, and the tests must write where the engine reads.
pub(crate) const CONFIG_REL: &str = if cfg!(target_os = "macos") {
    "Library/Application Support/p11k/config.toml"
} else {
    ".config/p11k/config.toml"
};

pub(crate) fn assert_on_path(program: &str) {
    let found = std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()));
    assert!(
        found,
        "`{program}` is not on PATH: the devShell provides it (flake.nix), so this is an \
         environment problem rather than an engine one"
    );
}

/// The default pane size for a test session. Headers include the working directory, and both
/// Nix builds and GitHub runners use long paths (`/nix/var/nix/builds/...`, `/home/runner/work/...`)
/// where an 80-column default would wrap the header or the input row. Widen when the cwd needs
/// it; callers that care about a fixed size pass it explicitly.
pub(crate) fn default_size() -> (u16, u16) {
    let cwd_width = std::env::current_dir()
        .map(|cwd| cwd.to_string_lossy().chars().count())
        .unwrap_or(0);
    default_size_for_cwd_width(cwd_width)
}

/// The default size for a cwd of `cwd_width` characters, split out so the long-checkout rule
/// can be tested without changing the process directory.
pub(crate) fn default_size_for_cwd_width(cwd_width: usize) -> (u16, u16) {
    let cols = u16::try_from(cwd_width.saturating_add(30))
        .unwrap_or(u16::MAX)
        .max(80);
    (cols, 24)
}

pub(crate) fn tmux_command(socket: &str) -> Command {
    // Start from an empty environment so a tmux server created by the first command does not
    // inherit P11K_*, VSCODE_*, ZDOTDIR, locale or shell settings from the developer's session.
    // Sessions add only what spawn_with_size or the test explicitly passes.
    let mut path = std::env::var_os("PATH").expect("PATH is set");
    if cfg!(target_os = "macos") {
        // macOS zsh sources /etc/zshrc, which calls `locale`. Nix builds and checks have only
        // Nix store directories on PATH, so append the system directories as a fallback. Nix
        // tools stay first and win for every command the tests rely on.
        let mut directories: Vec<PathBuf> = std::env::split_paths(&path).collect();
        for system in ["/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
            if !directories.iter().any(|directory| directory == system) {
                directories.push(PathBuf::from(system));
            }
        }
        path = std::env::join_paths(directories).expect("join PATH");
    }
    let mut command = Command::new("tmux");
    let tmux_tmpdir = tmux_temp_dir(socket);
    match std::fs::create_dir(&tmux_tmpdir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => panic!(
            "cannot create tmux temp directory {}: {error}",
            tmux_tmpdir.display()
        ),
    }
    let metadata = std::fs::symlink_metadata(&tmux_tmpdir)
        .unwrap_or_else(|error| panic!("cannot inspect {}: {error}", tmux_tmpdir.display()));
    assert!(
        metadata.file_type().is_dir(),
        "tmux temp path {} is not a directory",
        tmux_tmpdir.display()
    );
    let mut permissions = metadata.permissions();
    permissions.set_mode(0o700);
    std::fs::set_permissions(&tmux_tmpdir, permissions)
        .unwrap_or_else(|error| panic!("cannot chmod {}: {error}", tmux_tmpdir.display()));
    command
        .env_clear()
        .env("PATH", path)
        .env("HOME", std::env::temp_dir())
        .env("TMUX_TMPDIR", &tmux_tmpdir)
        // tmux starts each pane command through the server's SHELL. Nix builds run as an
        // unprivileged build user whose passwd shell is /sbin/nologin, so without this the pane
        // exits immediately and the server disappears. A POSIX shell is enough for the commands
        // the harness passes; the shell under test is started explicitly by the engine.
        .env("SHELL", "/bin/sh");
    // The Nix check sets TERMINFO and TERMINFO_DIRS for the sandbox; the session inside tmux
    // needs both. The engine reads the directory list, while PowerShell's .NET console reads
    // TERMINFO and otherwise falls back to the sandbox's missing system terminfo, losing cursor
    // positioning in PSReadLine and corrupting repaints. LOCALE_ARCHIVE carries the devShell's
    // locale archive so time fixtures can run under a non-English LC_TIME.
    for name in ["TERMINFO", "TERMINFO_DIRS", "LOCALE_ARCHIVE"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command.arg("-L").arg(socket);
    command
}

fn tmux_temp_dir(socket: &str) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    socket.hash(&mut hasher);
    std::env::temp_dir().join(format!("p11k-t{:x}", hasher.finish() as u32))
}

pub(crate) fn tmux(socket: &str, args: &[&str]) -> Output {
    tmux_command(socket)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("tmux cannot run (the devShell provides it): {error}"))
}

pub(crate) fn screen(socket: &str) -> String {
    let out = tmux(socket, &["capture-pane", "-p", "-t", SESSION]);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Poll the rendered pane until `needle` has appeared `count` times, or the timeout expires.
pub(crate) fn screen_until(socket: &str, needle: &str, count: usize, timeout: Duration) -> String {
    let start = Instant::now();
    loop {
        let current = screen(socket);
        if current.matches(needle).count() >= count || start.elapsed() >= timeout {
            return current;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub(crate) struct Session {
    socket: String,
    pub(crate) state_home: PathBuf,
}

/// Extract OSC `proto;...` payloads from raw pane output, without the ESC, `]`, `proto;` prefix
/// or terminator. Waiting on parsed payloads avoids matching a letter inside command output.
pub(crate) fn osc_payloads(raw: &str, proto: &str) -> Vec<String> {
    let prefix = format!("\x1b]{proto};");
    let bytes = raw.as_bytes();
    let prefix = prefix.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index + prefix.len() <= bytes.len() {
        if &bytes[index..index + prefix.len()] == prefix {
            let start = index + prefix.len();
            let mut end = start;
            while end < bytes.len()
                && bytes[end] != 0x07
                && !(bytes[end] == 0x1b && bytes.get(end + 1) == Some(&b'\\'))
            {
                end += 1;
            }
            if end < bytes.len() {
                out.push(String::from_utf8_lossy(&bytes[start..end]).into_owned());
                index = end + 1;
                continue;
            }
        }
        index += 1;
    }
    out
}

impl Session {
    /// Start the engine with `--shell <shell>`, or without it when `shell` is `None`.
    ///
    /// The harness points `P11K_USER_RC` at an empty file so no user rc runs. pwsh dot-sources
    /// only `.ps1` files; a `.rc` file would be handed to `xdg-open` instead.
    pub(crate) fn start(shell: Option<&str>) -> Self {
        let env = shell.is_none().then_some("SHELL=gunmu");
        Self::spawn(shell, None, env, false, &[], None)
    }

    pub(crate) fn start_with_config(shell: &str, config: &str) -> Self {
        Self::spawn(
            Some(shell),
            None,
            None,
            false,
            &[(CONFIG_REL, config)],
            None,
        )
    }

    pub(crate) fn start_with_config_and_size(
        shell: &str,
        config: &str,
        cols: u16,
        rows: u16,
    ) -> Self {
        Self::spawn_with_size(
            Some(shell),
            None,
            None,
            false,
            &[(CONFIG_REL, config)],
            None,
            Some((cols, rows)),
            None,
        )
    }

    /// Start with a config in an explicit working directory. VCS tests use a temporary repository
    /// instead of the engine checkout that contains the test binary.
    pub(crate) fn start_with_config_in(shell: &str, config: &str, cwd: &std::path::Path) -> Self {
        Self::spawn_with_size(
            Some(shell),
            None,
            None,
            false,
            &[(CONFIG_REL, config)],
            None,
            None,
            Some(cwd),
        )
    }

    /// Start without `--shell` and with a caller-supplied environment assignment.
    pub(crate) fn start_with_env(env: &str) -> Self {
        Self::spawn(None, None, Some(env), false, &[], None)
    }

    /// Start with `P11K_USER_RC` pointing at `rc` instead of `/dev/null`.
    pub(crate) fn start_with_rc(shell: Option<&str>, rc: Option<&str>) -> Self {
        Self::spawn(shell, rc, None, false, &[], None)
    }

    /// Start a supported shell with both a config and a user rc.
    pub(crate) fn start_with_config_and_rc(shell: &str, config: &str, rc: &str) -> Self {
        Self::spawn(
            Some(shell),
            Some(rc),
            None,
            false,
            &[(CONFIG_REL, config)],
            None,
        )
    }

    /// Start a supported shell with a config and extra environment assignments.
    pub(crate) fn start_with_config_and_env(shell: &str, config: &str, env: &str) -> Self {
        Self::spawn(
            Some(shell),
            None,
            Some(env),
            false,
            &[(CONFIG_REL, config)],
            None,
        )
    }

    /// Start with a config, environment assignments and a fixed initial pane size. The pane
    /// must be sized before the first prompt when the assertion needs the whole header: a
    /// resized window does not guarantee a redraw while no new prompt is announced.
    pub(crate) fn start_with_config_env_and_size(
        shell: &str,
        config: &str,
        env: &str,
        cols: u16,
        rows: u16,
    ) -> Self {
        Self::spawn_with_size(
            Some(shell),
            None,
            Some(env),
            false,
            &[(CONFIG_REL, config)],
            None,
            Some((cols, rows)),
            None,
        )
    }

    /// Start a supported shell with a config, extra environment assignments and a user rc.
    pub(crate) fn start_with_config_env_rc(shell: &str, config: &str, env: &str, rc: &str) -> Self {
        Self::spawn(
            Some(shell),
            Some(rc),
            Some(env),
            false,
            &[(CONFIG_REL, config)],
            None,
        )
    }

    /// Start a supported shell with a config, extra environment assignments, a user rc and a
    /// fixed initial pane size.
    pub(crate) fn start_with_config_env_rc_and_size(
        shell: &str,
        config: &str,
        env: &str,
        rc: &str,
        cols: u16,
        rows: u16,
    ) -> Self {
        Self::spawn_with_size(
            Some(shell),
            Some(rc),
            Some(env),
            false,
            &[(CONFIG_REL, config)],
            None,
            Some((cols, rows)),
            None,
        )
    }

    /// Append the pane's raw output to `path` from now on. Screen captures do not expose OSC
    /// shell-integration sequences, so marker tests read this file instead.
    pub(crate) fn record_output(&self, path: &std::path::Path) {
        let command = format!("cat >> '{}'", path.display());
        let out = tmux(&self.socket, &["pipe-pane", "-o", "-t", SESSION, &command]);
        assert!(
            out.status.success(),
            "tmux pipe-pane failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        // The `cat >>` redirection creates the file when tmux starts the pipe; wait for that
        // before the test sends the next command, so no output is lost to a fixed sleep.
        let start = Instant::now();
        while !path.exists() {
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "tmux pipe-pane did not open {}",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Poll the raw output file until `predicate` accepts its bytes or the timeout expires.
    pub(crate) fn wait_for_raw_output(
        &self,
        path: &std::path::Path,
        timeout: Duration,
        predicate: impl Fn(&str) -> bool,
    ) -> String {
        let start = Instant::now();
        loop {
            let current = std::fs::read_to_string(path).unwrap_or_default();
            if predicate(&current) || start.elapsed() >= timeout {
                return current;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Start a login shell with files written into an isolated HOME.
    pub(crate) fn start_login(shell: &str, files: &[(&str, &str)]) -> Self {
        Self::spawn(Some(shell), None, None, true, files, None)
    }

    /// Start with a specific `TERM` and a config, overriding the tmux default.
    pub(crate) fn start_with_term_with_config(shell: &str, term: &str, config: &str) -> Self {
        Self::spawn(
            Some(shell),
            None,
            None,
            false,
            &[(CONFIG_REL, config)],
            Some(term),
        )
    }

    pub(crate) fn spawn(
        shell: Option<&str>,
        rc: Option<&str>,
        env_override: Option<&str>,
        login: bool,
        home_files: &[(&str, &str)],
        term: Option<&str>,
    ) -> Self {
        Self::spawn_with_size(shell, rc, env_override, login, home_files, term, None, None)
    }

    #[allow(clippy::too_many_arguments)] // Shared test harness; callers wrap it in focused helpers.
    fn spawn_with_size(
        shell: Option<&str>,
        rc: Option<&str>,
        env_override: Option<&str>,
        login: bool,
        home_files: &[(&str, &str)],
        term: Option<&str>,
        size: Option<(u16, u16)>,
        cwd: Option<&std::path::Path>,
    ) -> Self {
        assert_on_path("tmux");
        let socket = socket_name();
        let state_home = std::env::temp_dir().join(format!("p11k-state-{socket}"));
        std::fs::create_dir_all(&state_home).unwrap();
        let cwd = cwd
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| std::env::current_dir().unwrap());

        let (env, shell_arg) = match shell {
            Some(shell) => {
                assert_on_path(shell);
                let rc = match rc {
                    Some(content) => {
                        let name = if shell == "pwsh" {
                            "test-rc.ps1"
                        } else {
                            "test-rc"
                        };
                        let path = state_home.join(name);
                        std::fs::write(&path, content).unwrap();
                        format!("P11K_USER_RC='{}'", path.display())
                    }
                    None => {
                        let name = if shell == "pwsh" {
                            "empty.ps1"
                        } else {
                            "empty.rc"
                        };
                        let path = state_home.join(name);
                        std::fs::write(&path, "").unwrap();
                        format!("P11K_USER_RC='{}'", path.display())
                    }
                };
                let extra = env_override.unwrap_or("");
                (format!("{rc} {extra}"), format!(" --shell {shell}"))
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
        let term = term.filter(|term| !term.is_empty()).unwrap_or("screen");
        // The tmux server was started with an empty environment; these assignments are the
        // complete environment of the engine and its shells besides PATH.
        let command = format!(
            "cd '{}' && HOME='{}' XDG_STATE_HOME='{}' P11K_LOG=info P11K_LANG=en TERM='{}' {env} exec '{}'{}{}",
            cwd.display(),
            home.display(),
            state_home.display(),
            term,
            env!("CARGO_BIN_EXE_p11k"),
            shell_arg,
            login_arg
        );
        let (cols, rows) = size
            .unwrap_or_else(|| default_size_for_cwd_width(cwd.to_string_lossy().chars().count()));
        let cols = cols.to_string();
        let rows = rows.to_string();
        let out = tmux(
            &socket,
            &[
                "new-session",
                "-d",
                "-s",
                SESSION,
                "-x",
                &cols,
                "-y",
                &rows,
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

    pub(crate) fn send(&self, text: &str) {
        tmux(&self.socket, &["send-keys", "-t", SESSION, "-l", text]);
        tmux(&self.socket, &["send-keys", "-t", SESSION, "Enter"]);
    }

    /// Type text without submitting it, so the input line keeps a buffer across a resize.
    pub(crate) fn send_text(&self, text: &str) {
        tmux(&self.socket, &["send-keys", "-t", SESSION, "-l", text]);
    }

    /// Send text inside the terminal's bracketed-paste markers as raw bytes.
    pub(crate) fn send_bracketed_paste(&self, text: &str) {
        let mut args: Vec<String> = ["send-keys", "-t", SESSION, "-H"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        for byte in [0x1b, b'[', b'2', b'0', b'0', b'~'] {
            args.push(format!("{byte:02x}"));
        }
        for byte in text.bytes() {
            args.push(format!("{byte:02x}"));
        }
        for byte in [0x1b, b'[', b'2', b'0', b'1', b'~'] {
            args.push(format!("{byte:02x}"));
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = tmux(&self.socket, &refs);
        assert!(
            out.status.success(),
            "send bracketed paste failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// Send a named tmux key such as `Enter` or `C-o` without typing literal text.
    pub(crate) fn send_key(&self, key: &str) {
        tmux(&self.socket, &["send-keys", "-t", SESSION, key]);
    }

    pub(crate) fn resize(&self, cols: u16, rows: u16) {
        let cols = cols.to_string();
        let rows = rows.to_string();
        let out = tmux(
            &self.socket,
            &["resize-window", "-t", SESSION, "-x", &cols, "-y", &rows],
        );
        assert!(
            out.status.success(),
            "tmux resize-window failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// Apply several sizes in one tmux invocation, like the resize events produced by a drag.
    pub(crate) fn resize_burst(&self, steps: &[(u16, u16)]) {
        let mut args: Vec<String> = vec!["resize-window".into(), "-t".into(), SESSION.into()];
        for (index, (cols, rows)) in steps.iter().enumerate() {
            if index > 0 {
                args.push(";".into());
                args.push("resize-window".into());
                args.push("-t".into());
                args.push(SESSION.into());
            }
            args.push("-x".into());
            args.push(cols.to_string());
            args.push("-y".into());
            args.push(rows.to_string());
        }
        let out = tmux_command(&self.socket)
            .args(&args)
            .output()
            .expect("tmux cannot run");
        assert!(
            out.status.success(),
            "tmux resize burst failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    pub(crate) fn wait_until(&self, timeout: Duration, predicate: impl Fn(&str) -> bool) -> String {
        let start = Instant::now();
        loop {
            let current = self.screen();
            if predicate(&current) || start.elapsed() >= timeout {
                return current;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub(crate) fn clear_screen(&self) {
        tmux(&self.socket, &["send-keys", "-t", SESSION, "C-l"]);
    }

    pub(crate) fn cancel_line(&self) {
        tmux(&self.socket, &["send-keys", "-t", SESSION, "C-c"]);
    }

    pub(crate) fn screen(&self) -> String {
        screen(&self.socket)
    }

    pub(crate) fn screen_with_history(&self) -> String {
        let out = tmux(
            &self.socket,
            &["capture-pane", "-p", "-S", "-", "-t", SESSION],
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    pub(crate) fn screen_until(&self, needle: &str, count: usize, timeout: Duration) -> String {
        screen_until(&self.socket, needle, count, timeout)
    }

    /// Poll until a line matching `marker` is followed by a fresh prompt line. Seeing command
    /// output only proves the command ran; the next prompt may still be in its redraw, and input
    /// sent into that window can lose Enter (pwsh in particular switches PSReadLine back to raw
    /// mode only when the prompt is ready). This waits for the rendered prompt instead of a
    /// fixed delay.
    pub(crate) fn wait_for_prompt_after(
        &self,
        timeout: Duration,
        marker: impl Fn(&str) -> bool,
    ) -> String {
        self.wait_until(timeout, |screen| {
            let lines: Vec<&str> = screen.lines().collect();
            let Some(position) = lines.iter().rposition(|line| marker(line)) else {
                return false;
            };
            lines[position + 1..]
                .iter()
                .any(|line| line.trim_start().starts_with('❯'))
        })
    }

    pub(crate) fn wait_for_exit(&self, timeout: Duration) -> bool {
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

    /// Process id of the engine in the tmux pane. The pane command ends with `exec p11k`, so
    /// the pane pid is the engine after startup.
    pub(crate) fn engine_pid(&self) -> u32 {
        let out = tmux(
            &self.socket,
            &["display-message", "-p", "-t", SESSION, "#{pane_pid}"],
        );
        assert!(
            out.status.success(),
            "tmux pane pid lookup failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .expect("tmux pane pid is an integer")
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // The session may already have exited; cleanup is best effort.
        let _ = tmux(&self.socket, &["kill-server"]);
        let _ = std::fs::remove_dir_all(tmux_temp_dir(&self.socket));
        let _ = std::fs::remove_dir_all(&self.state_home);
    }
}
/// The engine keeps one log per session under `p11k/logs`.
pub(crate) fn engine_log(state_home: &std::path::Path) -> String {
    let logs = std::fs::read_dir(state_home.join("p11k/logs")).expect("log directory");
    for entry in logs.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|extension| extension == "log") {
            return std::fs::read_to_string(path).expect("read the engine log");
        }
    }
    panic!("no engine log under {}", state_home.display());
}
