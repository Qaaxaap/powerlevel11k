//! Engine process: startup, pty wiring and the event loop.

use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clap::Parser;
use portable_pty::{Child, ExitStatus, PtySize, native_pty_system};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::pipe::{PipeFlags, pipe_with};
use signal_hook::consts::{SIGTERM, SIGWINCH};
use signal_hook::low_level::pipe as signal_pipe;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::cli::Cli;
use crate::config;
use crate::config::compile::CompiledTheme;
use crate::escape::ESC;
use crate::i18n;
use crate::logging;
use crate::protocol::{PromptAck, PromptPiece, PromptRequests, PromptSignal};
use crate::pty::{RawMode, tty_size};
use crate::refresh::{PromptRefresh, RefreshOutcome, SignalAction};
use crate::render;
use crate::segments::RenderContext;
use crate::session;
use crate::shell;
use crate::terminal::warn_on_degraded_terminal;

/// PSReadLine has no resize event. The pwsh template binds F12 to `InvokePrompt`, which reruns
/// the prompt function and redraws the current input without submitting it. The engine writes
/// the standard xterm F12 sequence when a resize happens at the prompt.
const PWSH_REDRAW_KEY: &[u8] = &[ESC, b'[', b'2', b'4', b'~'];

/// Wait for a burst of resize signals to settle before resizing the pty. A drag produces many
/// signals; applying only the settled size keeps the shell from redrawing its prompt once per
/// intermediate width. Reflow cleanup is delayed further so that a continuing drag can return
/// to a wider size before any rows are erased; clearing at an unstable width could remove output.
const RESIZE_SETTLE: Duration = Duration::from_millis(60);
const REFLOW_CLEAR_DELAY: Duration = Duration::from_millis(1000);

#[derive(Clone, Copy)]
struct PendingClear {
    columns: u16,
    header_rows: usize,
    extra_rows: usize,
}

pub fn run() -> anyhow::Result<()> {
    i18n::init();
    let cli = Cli::parse();
    // A p11k started by an unguarded bootstrap line inside another p11k session sees the marker
    // set by its parent. Degrade to a clean shell instead of nesting again.
    if std::env::var_os("P11K_ENGINE").is_some_and(|value| !value.is_empty()) {
        recursive_launch();
    }
    if let Some(shell) = cli.shell
        && !shell::available(shell)
    {
        eprintln!(
            "p11k: {}",
            i18n::t_args("shell-not-found", &[("shell", shell.name())])
        );
        std::process::exit(1);
    }
    let config = config::load(cli.config.as_deref())?;
    let selection = shell::detect(cli.shell);
    if let shell::Selection::Unsupported {
        program,
        requested,
        reason,
    } = &selection
    {
        let requested = requested.to_string_lossy();
        let program = program.to_string_lossy();
        match reason {
            shell::UnsupportedReason::NotSet => {
                eprintln!("p11k: {}", i18n::t("shell-not-set"))
            }
            shell::UnsupportedReason::Unusable => eprintln!(
                "p11k: {}",
                i18n::t_args(
                    "shell-unusable",
                    &[("shell", requested.as_ref()), ("program", program.as_ref())]
                )
            ),
            shell::UnsupportedReason::Unknown => eprintln!(
                "p11k: {}",
                i18n::t_args("shell-unsupported", &[("shell", requested.as_ref())])
            ),
        }
    }
    let level: log::LevelFilter = match std::env::var("P11K_LOG") {
        Ok(value) => match value.parse() {
            Ok(level) => level,
            Err(_) => {
                eprintln!(
                    "p11k: {}",
                    i18n::t_args("log-invalid-level", &[("level", &value)])
                );
                log::LevelFilter::Info
            }
        },
        Err(_) => log::LevelFilter::Info,
    };
    let log_path = match logging::init(level) {
        Ok(path) => Some(path),
        Err(error) => {
            eprintln!(
                "p11k: {}",
                i18n::t_args("log-init-failed", &[("error", &error.to_string())])
            );
            None
        }
    };
    log::info!("engine start");
    let selected_shell = match &selection {
        shell::Selection::Supported { shell, .. } => Some(*shell),
        shell::Selection::Unsupported { .. } => None,
    };
    if let (Some(config), Some(shell)) = (&config, selected_shell)
        && matches!(shell, shell::Shell::Bash | shell::Shell::Pwsh)
        && config
            .layout
            .input
            .as_ref()
            .and_then(|input| input.right.as_ref())
            .is_some_and(|right| !right.is_empty())
    {
        log::warn!("layout.input.right is ignored for {}", shell.name());
    }

    let Some((rows, cols)) = tty_size() else {
        anyhow::bail!("{}", i18n::t("engine-not-a-terminal"));
    };
    warn_on_degraded_terminal();

    let pair = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| {
            anyhow::anyhow!(i18n::t_args(
                "engine-pty-open-failed",
                &[("error", &error.to_string())]
            ))
        })?;

    let session = session::session_dir();
    // Open both FIFO ends before starting the shell. The shell's first prompt may write before
    // this process reaches the event loop, and a writer with no reader would block it.
    let announce = match &session {
        Ok(session) => Some(session::Announce::open(&session.announce_path())?),
        Err(_) => None,
    };
    let cmd = match &session {
        Ok(session) => shell::command(&selection, log_path.as_deref(), cli.login, session)?,
        Err(error) => {
            eprintln!(
                "p11k: {}",
                i18n::t_args("template-dir-failed", &[("error", &error.to_string())])
            );
            shell::command_without_templates(&selection, log_path.as_deref(), cli.login)?
        }
    };
    let mut child = pair.slave.spawn_command(cmd).map_err(|error| {
        anyhow::anyhow!(i18n::t_args(
            "engine-shell-spawn-failed",
            &[("error", &error.to_string())]
        ))
    })?;
    drop(pair.slave);
    let child_pid = child.process_id();
    let mut terminal_cols = cols;
    let mut terminal_rows = rows;

    let master = pair.master;
    let mut reader = master.try_clone_reader().map_err(|error| {
        anyhow::anyhow!(i18n::t_args(
            "engine-pty-stream-failed",
            &[("error", &error.to_string())]
        ))
    })?;
    let mut writer = master.take_writer().map_err(|error| {
        anyhow::anyhow!(i18n::t_args(
            "engine-pty-stream-failed",
            &[("error", &error.to_string())]
        ))
    })?;

    // SIGWINCH wakes the loop through a non-blocking pipe. signal-hook writes one byte from the
    // handler; the read end is one more poll descriptor.
    let (resize_read, resize_write) = pipe_with(PipeFlags::NONBLOCK).map_err(signal_setup)?;
    signal_pipe::register(SIGWINCH, resize_write.as_raw_fd()).map_err(signal_setup)?;
    let _resize_write = resize_write;
    // SIGTERM restores the terminal before the engine exits. A handler cannot call tcsetattr
    // directly, so it wakes the loop through a second pipe and the normal cleanup runs. Install
    // the handlers before raw mode: a SIGTERM in the gap would kill the engine with the terminal
    // still raw.
    let (terminate_read, terminate_write) = pipe_with(PipeFlags::NONBLOCK).map_err(signal_setup)?;
    signal_pipe::register(SIGTERM, terminate_write.as_raw_fd()).map_err(signal_setup)?;
    let _terminate_write = terminate_write;

    let raw = RawMode::enter(std::io::stdin()).map_err(|error| {
        anyhow::anyhow!(i18n::t_args(
            "engine-raw-mode-failed",
            &[("error", &error.to_string())]
        ))
    })?;

    let mut stdin = std::io::stdin();
    let master_fd = master
        .as_raw_fd()
        .expect("pty master fd is available on unix");
    // SAFETY: `master` owns the descriptor and outlives the loop. portable-pty exposes only
    // `as_raw_fd`, not `AsFd`, so the borrow cannot be checked by the compiler.
    let master_fd = unsafe { BorrowedFd::borrow_raw(master_fd) };

    let mut stdout = std::io::stdout();
    let mut buf = [0u8; 4096];
    let startup_cwd = std::env::current_dir().map_err(|error| {
        anyhow::anyhow!(i18n::t_args(
            "engine-current-dir-failed",
            &[("error", &error.to_string())]
        ))
    })?;
    let mut system = System::new().ok();
    let mut prompt_signal = PromptSignal::new();
    let mut prompt_requests = PromptRequests::new();
    let mut prompt = PromptRefresh::new();
    let mut resize_deadline: Option<Instant> = None;
    let mut pending_clear: Option<PendingClear> = None;
    let mut clear_deadline: Option<Instant> = None;
    let mut terminated = false;
    loop {
        let next_deadline = [resize_deadline, clear_deadline]
            .into_iter()
            .flatten()
            .min();
        let timeout = next_deadline.map(|deadline| {
            let remaining = deadline.saturating_duration_since(Instant::now());
            Timespec {
                tv_sec: i64::try_from(remaining.as_secs()).unwrap_or(i64::MAX),
                tv_nsec: i64::from(remaining.subsec_nanos()),
            }
        });
        let (stdin_ready, master_ready, resize_ready, terminate_ready, announce_ready) = {
            let stdin_fd = stdin.as_fd();
            let announce_fd = announce.as_ref().map(session::Announce::fd);
            let mut fds = vec![
                PollFd::new(&stdin_fd, PollFlags::IN),
                PollFd::new(&master_fd, PollFlags::IN),
                PollFd::new(&resize_read, PollFlags::IN),
                PollFd::new(&terminate_read, PollFlags::IN),
            ];
            if let Some(fd) = announce_fd.as_ref() {
                fds.push(PollFd::new(fd, PollFlags::IN));
            }
            match poll(&mut fds, timeout.as_ref()) {
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            }
            (
                fds[0].revents().intersects(PollFlags::IN | PollFlags::HUP),
                fds[1].revents().intersects(PollFlags::IN | PollFlags::HUP),
                fds[2].revents().intersects(PollFlags::IN),
                fds[3].revents().intersects(PollFlags::IN),
                fds.get(4)
                    .is_some_and(|fd| fd.revents().intersects(PollFlags::IN | PollFlags::HUP)),
            )
        };

        if terminate_ready {
            terminated = true;
            break;
        }

        if resize_ready {
            let mut drain = [0u8; 64];
            loop {
                match rustix::io::read(&resize_read, &mut drain) {
                    Ok(0) => break,
                    Ok(_) => continue,
                    Err(Errno::AGAIN) => break,
                    Err(error) => return Err(error.into()),
                }
            }
            if let Some((rows, cols)) = tty_size()
                && (rows != terminal_rows || cols != terminal_cols)
            {
                pending_clear = None;
                clear_deadline = None;
                resize_deadline = Some(Instant::now() + RESIZE_SETTLE);
            }
        }

        if resize_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            resize_deadline = None;
            if let Some((rows, cols)) = tty_size()
                && (rows != terminal_rows || cols != terminal_cols)
            {
                log::debug!("resize: {rows}x{cols}");
                master.resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })?;
                terminal_cols = cols;
                terminal_rows = rows;
                // pwsh cannot hook the resize and has no redraw without a keypress. F12 is
                // bound to InvokePrompt in the pwsh template, so the prompt function runs
                // again, requests a new ack and redraws the current input.
                if matches!(selected_shell, Some(shell::Shell::Pwsh)) && prompt.at_prompt() {
                    writer.write_all(PWSH_REDRAW_KEY)?;
                    writer.flush()?;
                }
            }
        }

        if clear_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            clear_deadline = None;
            if let Some(pending) = pending_clear.take()
                && prompt.at_prompt()
                && pending.columns == terminal_cols
            {
                render::clear_reflowed_rows(&mut stdout, pending.header_rows, pending.extra_rows)?;
                stdout.flush()?;
            }
        }

        if announce_ready {
            let mut requests = Vec::new();
            if let Some(announce) = &announce {
                let mut input = [0u8; 1024];
                loop {
                    match announce.read(&mut input) {
                        Ok(0) => break,
                        Ok(n) => {
                            prompt_requests.push(&input[..n]);
                            requests.extend(prompt_requests.take_requests());
                        }
                        Err(Errno::AGAIN) => break,
                        Err(Errno::INTR) => continue,
                        Err(error) => return Err(error.into()),
                    }
                }
            }
            for generation in requests {
                pending_clear = None;
                clear_deadline = None;
                prompt.begin_request();
                let cwd = child_cwd(child_pid, &mut system, &startup_cwd);
                let rendered =
                    render_current(&config, selected_shell, &cwd, terminal_cols, terminal_rows);
                let ack = rendered.as_ref().map_or_else(
                    || PromptAck {
                        header_rows: 0,
                        fold: false,
                        input_row: false,
                        input_left: String::new(),
                        input_right: String::new(),
                        right_indent: 0,
                        generation,
                    },
                    |rendered| rendered.ack(generation),
                );
                let mut acked = false;
                if let Ok(session) = session.as_ref() {
                    match session.write_ack(&ack) {
                        Ok(()) => acked = true,
                        Err(error) => log::warn!("cannot write the prompt ack: {error}"),
                    }
                }
                // The shell can only reserve the header rows after it has read the ack. When the
                // write fails, painting those rows would cover command output or the input line.
                if acked {
                    prompt.record_ack(generation, &cwd, rendered);
                } else {
                    prompt.ack_failed();
                }
            }
        }

        if stdin_ready {
            let n = stdin.read(&mut buf)?;
            if n == 0 {
                break;
            }
            pending_clear = None;
            clear_deadline = None;
            prompt.input(&buf[..n]);
            writer.write_all(&buf[..n])?;
            writer.flush()?;
        }

        if master_ready {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            for piece in prompt_signal.push(&buf[..n]) {
                match piece {
                    PromptPiece::Bytes(bytes) => stdout.write_all(&bytes)?,
                    PromptPiece::Signal(generation) => match prompt.signal(generation) {
                        SignalAction::Paint(mut rendered) => {
                            if rendered.columns != terminal_cols || rendered.rows != terminal_rows {
                                match prompt.refresh(|cwd| {
                                    render_current(
                                        &config,
                                        selected_shell,
                                        cwd,
                                        terminal_cols,
                                        terminal_rows,
                                    )
                                }) {
                                    RefreshOutcome::Painted(fresh) => {
                                        rendered = fresh;
                                    }
                                    RefreshOutcome::NeedsHandshake {
                                        current_rows,
                                        rendered_rows,
                                    } => {
                                        log::debug!(
                                            "stale header needs {rendered_rows} rows, ack reserved {current_rows}; waiting for a prompt ack"
                                        );
                                        continue;
                                    }
                                    RefreshOutcome::Skipped => continue,
                                }
                            }
                            paint_prompt_header(
                                &mut stdout,
                                &mut prompt,
                                &rendered,
                                terminal_cols,
                                &mut pending_clear,
                                &mut clear_deadline,
                            )?;
                        }
                        SignalAction::Refresh => {
                            match prompt.refresh(|cwd| {
                                render_current(
                                    &config,
                                    selected_shell,
                                    cwd,
                                    terminal_cols,
                                    terminal_rows,
                                )
                            }) {
                                RefreshOutcome::Painted(rendered) => {
                                    paint_prompt_header(
                                        &mut stdout,
                                        &mut prompt,
                                        &rendered,
                                        terminal_cols,
                                        &mut pending_clear,
                                        &mut clear_deadline,
                                    )?;
                                }
                                RefreshOutcome::NeedsHandshake {
                                    current_rows,
                                    rendered_rows,
                                } => {
                                    log::debug!(
                                        "header rows changed from {current_rows} to {rendered_rows}; waiting for a prompt ack"
                                    );
                                }
                                RefreshOutcome::Skipped => {}
                            }
                        }
                        SignalAction::Ignore => {}
                    },
                }
            }
            stdout.flush()?;
        }
    }

    drop(reader);
    drop(master);
    drop(raw);
    let status = match wait_for_child(&mut *child, Duration::from_secs(2))? {
        Some(status) => status,
        None => {
            log::warn!("the shell ignored SIGHUP; killing it");
            child.kill()?;
            child.wait()?
        }
    };
    log::info!("engine exit: status={}", status.exit_code());
    drop(session);
    if terminated {
        std::process::exit(128 + SIGTERM);
    }
    std::process::exit(status.exit_code() as i32);
}

/// Run the engine and report an unhandled startup/runtime failure through Fluent.
pub fn run_main() -> ! {
    match run() {
        Ok(()) => std::process::exit(0),
        Err(error) => {
            eprintln!(
                "p11k: {}",
                i18n::t_args("engine-failed", &[("error", &format!("{error:#}"))])
            );
            std::process::exit(1);
        }
    }
}

fn signal_setup(error: impl std::fmt::Display) -> anyhow::Error {
    anyhow::anyhow!(i18n::t_args(
        "engine-signal-setup-failed",
        &[("error", &error.to_string())]
    ))
}

fn wait_for_child(child: &mut dyn Child, timeout: Duration) -> anyhow::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn child_cwd(child_pid: Option<u32>, system: &mut Option<System>, startup_cwd: &Path) -> PathBuf {
    child_pid
        .and_then(|pid| {
            let pid = Pid::from_u32(pid);
            let system = system.as_mut()?;
            system.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing().with_cwd(UpdateKind::Always),
            );
            system
                .process(pid)
                .and_then(|process| process.cwd())
                .map(Path::to_path_buf)
        })
        .unwrap_or_else(|| startup_cwd.to_path_buf())
}

fn render_current(
    config: &Option<CompiledTheme>,
    shell: Option<shell::Shell>,
    cwd: &Path,
    columns: u16,
    rows: u16,
) -> Option<render::RenderedPrompt> {
    let (Some(config), Some(shell)) = (config.as_ref(), shell) else {
        return None;
    };
    match render::render_prompt(config, &RenderContext { cwd }, shell, columns, rows) {
        Ok(rendered) => Some(rendered),
        Err(error) => {
            log::warn!("prompt render failed: {error:#}");
            None
        }
    }
}

fn paint_prompt_header(
    stdout: &mut impl Write,
    prompt: &mut PromptRefresh,
    rendered: &render::RenderedPrompt,
    columns: u16,
    pending_clear: &mut Option<PendingClear>,
    clear_deadline: &mut Option<Instant>,
) -> std::io::Result<()> {
    if let Some(pending) = pending_clear.take() {
        if pending.columns == columns {
            render::clear_reflowed_rows(stdout, pending.header_rows, pending.extra_rows)?;
        }
        *clear_deadline = None;
    }
    let extra_rows = prompt.reflow_extra_rows(columns);
    render::paint_header(stdout, &rendered.header)?;
    prompt.record_paint(rendered);
    if extra_rows > 0 {
        *pending_clear = Some(PendingClear {
            columns,
            header_rows: rendered.header_rows,
            extra_rows,
        });
        *clear_deadline = Some(Instant::now() + REFLOW_CLEAR_DELAY);
    }
    Ok(())
}

fn clean_shell() -> PathBuf {
    std::env::var_os("SHELL")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/bin/sh"))
}

/// The user's shell started without its startup files, so an unguarded bootstrap line cannot run
/// again. Each shell spells "skip the startup files" differently.
fn clean_shell_command(shell: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(shell);
    match shell
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
    {
        "bash" => {
            cmd.arg("--noprofile");
            cmd.arg("--norc");
        }
        "fish" => {
            cmd.arg("--no-config");
        }
        "pwsh" => {
            cmd.arg("-NoProfile");
            cmd.arg("-NoLogo");
        }
        // zsh and the other shells that follow sh's `-f`.
        _ => {
            cmd.arg("-f");
        }
    }
    let outer_session = std::env::var_os("P11K_ENGINE_SESSION");
    let inherited_zdotdir = std::env::var_os("ZDOTDIR");
    for name in shell::SESSION_VARS {
        cmd.env_remove(name);
    }
    if clean_shell_drops_zdotdir(outer_session.as_deref(), inherited_zdotdir.as_deref()) {
        cmd.env_remove("ZDOTDIR");
    }
    // Interactive sh reads its startup file from ENV. A bootstrap line there would start p11k
    // again without the marker, so the clean shell must not inherit it.
    cmd.env_remove("ENV");
    cmd
}

fn clean_shell_drops_zdotdir(
    outer_session: Option<&std::ffi::OsStr>,
    inherited: Option<&std::ffi::OsStr>,
) -> bool {
    outer_session.is_some() && outer_session == inherited
}

/// Report the recursion, then replace this engine with a clean shell.
fn recursive_launch() -> ! {
    let shell = clean_shell();
    let name = shell
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| shell.display().to_string());
    let suggestion = shell::Shell::from_name(&name)
        .map(|shell| format!(" --shell {}", shell.name()))
        .unwrap_or_default();
    eprintln!(
        "p11k: {}\n\
         p11k: {}\n\
         p11k:   [[ -z \"$P11K_ENGINE\" ]] && exec p11k{}",
        i18n::t("main-recursive-launch"),
        i18n::t("main-bootstrap-hint"),
        suggestion
    );
    use std::os::unix::process::CommandExt;
    let error = clean_shell_command(&shell).exec();
    eprintln!(
        "p11k: {}",
        i18n::t_args("main-cannot-exec-shell", &[("detail", &error.to_string())])
    );
    std::process::exit(1);
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recursion_fallback_skips_each_shells_startup_files() {
        let args = |shell: &str| {
            clean_shell_command(Path::new(shell))
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(args("/bin/zsh"), ["-f"]);
        assert_eq!(args("/usr/bin/bash"), ["--noprofile", "--norc"]);
        assert_eq!(args("/usr/bin/fish"), ["--no-config"]);
        assert_eq!(args("/usr/bin/pwsh"), ["-NoProfile", "-NoLogo"]);
        assert_eq!(args("/usr/local/bin/dash"), ["-f"]);
    }

    #[test]
    fn the_recursion_fallback_clears_the_marker() {
        let cmd = clean_shell_command(Path::new("/bin/zsh"));
        assert!(
            cmd.get_envs()
                .any(|(key, value)| key == "P11K_ENGINE" && value.is_none()),
            "the clean shell must not inherit the recursion marker"
        );
        assert!(
            cmd.get_envs()
                .any(|(key, value)| key == "ENV" && value.is_none()),
            "the clean shell must not inherit ENV"
        );
        for name in [
            "P11K_ACK",
            "P11K_ANNOUNCE",
            "P11K_ENGINE_SESSION",
            "P11K_LOGIN",
        ] {
            assert!(
                cmd.get_envs()
                    .any(|(key, value)| key == name && value.is_none()),
                "the clean shell must not inherit {name}"
            );
        }
    }

    #[test]
    fn only_an_outer_session_zdotdir_is_dropped_by_the_clean_shell() {
        use std::ffi::OsStr;
        let run = OsStr::new("/tmp/p11k/run-123");
        let user = OsStr::new("/home/user/.config/zsh");
        assert!(clean_shell_drops_zdotdir(Some(run), Some(run)));
        assert!(!clean_shell_drops_zdotdir(Some(run), Some(user)));
        assert!(!clean_shell_drops_zdotdir(None, Some(run)));
    }

    #[test]
    fn waiting_for_a_child_has_a_deadline() {
        let pair = native_pty_system()
            .openpty(PtySize::default())
            .expect("open pty");
        let mut command = portable_pty::CommandBuilder::new("sleep");
        command.arg("5");
        let mut child = pair.slave.spawn_command(command).expect("spawn sleep");
        drop(pair.slave);

        let started = Instant::now();
        assert!(
            wait_for_child(&mut *child, Duration::from_millis(50))
                .expect("wait")
                .is_none()
        );
        assert!(started.elapsed() < Duration::from_secs(1));

        child.kill().expect("kill sleep");
        child.wait().expect("reap sleep");
    }
}
