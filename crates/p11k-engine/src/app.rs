//! Engine process: startup, pty wiring and the event loop.

use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::Parser;
use portable_pty::{Child, ExitStatus, PtySize, native_pty_system};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use crate::pipe::nonblocking_pipe;
use signal_hook::consts::{SIGTERM, SIGWINCH};
use signal_hook::low_level::pipe as signal_pipe;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::async_runtime::AsyncRuntime;
use crate::cli::Cli;
use crate::config;
use crate::config::compile::CompiledTheme;
use crate::config::raw::TransientPrompt;
use crate::env::EnvironmentSnapshot;
use crate::escape::{CSI, ERASE_LINE, ESC, MarkerProtocol};
use crate::i18n;
use crate::logging;
use crate::prompt_state::PromptState;
use crate::protocol::{
    Announcement, Announcements, PromptAck, PromptPiece, PromptSignal, ResizeSignal,
};
use crate::pty::{RawMode, tty_size};
use crate::refresh::{PromptRefresh, RefreshOutcome, SignalAction};
use crate::render;
use crate::segments::RenderContext;
use crate::session;
use crate::shell;
use crate::terminal::warn_on_degraded_terminal;
use crate::terminal_state::{RepaintBlock, TerminalState};

/// PSReadLine has no resize event. The pwsh template binds F12 to `InvokePrompt`, which reruns
/// the prompt function and redraws the current input without submitting it.
const REDRAW_KEY: &[u8] = &[ESC, b'[', b'2', b'4', b'~'];

pub fn run() -> anyhow::Result<()> {
    i18n::init();
    // Capture the engine-start environment before any session setup. Prompt-time snapshots
    // replace `env` for each prompt; `env_static` keeps this snapshot for segments that need a
    // value inherited at engine start.
    let env_static = EnvironmentSnapshot::engine_static();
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
    let (resize_read, resize_write) = nonblocking_pipe().map_err(signal_setup)?;
    signal_pipe::register(SIGWINCH, resize_write.as_raw_fd()).map_err(signal_setup)?;
    let _resize_write = resize_write;
    // SIGTERM restores the terminal before the engine exits. A handler cannot call tcsetattr
    // directly, so it wakes the loop through a second pipe and the normal cleanup runs. Install
    // the handlers before raw mode: a SIGTERM in the gap would kill the engine with the terminal
    // still raw.
    let (terminate_read, terminate_write) = nonblocking_pipe().map_err(signal_setup)?;
    signal_pipe::register(SIGTERM, terminate_write.as_raw_fd()).map_err(signal_setup)?;
    let _terminate_write = terminate_write;

    let raw = RawMode::enter(std::io::stdin()).map_err(|error| {
        anyhow::anyhow!(i18n::t_args(
            "engine-raw-mode-failed",
            &[("error", &error.to_string())]
        ))
    })?;

    // Test-only stop at the raw-mode boundary. The SIGTERM ordering test needs the process
    // stopped after the handler is installed and raw mode is entered; stopping it here works
    // without a debugger on Linux and macOS. Release builds have no test-segments feature.
    #[cfg(feature = "test-segments")]
    if let Some(ready) = std::env::var_os("P11K_TEST_RAW_READY") {
        let _ = std::fs::write(&ready, format!("{}\n", std::process::id()));
        let _ =
            rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::STOP);
    }

    let mut stdin = std::io::stdin();
    let master_fd = master
        .as_raw_fd()
        .expect("pty master fd is available on unix");
    // SAFETY: `master` owns the descriptor and outlives the loop. portable-pty exposes only
    // `as_raw_fd`, not `AsFd`, so the borrow cannot be checked by the compiler.
    let master_fd = unsafe { BorrowedFd::borrow_raw(master_fd) };

    let mut terminal = TerminalState::new(std::io::stdout(), terminal_rows, terminal_cols);
    let mut buf = [0u8; 4096];
    let startup_cwd = std::env::current_dir().map_err(|error| {
        anyhow::anyhow!(i18n::t_args(
            "engine-current-dir-failed",
            &[("error", &error.to_string())]
        ))
    })?;
    let mut system = System::new().ok();
    let mut prompt_signal = PromptSignal::new();
    let mut announcements = Announcements::new();
    let mut prompt = PromptRefresh::new();
    // The environment used by prompt, command and input-row renders. It starts at the
    // engine-start snapshot and is replaced from the shell's report on every prompt.
    let mut prompt_env = Arc::clone(&env_static);
    // The shell state used by prompt, command and input-row renders. It starts empty and is
    // replaced from the shell's state snapshot on every prompt.
    let mut prompt_state = Arc::new(PromptState::empty());
    // The prompt generation whose state is current. Editing updates are only accepted for it.
    let mut prompt_generation = 0u64;
    // An editing update can arrive before the prompt-ready signal while zle and the engine
    // drain the same announce batch. Keep it so the signal paints the updated header.
    let mut edit_pending = false;
    // An async or edit refresh that arrived before the prompt's cursor anchor was available is
    // retried once the anchor reply arrives.
    let mut deferred_refresh = false;
    // A resize repaint waits for its cursor query before deciding which old header rows are
    // visible and may be removed. The plan holds the rendered header and the old header height.
    let mut pending_refresh: Option<PendingRefresh> = None;
    // The newest WINCH notification from the fish prompt handler. It is consumed by the prompt
    // signal it belongs to and checked against the terminal size and prompt generation.
    let mut pending_resize: Option<ResizeSignal> = None;
    // The most recent fish resize notification for the current prompt. Fish can repaint a cached
    // prompt marker on a later keypress before it invokes fish_prompt again; that signal is still
    // checked against this notification and the prompt generation.
    let mut last_resize: Option<ResizeSignal> = None;
    let mut async_runtime = AsyncRuntime::new().map_err(|error| {
        anyhow::anyhow!(i18n::t_args(
            "engine-async-wake-failed",
            &[("error", &error.to_string())]
        ))
    })?;
    let mut request_revision = 0u64;
    let osc = MarkerProtocol::detect();
    let mut terminated = false;
    loop {
        let released = terminal.expire()?;
        if terminal.take_refresh_failed() {
            pending_refresh = None;
        }
        if !released.is_empty() {
            writer.write_all(&released)?;
            writer.flush()?;
        }
        let (stdin_ready, master_ready, resize_ready, terminate_ready, async_ready, announce_ready) = {
            let stdin_fd = stdin.as_fd();
            let announce_fd = announce.as_ref().map(session::Announce::fd);
            let mut fds = vec![
                PollFd::new(&stdin_fd, PollFlags::IN),
                PollFd::new(&master_fd, PollFlags::IN),
                PollFd::new(&resize_read, PollFlags::IN),
                PollFd::new(&terminate_read, PollFlags::IN),
                PollFd::new(async_runtime.wake_fd(), PollFlags::IN),
            ];
            if let Some(fd) = announce_fd.as_ref() {
                fds.push(PollFd::new(fd, PollFlags::IN));
            }
            let async_timeout = async_runtime.next_timeout(prompt.at_prompt());
            let terminal_timeout = terminal.next_timeout();
            let timeout = [async_timeout, terminal_timeout]
                .into_iter()
                .flatten()
                .min()
                .map(|duration| Timespec {
                    tv_sec: duration.as_secs() as i64,
                    tv_nsec: duration.subsec_nanos() as i64,
                });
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
                fds[4].revents().intersects(PollFlags::IN),
                fds.get(5)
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
                log::debug!("resize: {rows}x{cols}");
                master.resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })?;
                terminal_cols = cols;
                terminal_rows = rows;
                terminal.resize(rows, cols)?;
                pending_refresh = None;
                pending_resize = pending_resize.take().filter(|signal| {
                    signal.columns == terminal_cols && signal.rows == terminal_rows
                });
                deferred_refresh = false;
                // pwsh cannot hook the resize and has no redraw without a keypress. F12 is
                // bound to InvokePrompt in the pwsh template, so the prompt function runs
                // again, requests a new ack and redraws the current input.
                if matches!(selected_shell, Some(shell::Shell::Pwsh)) && prompt.at_prompt() {
                    writer.write_all(REDRAW_KEY)?;
                    writer.flush()?;
                }
            }
        }

        if announce_ready {
            let mut events = Vec::new();
            if let Some(announce) = &announce {
                let mut input = [0u8; 1024];
                loop {
                    match announce.read(&mut input) {
                        Ok(0) => break,
                        Ok(n) => {
                            announcements.push(&input[..n]);
                            events.extend(announcements.take_events());
                        }
                        Err(Errno::AGAIN) => break,
                        Err(Errno::INTR) => continue,
                        Err(error) => return Err(error.into()),
                    }
                }
            }
            for event in events {
                let generation = match event {
                    Announcement::ShellEvents(enabled) => {
                        prompt.set_shell_events(enabled);
                        continue;
                    }
                    Announcement::CommandSubmitted(generation) => {
                        prompt.record_command_submitted(generation);
                        continue;
                    }
                    Announcement::Editing(generation) => {
                        if generation != prompt_generation {
                            continue;
                        }
                        prompt_state =
                            load_edit_state(session.as_ref().ok(), &prompt_state, generation);
                        if !prompt.at_prompt() {
                            edit_pending = true;
                            continue;
                        }
                        edit_pending = false;
                        if config.is_some() && selected_shell.is_some() {
                            let refresh = HeaderRefresh {
                                config: &config,
                                shell: selected_shell,
                                columns: terminal_cols,
                                rows: terminal_rows,
                                env: &prompt_env,
                                env_static: &env_static,
                                state: &prompt_state,
                                osc,
                                cache: async_runtime.cache(),
                            };
                            if paint_refreshed_header(&mut prompt, &mut terminal, &refresh)?
                                == PaintOutcome::Deferred
                            {
                                deferred_refresh = true;
                            }
                            terminal.flush()?;
                        }
                        continue;
                    }
                    Announcement::Prompt(generation) => generation,
                };
                prompt_generation = generation;
                edit_pending = false;
                let cwd = child_cwd(child_pid, &mut system, &startup_cwd);
                // The shell writes its exported environment before this announce. Read it
                // before creating the render context so this prompt, its async plan and every
                // later command/input-row render use the same snapshot.
                prompt_env =
                    load_prompt_environment(session.as_ref().ok(), &env_static, generation);
                prompt_state = load_prompt_state(session.as_ref().ok(), generation);
                let transient_mode = config
                    .as_ref()
                    .map_or(TransientPrompt::Off, |theme| theme.layout.transient_prompt);
                // `same-dir` compares with the cwd of the last submitted command. A prompt
                // re-request before the shell's command event keeps this prompt's fold decision.
                let fold = transient_mode.folds(prompt.last_prompt_cwd(), &cwd);
                prompt.begin_request(generation, &cwd);
                if let (Some(theme), Some(shell)) = (config.as_ref(), selected_shell) {
                    let context = RenderContext::with_env(
                        &cwd,
                        shell,
                        terminal_cols,
                        terminal_rows,
                        Arc::clone(&prompt_env),
                        Arc::clone(&env_static),
                    )
                    .with_prompt_state(Arc::clone(&prompt_state));
                    async_runtime.plan(theme, &context);
                }
                request_revision = async_runtime.cache().revision();
                let rendered = render_current(
                    &config,
                    selected_shell,
                    &cwd,
                    terminal_cols,
                    terminal_rows,
                    &prompt_env,
                    &env_static,
                    &prompt_state,
                    async_runtime.cache(),
                );
                let transient_prompt = render::transient_prompt();
                let ack = rendered.as_ref().map_or_else(
                    || PromptAck {
                        header_rows: 0,
                        fold,
                        input_row: false,
                        input_left: String::new(),
                        input_right: String::new(),
                        right_indent: 0,
                        generation,
                        transient_prompt: transient_prompt.to_owned(),
                        prompt_text: String::new(),
                    },
                    |rendered| rendered.ack(generation, fold, transient_prompt),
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
                    // Without a theme there is no header to paint, but the prompt-ready signal
                    // still marks the start of the prompt; a marker-only prompt writes A on the
                    // input row so B/C/D stay paired with A.
                    let rendered = rendered
                        .or_else(|| Some(render::marker_only_prompt(terminal_cols, terminal_rows)));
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
            let forwarded = terminal.filter_input(&buf[..n]);
            prompt.input(&buf[..n]);
            if !forwarded.is_empty() {
                writer.write_all(&forwarded)?;
                writer.flush()?;
            }
            if !prompt.at_prompt() {
                terminal.stop_tracking()?;
                pending_refresh = None;
                pending_resize = None;
            }
        }
        if let Some((row, col)) = terminal.take_refresh_reply()
            && let Some(pending) = pending_refresh.take()
        {
            complete_refresh(
                &mut terminal,
                &mut prompt,
                pending,
                row as usize,
                col as usize,
                terminal_cols,
                terminal_rows,
                osc,
            )?;
            terminal.flush()?;
        }
        let anchor_ready = terminal.take_anchor_ready();

        if master_ready {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            for piece in prompt_signal.push(&buf[..n]) {
                match piece {
                    PromptPiece::Bytes(bytes) => terminal.write_shell(&bytes)?,
                    PromptPiece::CommandStart(generation) => {
                        prompt.record_command_started(generation)
                    }
                    PromptPiece::Resize(signal) => {
                        log::debug!(
                            "fish resize signal gen={} prompt={} size={}x{} offset={} reflow={} pending={} known={}",
                            signal.generation,
                            signal.prompt_generation,
                            signal.columns,
                            signal.rows,
                            signal.cursor_offset,
                            signal.reflow,
                            signal.pending_wrap,
                            signal.geometry_known,
                        );
                        if prompt.at_prompt() && signal.prompt_generation == prompt_generation {
                            pending_resize = Some(signal);
                            last_resize = Some(signal);
                        } else {
                            pending_resize = Some(signal);
                        }
                    }
                    PromptPiece::Signal(generation) => {
                        if pending_refresh.is_some() {
                            terminal.stop_tracking()?;
                            pending_refresh = None;
                        }
                        let resize_signal = pending_resize.take().or_else(|| {
                            last_resize.filter(|signal| {
                                signal.geometry_known
                                    && signal.prompt_generation == generation
                                    && signal.columns == terminal_cols
                                    && signal.rows == terminal_rows
                            })
                        });
                        match prompt.signal(generation) {
                            SignalAction::Paint(mut rendered) => {
                                terminal.begin_prompt_anchor()?;
                                deferred_refresh = false;
                                if edit_pending {
                                    if let Some(cwd) =
                                        prompt.current_prompt_cwd().map(Path::to_path_buf)
                                        && let Some(fresh) = render_current(
                                            &config,
                                            selected_shell,
                                            &cwd,
                                            terminal_cols,
                                            terminal_rows,
                                            &prompt_env,
                                            &env_static,
                                            &prompt_state,
                                            async_runtime.cache(),
                                        )
                                        && fresh.header_rows <= rendered.header_rows
                                    {
                                        rendered = fresh;
                                    }
                                    edit_pending = false;
                                }
                                if rendered.columns != terminal_cols
                                    || rendered.rows != terminal_rows
                                {
                                    match prompt.refresh(|cwd| {
                                        render_current(
                                            &config,
                                            selected_shell,
                                            cwd,
                                            terminal_cols,
                                            terminal_rows,
                                            &prompt_env,
                                            &env_static,
                                            &prompt_state,
                                            async_runtime.cache(),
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
                                        RefreshOutcome::Skipped | RefreshOutcome::Unchanged => {
                                            continue;
                                        }
                                    }
                                }
                                let auto_wrap = terminal.auto_wrap();
                                paint_prompt_header_after_ack(
                                    &mut terminal,
                                    &mut prompt,
                                    &rendered,
                                    terminal_cols,
                                    osc,
                                    0,
                                    auto_wrap,
                                )?;
                                terminal.note_paint(0);
                                if async_runtime.cache().revision() != request_revision {
                                    let refresh = HeaderRefresh {
                                        config: &config,
                                        shell: selected_shell,
                                        columns: terminal_cols,
                                        rows: terminal_rows,
                                        env: &prompt_env,
                                        env_static: &env_static,
                                        state: &prompt_state,
                                        osc,
                                        cache: async_runtime.cache(),
                                    };
                                    if paint_refreshed_header(&mut prompt, &mut terminal, &refresh)?
                                        == PaintOutcome::Deferred
                                    {
                                        deferred_refresh = true;
                                    }
                                    request_revision = async_runtime.cache().revision();
                                }
                            }
                            SignalAction::Refresh => {
                                deferred_refresh = false;
                                match prompt.refresh(|cwd| {
                                    render_current(
                                        &config,
                                        selected_shell,
                                        cwd,
                                        terminal_cols,
                                        terminal_rows,
                                        &prompt_env,
                                        &env_static,
                                        &prompt_state,
                                        async_runtime.cache(),
                                    )
                                }) {
                                    RefreshOutcome::Painted(rendered) => {
                                        let old_header_rows = prompt
                                            .painted_header_total_rows(terminal_cols)
                                            .unwrap_or(rendered.header_rows);
                                        let resize_confirmed = match (selected_shell, resize_signal)
                                        {
                                            (Some(shell::Shell::Fish), Some(signal)) => {
                                                signal.geometry_known
                                                    && signal.prompt_generation == generation
                                                    && signal.columns == terminal_cols
                                                    && signal.rows == terminal_rows
                                            }
                                            (Some(shell::Shell::Fish), None) => false,
                                            _ => true,
                                        };
                                        let pending_wrap = resize_signal
                                            .filter(|signal| {
                                                !signal.reflow && signal.cursor_offset == 0
                                            })
                                            .is_some_and(|signal| signal.pending_wrap);
                                        if terminal.begin_refresh_anchor()? {
                                            pending_refresh = Some(PendingRefresh {
                                                rendered,
                                                old_header_rows,
                                                generation,
                                                resize: resize_signal,
                                                resize_confirmed,
                                                pending_wrap,
                                            });
                                            if async_runtime.cache().revision() != request_revision
                                            {
                                                deferred_refresh = true;
                                                request_revision = async_runtime.cache().revision();
                                            }
                                        } else {
                                            let auto_wrap = terminal.auto_wrap();
                                            paint_prompt_header(
                                                &mut terminal,
                                                &mut prompt,
                                                &rendered,
                                                terminal_cols,
                                                osc,
                                                0,
                                                false,
                                                auto_wrap,
                                                0,
                                            )?;
                                            terminal.note_paint(0);
                                        }
                                    }
                                    RefreshOutcome::NeedsHandshake {
                                        current_rows,
                                        rendered_rows,
                                    } => {
                                        log::debug!(
                                            "header rows changed from {current_rows} to {rendered_rows}; waiting for a prompt ack"
                                        );
                                        terminal.begin_prompt_anchor()?;
                                    }
                                    RefreshOutcome::Skipped | RefreshOutcome::Unchanged => {
                                        terminal.begin_prompt_anchor()?;
                                    }
                                }
                            }
                            SignalAction::Ignore => {}
                        }
                    }
                }
            }
            terminal.flush()?;
        }

        if (anchor_ready || master_ready)
            && deferred_refresh
            && prompt.at_prompt()
            && config.is_some()
            && selected_shell.is_some()
        {
            deferred_refresh = false;
            let refresh = HeaderRefresh {
                config: &config,
                shell: selected_shell,
                columns: terminal_cols,
                rows: terminal_rows,
                env: &prompt_env,
                env_static: &env_static,
                state: &prompt_state,
                osc,
                cache: async_runtime.cache(),
            };
            if paint_refreshed_header(&mut prompt, &mut terminal, &refresh)?
                == PaintOutcome::Deferred
            {
                deferred_refresh = true;
            }
            terminal.flush()?;
        }

        if async_ready {
            async_runtime.drain_wake()?;
            async_runtime.reap_exited_workers();
            let changed = async_runtime.apply_completions();
            if changed && prompt.at_prompt() {
                let refresh = HeaderRefresh {
                    config: &config,
                    shell: selected_shell,
                    columns: terminal_cols,
                    rows: terminal_rows,
                    env: &prompt_env,
                    env_static: &env_static,
                    state: &prompt_state,
                    osc,
                    cache: async_runtime.cache(),
                };
                if paint_refreshed_header(&mut prompt, &mut terminal, &refresh)?
                    == PaintOutcome::Deferred
                {
                    deferred_refresh = true;
                }
                terminal.flush()?;
            }
        }

        if prompt.at_prompt()
            && let (Some(_), Some(shell), Some(cwd)) =
                (config.as_ref(), selected_shell, prompt.current_prompt_cwd())
        {
            let context = RenderContext::with_env(
                cwd,
                shell,
                terminal_cols,
                terminal_rows,
                Arc::clone(&prompt_env),
                Arc::clone(&env_static),
            )
            .with_prompt_state(Arc::clone(&prompt_state));
            if async_runtime.fire_due(&context) {
                let refresh = HeaderRefresh {
                    config: &config,
                    shell: selected_shell,
                    columns: terminal_cols,
                    rows: terminal_rows,
                    env: &prompt_env,
                    env_static: &env_static,
                    state: &prompt_state,
                    osc,
                    cache: async_runtime.cache(),
                };
                if paint_refreshed_header(&mut prompt, &mut terminal, &refresh)?
                    == PaintOutcome::Deferred
                {
                    deferred_refresh = true;
                }
                terminal.flush()?;
            }
        }
        if !prompt.at_prompt() {
            terminal.stop_tracking()?;
            pending_refresh = None;
        }
    }

    // Cancel pending segment work and give cooperative workers a bounded chance to kill their
    // children before the process exits; `process::exit` below skips destructors.
    async_runtime.shutdown();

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

fn load_prompt_environment(
    session: Option<&session::SessionDir>,
    env_static: &Arc<EnvironmentSnapshot>,
    generation: u64,
) -> Arc<EnvironmentSnapshot> {
    let Some(session) = session else {
        // The session directory could not be created, so no template wrote a snapshot. The
        // engine already reported that startup failure; the startup environment remains the
        // only available environment.
        return Arc::clone(env_static);
    };
    match EnvironmentSnapshot::read_file(&session.env_path()) {
        Ok(snapshot) if snapshot.generation() == Some(generation) => {
            if snapshot.is_empty() {
                log::warn!(
                    "cannot use the shell environment snapshot; it has no variables: using the engine-start environment"
                );
                Arc::clone(env_static)
            } else {
                Arc::new(snapshot)
            }
        }
        Ok(_) => {
            log::warn!(
                "cannot use the shell environment snapshot; it does not belong to this prompt generation: using the engine-start environment"
            );
            Arc::clone(env_static)
        }
        Err(error) => {
            // Log only the failure kind: the snapshot contains the user's environment values.
            log::warn!(
                "cannot use the shell environment snapshot; using the engine-start environment: {error}"
            );
            Arc::clone(env_static)
        }
    }
}

fn load_prompt_state(session: Option<&session::SessionDir>, generation: u64) -> Arc<PromptState> {
    let Some(session) = session else {
        return Arc::new(PromptState::empty());
    };
    match PromptState::read_file(&session.state_path()) {
        Ok(state) if state.generation() == Some(generation) => Arc::new(state),
        Ok(_) => {
            log::warn!(
                "cannot use the shell state snapshot; it does not belong to this prompt generation"
            );
            Arc::new(PromptState::empty())
        }
        Err(error) => {
            // Log only the failure kind; the state contains paths and shell state.
            log::warn!("cannot use the shell state snapshot; using an empty state: {error}");
            Arc::new(PromptState::empty())
        }
    }
}

fn load_edit_state(
    session: Option<&session::SessionDir>,
    base: &Arc<PromptState>,
    generation: u64,
) -> Arc<PromptState> {
    let Some(session) = session else {
        return Arc::clone(base);
    };
    match PromptState::read_file(&session.edit_path()) {
        Ok(edit) if edit.generation() == Some(generation) => Arc::new(base.with_editing(&edit)),
        Ok(_) => {
            log::warn!(
                "cannot use the shell edit snapshot; it does not belong to this prompt generation"
            );
            Arc::clone(base)
        }
        Err(error) => {
            log::warn!(
                "cannot use the shell edit snapshot; keeping the last editing state: {error}"
            );
            Arc::clone(base)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_current(
    config: &Option<CompiledTheme>,
    shell: Option<shell::Shell>,
    cwd: &Path,
    columns: u16,
    rows: u16,
    env: &Arc<EnvironmentSnapshot>,
    env_static: &Arc<EnvironmentSnapshot>,
    state: &Arc<PromptState>,
    cache: &crate::async_runtime::AsyncCache,
) -> Option<render::RenderedPrompt> {
    let (Some(config), Some(shell)) = (config.as_ref(), shell) else {
        return None;
    };
    let context = RenderContext::with_env(
        cwd,
        shell,
        columns,
        rows,
        Arc::clone(env),
        Arc::clone(env_static),
    )
    .with_prompt_state(Arc::clone(state));
    match render::render_prompt(config, &context, cache) {
        Ok(rendered) => Some(rendered),
        Err(error) => {
            log::warn!("prompt render failed: {error:#}");
            None
        }
    }
}

/// Paint the header over the rows the shell reserved, after removing rows of the previous header
/// that the new header does not cover. Clearing before the paint keeps the result correct whether
/// the terminal kept those rows above the prompt or already moved them into scrollback: the paint
/// rewrites the complete header in either case.
/// The inputs needed to re-render the current prompt's header in place.
struct HeaderRefresh<'a> {
    config: &'a Option<CompiledTheme>,
    shell: Option<shell::Shell>,
    columns: u16,
    rows: u16,
    env: &'a Arc<EnvironmentSnapshot>,
    env_static: &'a Arc<EnvironmentSnapshot>,
    state: &'a Arc<PromptState>,
    osc: MarkerProtocol,
    cache: &'a crate::async_runtime::AsyncCache,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaintOutcome {
    Painted,
    Deferred,
    Skipped,
}

/// Paint the header over the rows the shell reserved, after removing rows of the previous header
/// that the new header does not cover. Clearing before the paint keeps the result correct whether
/// the terminal kept those rows above the prompt or already moved them into scrollback: the paint
/// rewrites the complete header in either case.
fn paint_refreshed_header(
    prompt: &mut PromptRefresh,
    terminal: &mut TerminalState<impl Write>,
    refresh: &HeaderRefresh<'_>,
) -> std::io::Result<PaintOutcome> {
    // Avoid rebuilding the header while the prompt's cursor anchor is still on its way.
    if let Err(block) = terminal.repaint_offset(0) {
        if block == RepaintBlock::PendingAnchor {
            log::debug!("header refresh deferred: {}", block.reason());
            return Ok(PaintOutcome::Deferred);
        }
        log::debug!("header refresh skipped: {}", block.reason());
        return Ok(PaintOutcome::Skipped);
    }
    match prompt.refresh_if_changed(|cwd| {
        render_current(
            refresh.config,
            refresh.shell,
            cwd,
            refresh.columns,
            refresh.rows,
            refresh.env,
            refresh.env_static,
            refresh.state,
            refresh.cache,
        )
    }) {
        RefreshOutcome::Painted(rendered) => {
            let below = match terminal.repaint_offset(rendered.header_rows) {
                Ok(below) => below,
                Err(RepaintBlock::PendingAnchor) => {
                    log::debug!(
                        "header refresh deferred: {}",
                        RepaintBlock::PendingAnchor.reason()
                    );
                    return Ok(PaintOutcome::Deferred);
                }
                Err(block) => {
                    log::debug!("header refresh skipped: {}", block.reason());
                    return Ok(PaintOutcome::Skipped);
                }
            };
            let old_total = prompt
                .painted_header_total_rows(refresh.columns)
                .unwrap_or(rendered.header_rows);
            let allow_delete = terminal
                .prompt_screen_row()
                .is_some_and(|row| row >= old_total);
            let auto_wrap = terminal.auto_wrap();
            let caret_col = terminal.cursor_col();
            paint_prompt_header(
                terminal,
                prompt,
                &rendered,
                refresh.columns,
                refresh.osc,
                below,
                allow_delete,
                auto_wrap,
                caret_col,
            )?;
            terminal.note_paint(below);
            Ok(PaintOutcome::Painted)
        }
        RefreshOutcome::NeedsHandshake {
            current_rows,
            rendered_rows,
        } => {
            log::debug!(
                "async header needs {rendered_rows} rows, ack reserved {current_rows}; waiting for a prompt ack"
            );
            Ok(PaintOutcome::Skipped)
        }
        RefreshOutcome::Skipped | RefreshOutcome::Unchanged => Ok(PaintOutcome::Skipped),
    }
}

/// A resize repaint deferred until the terminal answers the cursor query at its signal row.
struct PendingRefresh {
    rendered: render::RenderedPrompt,
    /// Painted header rows plus reflow extras at the current width, before this repaint.
    old_header_rows: usize,
    /// Prompt generation that requested the resize repaint.
    generation: u64,
    /// Fish WINCH geometry notification associated with this signal, when one was sent.
    resize: Option<ResizeSignal>,
    /// Whether the signal was paired with a valid fish resize notification or this shell does not
    /// emit one (the legacy resize redraw path for zsh, bash and pwsh).
    resize_confirmed: bool,
    /// Terminal cursor had a pending wrap at the signal and no cursor movement cleared it.
    pending_wrap: bool,
}

/// Write engine-generated terminal control bytes to the output without feeding them through the
/// cursor model; the tracker resumes from the confirmed prompt row afterwards.
struct DirectWriter<'a, W: Write>(&'a mut TerminalState<W>);

impl<W: Write> Write for DirectWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write_direct(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush_direct()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResizePlan {
    /// Delete extra old header rows above the prompt, then paint the new header at `prompt_row`.
    Delete { rows: usize, prompt_row: usize },
    /// The old header top is in scrollback: erase the confirmed visible old-header cells above
    /// the rows the new header will cover, without DL, and keep the prompt row unchanged.
    EraseOnly {
        new_top: usize,
        owned_start: usize,
        prompt_row: usize,
    },
    /// No old header rows overlap the new header; only paint the new header.
    PaintOnly { prompt_row: usize },
    /// Geometry or ownership is not confirmed: preserve the screen until a fresh prompt ack.
    Preserve,
}

/// Decide what a resize refresh may do at `signal_row`. Deletion is allowed only when the old
/// header is fully visible, every extra row is owned by the current p11k header, the new header
/// fits above the prompt row, and the resize notification/geometry is confirmed. A partially
/// scrolled old header may only erase its visible confirmed cells without DL; anything less
/// confirmed preserves the screen.
fn plan_resize_refresh(
    signal_row: usize,
    header_rows: usize,
    old_header_rows: usize,
    geometry_ok: bool,
    rows: u16,
) -> ResizePlan {
    let signal_row = signal_row.min(usize::from(rows.saturating_sub(1)));
    if !geometry_ok {
        return ResizePlan::Preserve;
    }
    let extra = old_header_rows.saturating_sub(header_rows);
    let old_header_top = signal_row as isize - old_header_rows as isize;
    let available_above = signal_row.saturating_sub(header_rows);
    if old_header_rows > 0 && extra > 0 {
        if old_header_top >= 0 && signal_row >= header_rows {
            let removable = extra.min(available_above);
            if removable > 0 {
                return ResizePlan::Delete {
                    rows: removable,
                    prompt_row: signal_row - removable,
                };
            }
            return ResizePlan::Preserve;
        }
        if old_header_top < 0 && signal_row >= header_rows {
            return ResizePlan::EraseOnly {
                new_top: signal_row - header_rows,
                owned_start: old_header_top.max(0) as usize,
                prompt_row: signal_row,
            };
        }
        return ResizePlan::Preserve;
    }
    if signal_row >= header_rows {
        ResizePlan::PaintOnly {
            prompt_row: signal_row,
        }
    } else {
        ResizePlan::Preserve
    }
}

/// Paint a resize refresh after the cursor reply confirmed the signal row.
///
/// The plan decides whether rows may be deleted. Unknown geometry or a prompt row that cannot
/// hold the new header preserves the screen; a partially scrolled old header erases only its
/// confirmed visible old-header cells without DL.
#[allow(clippy::too_many_arguments)]
fn complete_refresh(
    terminal: &mut TerminalState<impl Write>,
    prompt: &mut PromptRefresh,
    pending: PendingRefresh,
    signal_row: usize,
    signal_col: usize,
    columns: u16,
    rows: u16,
    osc: MarkerProtocol,
) -> std::io::Result<()> {
    let rendered = pending.rendered;
    let header_rows = rendered.header_rows;
    let signal_row = signal_row.min(usize::from(rows.saturating_sub(1)));
    let geometry_ok = pending.resize_confirmed
        && pending.resize.as_ref().is_none_or(|signal| {
            signal.geometry_known
                && signal.columns == columns
                && signal.rows == rows
                && signal.prompt_generation == pending.generation
        });
    let plan = plan_resize_refresh(
        signal_row,
        header_rows,
        pending.old_header_rows,
        geometry_ok,
        rows,
    );
    log::debug!(
        "resize refresh row={signal_row} col={signal_col} new_rows={header_rows} old_rows={} geometry={geometry_ok} plan={plan:?}",
        pending.old_header_rows
    );
    let reflow0_marker = pending.resize.is_some_and(|signal| !signal.reflow);
    let model_col = if reflow0_marker { signal_col } else { 0 };
    let auto_wrap = terminal.auto_wrap();
    match plan {
        ResizePlan::Delete { rows, prompt_row } => {
            {
                let mut out = DirectWriter(terminal);
                render::delete_reflowed_rows(&mut out, columns, rows, 0, 0, auto_wrap)?;
            }
            {
                let mut out = DirectWriter(terminal);
                render::paint_header(&mut out, &rendered.header, osc, 0)?;
            }
            if reflow0_marker || signal_col > 0 {
                terminal.write_direct(format!("{CSI}{}G", signal_col + 1).as_bytes())?;
            }
            terminal.complete_refresh_at(prompt_row, model_col, auto_wrap, pending.pending_wrap)?;
            prompt.record_paint(&rendered);
            if rows < pending.old_header_rows.saturating_sub(header_rows) {
                log::debug!(
                    "degraded resize refresh: removed {rows} confirmed rows; waiting for a fresh prompt"
                );
            }
        }
        ResizePlan::EraseOnly {
            new_top,
            owned_start,
            prompt_row,
        } => {
            let mut out = String::new();
            if new_top > owned_start {
                out.push_str(&format!("{CSI}1;1H"));
                for row in owned_start..new_top {
                    out.push_str(ERASE_LINE);
                    if row + 1 < new_top {
                        out.push_str(&format!("{CSI}1B"));
                    }
                }
            }
            out.push_str(&format!("{CSI}{};{}H", prompt_row + 1, signal_col + 1));
            terminal.write_direct(out.as_bytes())?;
            {
                let mut out = DirectWriter(terminal);
                render::paint_header(&mut out, &rendered.header, osc, 0)?;
            }
            if reflow0_marker || signal_col > 0 {
                terminal.write_direct(format!("{CSI}{}G", signal_col + 1).as_bytes())?;
            }
            terminal.complete_refresh_at(prompt_row, model_col, auto_wrap, pending.pending_wrap)?;
            prompt.record_paint(&rendered);
            log::debug!(
                "degraded resize refresh: old header top is in scrollback; erased confirmed cells without DL"
            );
        }
        ResizePlan::PaintOnly { prompt_row } => {
            {
                let mut out = DirectWriter(terminal);
                render::paint_header(&mut out, &rendered.header, osc, 0)?;
            }
            if reflow0_marker || signal_col > 0 {
                terminal.write_direct(format!("{CSI}{}G", signal_col + 1).as_bytes())?;
            }
            terminal.complete_refresh_at(prompt_row, model_col, auto_wrap, pending.pending_wrap)?;
            prompt.record_paint(&rendered);
        }
        ResizePlan::Preserve => {
            log::debug!(
                "resize refresh without confirmed prompt geometry or header space; preserving screen"
            );
            terminal.abandon_refresh()?;
        }
    }
    Ok(())
}

/// Paint the header after a prompt signal created a new ack. The shell's redraw may have reused
/// a cached prompt row while the previous header reflowed above it, so row removal uses the
/// top-clamped ack path rather than the confirmed resize-refresh path.
fn paint_prompt_header_after_ack(
    stdout: &mut impl Write,
    prompt: &mut PromptRefresh,
    rendered: &render::RenderedPrompt,
    columns: u16,
    osc: MarkerProtocol,
    below: usize,
    auto_wrap: bool,
) -> std::io::Result<usize> {
    let clear_rows = prompt.rows_to_clear(columns, rendered.header_rows);
    if clear_rows > 0 {
        render::delete_reflowed_rows_from_top(
            stdout,
            columns,
            rendered.header_rows,
            clear_rows,
            below,
            auto_wrap,
        )?;
    }
    render::paint_header(stdout, &rendered.header, osc, below)?;
    prompt.record_paint(rendered);
    Ok(clear_rows)
}

#[allow(clippy::too_many_arguments)]
fn paint_prompt_header(
    stdout: &mut impl Write,
    prompt: &mut PromptRefresh,
    rendered: &render::RenderedPrompt,
    columns: u16,
    osc: MarkerProtocol,
    below: usize,
    allow_delete: bool,
    auto_wrap: bool,
    caret_col: usize,
) -> std::io::Result<usize> {
    let clear_rows = prompt.rows_to_clear(columns, rendered.header_rows);
    log::debug!(
        "paint prompt header rows={} clear={clear_rows} below={below} allow_delete={allow_delete} cols={columns} caret_col={caret_col} auto_wrap={auto_wrap}",
        rendered.header_rows
    );
    if clear_rows > 0 {
        if allow_delete {
            render::delete_reflowed_rows(stdout, columns, clear_rows, below, caret_col, auto_wrap)?;
        } else {
            log::debug!(
                "header refresh skipped deletion of {clear_rows} rows without confirmed ownership"
            );
        }
    }
    render::paint_header(stdout, &rendered.header, osc, below)?;
    prompt.record_paint(rendered);
    Ok(clear_rows)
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
            "P11K_ENV",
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
    fn a_repaint_removes_reflowed_rows_before_painting_the_header() {
        let theme = toml::from_str::<crate::config::raw::ThemeFile>(RESIZE_THEME)
            .expect("theme parses")
            .compile()
            .expect("theme compiles");
        let old_context = RenderContext::new("/tmp", shell::Shell::Zsh, 100, 24);
        let new_context = RenderContext::new("/tmp", shell::Shell::Zsh, 60, 24);
        let cache = crate::async_runtime::AsyncCache::default();
        let old = render::render_prompt(&theme, &old_context, &cache).expect("old prompt renders");
        let new = render::render_prompt(&theme, &new_context, &cache).expect("new prompt renders");
        let extra = old.reflow_extra_rows(60);
        assert!(
            extra > 0,
            "the old header must gain rows at the narrower width"
        );

        let mut prompt = PromptRefresh::new();
        prompt.record_paint(&old);
        assert_eq!(
            prompt.rows_to_clear(60, new.header_rows),
            old.reflow_extra_rows(60)
        );
        let mut painted = Vec::new();
        paint_prompt_header(
            &mut painted,
            &mut prompt,
            &new,
            60,
            MarkerProtocol::FinalTerm,
            0,
            true,
            true,
            0,
        )
        .expect("paint");

        let mut expected = Vec::new();
        render::delete_reflowed_rows(&mut expected, 60, extra, 0, 0, true).expect("remove");
        render::paint_header(&mut expected, &new.header, MarkerProtocol::FinalTerm, 0)
            .expect("paint");
        assert_eq!(painted, expected);
    }

    const RESIZE_THEME: &str = r#"
        version = 1

        [layout]
        left = [[{ text = "TOP-MARK" }], [{ text = "BOTTOM-MARK" }]]
        right = [[{ text = "RIGHT-MARK" }]]
        prompt-add-newline = 1
        show-ruler = true

        [layout.input]
        left = [[{ text = "IN>" }]]
        right = [[{ text = "RP" }]]
    "#;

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

    #[test]
    fn prompt_environment_falls_back_to_engine_static() {
        let dir = std::env::temp_dir().join(format!(
            "p11k-app-env-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let session = session::SessionDir::at(dir.clone());
        let env_static = Arc::new(
            EnvironmentSnapshot::parse(b"P11K_TEST_ENV=engine-start\0ENGINE_ONLY=1\0")
                .expect("static snapshot"),
        );

        // Missing file (before any shell writes it): engine-start environment.
        let env = load_prompt_environment(Some(&session), &env_static, 1);
        assert!(Arc::ptr_eq(&env, &env_static));
        assert_eq!(env.get_str("P11K_TEST_ENV"), Some("engine-start"));

        // Empty precreated file: the shell did not write this prompt's snapshot.
        std::fs::write(session.env_path(), b"").unwrap();
        let env = load_prompt_environment(Some(&session), &env_static, 1);
        assert!(Arc::ptr_eq(&env, &env_static));

        // Malformed file: engine-start environment, no values in the log.
        std::fs::write(session.env_path(), b"BROKEN\0").unwrap();
        let env = load_prompt_environment(Some(&session), &env_static, 1);
        assert!(Arc::ptr_eq(&env, &env_static));

        // Valid file: the prompt snapshot replaces the startup environment, including for a
        // variable that the prompt removed. `env_static` still carries ENGINE_ONLY.
        std::fs::write(
            session.env_path(),
            b"P11K_TEST_ENV=prompt\0P11K_ENV_GENERATION=1\0",
        )
        .unwrap();
        let env = load_prompt_environment(Some(&session), &env_static, 1);
        assert!(!Arc::ptr_eq(&env, &env_static));
        assert_eq!(env.get_str("P11K_TEST_ENV"), Some("prompt"));
        assert_eq!(env.get_str("ENGINE_ONLY"), None);
        assert_eq!(env_static.get_str("ENGINE_ONLY"), Some("1"));

        // A valid snapshot from another generation is stale and is ignored.
        std::fs::write(
            session.env_path(),
            b"P11K_TEST_ENV=stale\0P11K_ENV_GENERATION=2\0",
        )
        .unwrap();
        let env = load_prompt_environment(Some(&session), &env_static, 1);
        assert!(Arc::ptr_eq(&env, &env_static));
        assert_eq!(env.get_str("P11K_TEST_ENV"), Some("engine-start"));

        // A snapshot with a matching generation but no variables is rejected.
        std::fs::write(session.env_path(), b"P11K_ENV_GENERATION=1\0").unwrap();
        let env = load_prompt_environment(Some(&session), &env_static, 1);
        assert!(Arc::ptr_eq(&env, &env_static));

        // No session directory: the fallback is still the startup environment.
        let env = load_prompt_environment(None, &env_static, 1);
        assert!(Arc::ptr_eq(&env, &env_static));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prompt_state_falls_back_to_empty_and_reads_valid_file() {
        let dir = std::env::temp_dir().join(format!(
            "p11k-app-state-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let session = session::SessionDir::at(dir.clone());

        // Missing file: the shell did not write a state snapshot.
        let state = load_prompt_state(Some(&session), 1);
        assert_eq!(state.cwd(), None);
        assert_eq!(state.exit_status(), None);

        // Empty file: the shell did not finish writing the state snapshot.
        std::fs::write(session.state_path(), b"").unwrap();
        let state = load_prompt_state(Some(&session), 1);
        assert_eq!(state.cwd(), None);

        // Malformed file: fall back to empty.
        std::fs::write(session.state_path(), b"PWD=/broken").unwrap();
        let state = load_prompt_state(Some(&session), 1);
        assert_eq!(state.cwd(), None);

        // A valid file from another generation is stale and is ignored.
        std::fs::write(
            session.state_path(),
            b"GENERATION=0\0PWD=/stale\0EXIT_STATUS=7\0",
        )
        .unwrap();
        let state = load_prompt_state(Some(&session), 1);
        assert_eq!(state.cwd(), None);

        // Valid file for this generation: logical cwd and exit status are available.
        std::fs::write(
            session.state_path(),
            b"GENERATION=1\0PWD=/logical\0EXIT_STATUS=7\0FIRST_PROMPT=0\0",
        )
        .unwrap();
        let state = load_prompt_state(Some(&session), 1);
        assert_eq!(state.cwd(), Some(PathBuf::from("/logical")));
        assert_eq!(state.exit_status(), Some(7));
        assert_eq!(state.first_prompt(), Some(false));

        // No session directory: empty state.
        let state = load_prompt_state(None, 1);
        assert_eq!(state.cwd(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edit_state_requires_matching_generation_and_overlays_editing_fields() {
        let dir = std::env::temp_dir().join(format!(
            "p11k-app-edit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let session = session::SessionDir::at(dir.clone());
        let base = Arc::new(
            PromptState::parse(b"GENERATION=2\0PWD=/work\0KEYMAP=main\0").expect("base state"),
        );

        std::fs::write(
            session.edit_path(),
            b"GENERATION=2\0KEYMAP=vicmd\0OVERWRITE=1\0REGION=1\0",
        )
        .unwrap();
        let state = load_edit_state(Some(&session), &base, 2);
        assert_eq!(state.cwd(), Some(PathBuf::from("/work")));
        assert_eq!(state.keymap(), Some("vicmd"));
        assert_eq!(state.overwrite(), Some(true));
        assert_eq!(state.region(), Some("1"));

        let stale = load_edit_state(Some(&session), &base, 3);
        assert_eq!(stale.keymap(), Some("main"));
        assert_eq!(stale.overwrite(), None);

        std::fs::write(session.edit_path(), b"BROKEN").unwrap();
        let broken = load_edit_state(Some(&session), &base, 2);
        assert_eq!(broken.keymap(), Some("main"));

        let no_session = load_edit_state(None, &base, 2);
        assert_eq!(no_session.keymap(), Some("main"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resize_plan_deletes_only_a_fully_visible_old_header() {
        // Old header rows 2..5, prompt at 5, new header 2 rows: one extra row is removable.
        assert_eq!(
            plan_resize_refresh(5, 2, 3, true, 24),
            ResizePlan::Delete {
                rows: 1,
                prompt_row: 4
            }
        );
        // Same geometry without a confirmed resize notification or with unknown geometry.
        assert_eq!(
            plan_resize_refresh(5, 2, 3, false, 24),
            ResizePlan::Preserve
        );
        // Prompt row too high for the new header: no deletion.
        assert_eq!(plan_resize_refresh(1, 2, 3, true, 24), ResizePlan::Preserve);
    }

    #[test]
    fn resize_plan_erases_confirmed_cells_when_old_header_top_is_in_scrollback() {
        // Old header spans rows -1..4 (5 rows), prompt at 4, new header 2 rows. Rows 0..2 are
        // confirmed old-header cells; no DL is permitted because the old top is not visible.
        assert_eq!(
            plan_resize_refresh(4, 2, 5, true, 24),
            ResizePlan::EraseOnly {
                new_top: 2,
                owned_start: 0,
                prompt_row: 4
            }
        );
        // New header taller than the prompt row: nothing can be erased or painted safely.
        assert_eq!(plan_resize_refresh(1, 2, 5, true, 24), ResizePlan::Preserve);
    }

    #[test]
    fn resize_plan_repaints_without_deletion_when_header_height_is_unchanged() {
        assert_eq!(
            plan_resize_refresh(5, 2, 2, true, 24),
            ResizePlan::PaintOnly { prompt_row: 5 }
        );
        // A missing header snapshot with no room above the prompt still preserves the screen.
        assert_eq!(plan_resize_refresh(0, 2, 0, true, 24), ResizePlan::Preserve);
    }
}
