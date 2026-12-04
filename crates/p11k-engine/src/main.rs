//! p11k engine, rewriting.

mod i18n;
mod logging;
mod shell;

use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};

use clap::Parser;
use portable_pty::{PtySize, native_pty_system};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::pipe::{PipeFlags, pipe_with};
use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};
use signal_hook::consts::SIGWINCH;
use signal_hook::low_level::pipe as signal_pipe;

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
    if let Some(shell) = cli.shell
        && !shell::available(shell)
    {
        eprintln!(
            "p11k: {}",
            i18n::t_args("shell-not-found", &[("shell", shell.name())])
        );
        std::process::exit(1);
    }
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

    let cmd = shell::command(&selection, log_path.as_deref(), cli.login)?;
    let mut child = pair.slave.spawn_command(cmd)?;
    drop(pair.slave);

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
            stdout.write_all(&buf[..n])?;
            stdout.flush()?;
        }
    }

    drop(reader);
    drop(master);
    let status = child.wait()?;
    log::info!("engine exit: status={}", status.exit_code());
    drop(raw);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powershell_is_an_alias_for_pwsh() {
        let cli = Cli::try_parse_from(["p11k", "--shell", "powershell"]).expect("known alias");
        assert_eq!(cli.shell, Some(shell::Shell::Pwsh));
    }
}
