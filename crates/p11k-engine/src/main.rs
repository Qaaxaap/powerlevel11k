//! p11k engine, rewriting.

mod config;
mod i18n;
mod logging;
mod render;
mod shell;

use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::path::{Path, PathBuf};

use clap::Parser;
use portable_pty::{PtySize, native_pty_system};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::pipe::{PipeFlags, pipe_with};
use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};
use signal_hook::consts::SIGWINCH;
use signal_hook::low_level::pipe as signal_pipe;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// Command line. clap renders `--help` and `--version`; the engine's own messages are translated.
#[derive(Parser)]
#[command(
    name = "p11k",
    version,
    about = "p11k: a prompt engine that draws the header of zsh, bash, fish and pwsh prompts"
)]
struct Cli {
    /// inner shell to proxy
    #[arg(short = 's', long = "shell", value_enum)]
    shell: Option<shell::Shell>,

    /// start the inner shell as a login shell
    #[arg(short = 'l', long = "login")]
    login: bool,

    /// theme file
    #[arg(short = 'c', long = "config", value_name = "PATH")]
    config: Option<PathBuf>,
}

/// The real terminal in raw mode: every byte reaches the engine, and the shell in the pty
/// handles its own line editing and signals. The original attributes are restored on drop,
/// including on panic or an early return.
struct RawMode {
    stdin: std::io::Stdin,
    orig: Termios,
}

impl RawMode {
    fn enter(stdin: std::io::Stdin) -> std::io::Result<Self> {
        let orig = tcgetattr(&stdin)?;
        let mut raw = orig.clone();
        raw.make_raw();
        tcsetattr(&stdin, OptionalActions::Now, &raw)?;
        Ok(Self { stdin, orig })
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = tcsetattr(&self.stdin, OptionalActions::Now, &self.orig);
    }
}

fn main() -> anyhow::Result<()> {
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

    let Some((rows, cols)) = tty_size() else {
        anyhow::bail!("{}", i18n::t("engine-not-a-terminal"));
    };
    warn_on_degraded_terminal();

    let pair = native_pty_system().openpty(PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    })?;

    let session = shell::session_dir();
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
    let mut child = pair.slave.spawn_command(cmd)?;
    drop(pair.slave);
    let child_pid = child.process_id();
    let mut terminal_cols = cols;

    let master = pair.master;
    let mut reader = master.try_clone_reader()?;
    let mut writer = master.take_writer()?;

    let raw = RawMode::enter(std::io::stdin())?;

    // SIGWINCH wakes the loop through a non-blocking pipe. signal-hook writes one byte from the
    // handler; the read end is one more poll descriptor.
    let (resize_read, resize_write) = pipe_with(PipeFlags::NONBLOCK)?;
    signal_pipe::register(SIGWINCH, resize_write.as_raw_fd())?;
    let _resize_write = resize_write;

    let mut stdin = std::io::stdin();
    let master_fd = master
        .as_raw_fd()
        .expect("pty master fd is available on unix");
    // SAFETY: `master` owns the descriptor and outlives the loop. portable-pty exposes only
    // `as_raw_fd`, not `AsFd`, so the borrow cannot be checked by the compiler.
    let master_fd = unsafe { BorrowedFd::borrow_raw(master_fd) };

    let mut stdout = std::io::stdout();
    let mut buf = [0u8; 4096];
    let startup_cwd = std::env::current_dir()?;
    let mut system = System::new().ok();
    let mut prompt_signal = render::PromptSignal::new();
    loop {
        let (stdin_ready, master_ready, resize_ready) = {
            let stdin_fd = stdin.as_fd();
            let mut fds = [
                PollFd::new(&stdin_fd, PollFlags::IN),
                PollFd::new(&master_fd, PollFlags::IN),
                PollFd::new(&resize_read, PollFlags::IN),
            ];
            match poll(&mut fds, None) {
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            }
            (
                fds[0].revents().intersects(PollFlags::IN | PollFlags::HUP),
                fds[1].revents().intersects(PollFlags::IN | PollFlags::HUP),
                fds[2].revents().intersects(PollFlags::IN),
            )
        };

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
            if let Some((rows, cols)) = tty_size() {
                log::debug!("resize: {rows}x{cols}");
                master.resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })?;
                terminal_cols = cols;
            }
        }

        if stdin_ready {
            let n = stdin.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
            writer.flush()?;
        }

        if master_ready {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            let forwarded = prompt_signal.push(&buf[..n]);
            stdout.write_all(&forwarded)?;
            if prompt_signal.take_signals() > 0
                && let Some(config) = &config
            {
                let cwd = child_pid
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
                    .unwrap_or_else(|| startup_cwd.clone());
                if let Some(line) = config.header_line(&cwd) {
                    render::paint(&mut stdout, &line, terminal_cols)?;
                }
            }
            stdout.flush()?;
        }
    }

    drop(reader);
    drop(master);
    let status = child.wait()?;
    log::info!("engine exit: status={}", status.exit_code());
    drop(raw);
    drop(session);
    std::process::exit(status.exit_code() as i32);
}

/// Rows and columns of the real terminal, read from the descriptor the engine writes to.
fn tty_size() -> Option<(u16, u16)> {
    let size = tcgetwinsize(std::io::stdout()).ok()?;
    (size.ws_col > 0 && size.ws_row > 0).then_some((size.ws_row, size.ws_col))
}

/// zsh consults terminfo when it redraws the prompt. An empty or `dumb` terminal has no usable
/// entry, so the prompt may be painted in the wrong place. The shell still starts; this is a
/// warning, not a reason to exit.
///
/// bash will be exempt once it is supported: readline does not need terminfo.
fn warn_on_degraded_terminal() {
    let term = std::env::var("TERM").ok();
    let usable = term
        .as_deref()
        .is_some_and(|value| !value.is_empty() && !value.eq_ignore_ascii_case("dumb"));
    if !usable {
        let name = term
            .as_deref()
            .filter(|value| !value.is_empty())
            .unwrap_or("unset");
        eprintln!(
            "p11k: {}",
            i18n::t_args("engine-terminal-degraded", &[("term", name)])
        );
    }
}

/// The shell to fall back to after a recursive launch: `$SHELL`, or `/bin/sh` when it is unset.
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
    cmd.env_remove("P11K_ENGINE");
    // Interactive sh reads its startup file from ENV. A bootstrap line there would start p11k
    // again without the marker, so the clean shell must not inherit it.
    cmd.env_remove("ENV");
    cmd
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
    fn powershell_is_an_alias_for_pwsh() {
        let cli = Cli::try_parse_from(["p11k", "--shell", "powershell"]).expect("known alias");
        assert_eq!(cli.shell, Some(shell::Shell::Pwsh));
    }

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
    }
}
