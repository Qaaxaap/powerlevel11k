//! Shell selection and the per-shell startup layer.
//!
//! `--shell` selects one of the four shells p11k can draw a header for. Without it, `$SHELL`
//! decides. A shell p11k does not know still starts, without the template, so the user keeps an
//! interactive shell instead of being dropped into a different one.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use clap::ValueEnum;
use portable_pty::CommandBuilder;
use rustix::io::Errno;
use rustix::process::{Pid, test_kill_process};

/// The shells p11k supports.
#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum Shell {
    Zsh,
    Bash,
    Fish,
    #[value(alias = "powershell")]
    Pwsh,
}

impl Shell {
    pub fn name(self) -> &'static str {
        match self {
            Self::Zsh => "zsh",
            Self::Bash => "bash",
            Self::Fish => "fish",
            Self::Pwsh => "pwsh",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "zsh" => Some(Self::Zsh),
            "bash" => Some(Self::Bash),
            "fish" => Some(Self::Fish),
            "pwsh" | "powershell" => Some(Self::Pwsh),
            _ => None,
        }
    }
}

/// Whether the executable this shell starts is on PATH.
pub fn available(shell: Shell) -> bool {
    usable(Path::new(shell.name()))
}

/// What the engine starts.
pub enum Selection {
    /// A shell p11k supports: install the template and draw the header.
    Supported { shell: Shell, program: PathBuf },
    /// The user's `$SHELL`, or `/bin/sh` when it is missing or unusable. Start it without a
    /// template so the user still gets an interactive shell.
    Unsupported {
        program: PathBuf,
        requested: OsString,
        reason: UnsupportedReason,
    },
}

/// Why the engine is not using `$SHELL`.
pub enum UnsupportedReason {
    /// `$SHELL` is unset or empty.
    NotSet,
    /// `$SHELL` is not executable, or a bare name is not on PATH.
    Unusable,
    /// `$SHELL` is executable but not one of the four shells.
    Unknown,
}

/// `--shell` wins. Otherwise `$SHELL` is matched by its file name; an unknown shell is started
/// as-is without the p11k layer.
pub fn detect(cli: Option<Shell>) -> Selection {
    if let Some(shell) = cli {
        return Selection::Supported {
            shell,
            program: PathBuf::from(shell.name()),
        };
    }
    let Some(requested) = std::env::var_os("SHELL").filter(|value| !value.is_empty()) else {
        return Selection::Unsupported {
            program: PathBuf::from("/bin/sh"),
            requested: OsString::new(),
            reason: UnsupportedReason::NotSet,
        };
    };
    let shell = PathBuf::from(&requested);
    if !usable(&shell) {
        return Selection::Unsupported {
            program: PathBuf::from("/bin/sh"),
            requested,
            reason: UnsupportedReason::Unusable,
        };
    }
    if let Some(shell) = shell
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(Shell::from_name)
    {
        return Selection::Supported {
            shell,
            program: PathBuf::from(&requested),
        };
    }
    Selection::Unsupported {
        program: shell,
        requested,
        reason: UnsupportedReason::Unknown,
    }
}

/// A bare name is looked up in PATH; a path is checked directly.
fn usable(shell: &Path) -> bool {
    if shell.components().count() == 1 {
        return std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                let candidate = dir.join(shell);
                candidate.is_file() && is_executable(&candidate)
            })
        });
    }
    shell.is_file() && is_executable(shell)
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
}

/// A per-session template directory. A clean exit removes it; a crash leaves it behind and the
/// next start removes the stale directory.
pub struct SessionDir {
    dir: PathBuf,
}

impl SessionDir {
    pub fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for SessionDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Build the command that starts the selected shell.
pub fn command(
    selection: &Selection,
    log_path: Option<&Path>,
    login: bool,
    session: &SessionDir,
) -> anyhow::Result<CommandBuilder> {
    let dir = session.path();
    let cmd = match selection {
        Selection::Supported { shell, program } => {
            let mut cmd = CommandBuilder::new(program);
            match shell {
                // zsh reads $ZDOTDIR/.zshrc; the template is that file.
                Shell::Zsh => {
                    let user_zdotdir = std::env::var_os("ZDOTDIR")
                        .filter(|value| !value.is_empty())
                        .map(PathBuf::from)
                        .or_else(dirs::home_dir);
                    if let Some(path) = user_zdotdir {
                        cmd.env("P11K_ZDOTDIR", path);
                    }
                    cmd.env("ZDOTDIR", dir);
                    if login {
                        cmd.arg("-l");
                    }
                }
                // Only an interactive bash reads --rcfile.
                Shell::Bash => {
                    if login {
                        cmd.arg("-l");
                        // A login bash does not read --rcfile. The user's .bash_profile sources
                        // this file through P11K_RC.
                        cmd.env("P11K_RC", dir.join("bash.login.rc"));
                    } else {
                        cmd.arg("--rcfile");
                        cmd.arg(dir.join("bash.rc"));
                    }
                }
                // fish runs --init-command after the user's config, so the prompt wins without
                // redirecting XDG_CONFIG_HOME for the whole session.
                Shell::Fish => {
                    if login {
                        cmd.arg("-l");
                    }
                    cmd.arg("--init-command");
                    cmd.arg(format!(
                        "source '{}'",
                        dir.join("fish").join("p11k.fish").display()
                    ));
                }
                // pwsh has no rcfile: -NoProfile drops the default profile and -Command runs the
                // template before the interactive session starts.
                Shell::Pwsh => {
                    if login {
                        // -Login has to be the first argument. It runs /etc/profile and
                        // ~/.profile; a login pwsh also loads its PowerShell profile, so the
                        // template must not source it again.
                        cmd.arg("-Login");
                        cmd.env("P11K_LOGIN", "1");
                    } else {
                        cmd.arg("-NoProfile");
                    }
                    cmd.arg("-NoLogo");
                    cmd.arg("-NoExit");
                    cmd.arg("-Command");
                    cmd.arg(format!(". '{}'", dir.join("pwsh.ps1").display()));
                }
            }
            cmd.env("P11K_SHELL", shell.name());
            cmd
        }
        Selection::Unsupported { program, .. } => CommandBuilder::new(program),
    };

    finish_command(cmd, log_path)
}

/// Start the selected shell without the templates. Used when the state directory cannot hold
/// the session files; the user still gets an interactive shell with the recursion marker.
pub fn command_without_templates(
    selection: &Selection,
    log_path: Option<&Path>,
    login: bool,
) -> anyhow::Result<CommandBuilder> {
    let cmd = match selection {
        Selection::Supported { shell, program } => {
            let mut cmd = CommandBuilder::new(program);
            if login {
                match shell {
                    Shell::Zsh | Shell::Bash | Shell::Fish => {
                        cmd.arg("-l");
                    }
                    Shell::Pwsh => {
                        cmd.arg("-Login");
                    }
                }
            }
            cmd.env("P11K_SHELL", shell.name());
            cmd
        }
        Selection::Unsupported { program, .. } => CommandBuilder::new(program),
    };
    finish_command(cmd, log_path)
}

fn finish_command(
    mut cmd: CommandBuilder,
    log_path: Option<&Path>,
) -> anyhow::Result<CommandBuilder> {
    cmd.env("P11K_ENGINE", "1");
    if let Some(path) = log_path {
        cmd.env("P11K_LOG_FILE", path);
    }
    cmd.cwd(std::env::current_dir()?);
    Ok(cmd)
}

pub fn session_dir() -> anyhow::Result<SessionDir> {
    let state =
        dirs::state_dir().ok_or_else(|| anyhow::anyhow!("cannot locate the state directory"))?;
    session_dir_in(&state.join("p11k"))
}

fn session_dir_in(base: &Path) -> anyhow::Result<SessionDir> {
    std::fs::create_dir_all(base)?;
    remove_stale_runs(base);
    let dir = base.join(format!("run-{}", std::process::id()));
    match std::fs::create_dir(&dir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            std::fs::remove_dir_all(&dir)?;
            std::fs::create_dir(&dir)?;
        }
        Err(error) => return Err(error.into()),
    }
    if let Err(error) = install_templates(&dir) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(error.into());
    }
    Ok(SessionDir { dir })
}

/// Remove `run-<pid>` directories whose process is gone. A live pid keeps its directory: another
/// engine may own it.
fn remove_stale_runs(base: &Path) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    let own = std::process::id();
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix("run-"))
            .and_then(|rest| rest.parse::<i32>().ok())
            .filter(|pid| *pid > 0)
            .and_then(Pid::from_raw)
        else {
            continue;
        };
        if pid.as_raw_pid() as u32 == own {
            continue;
        }
        // `test_kill_process` sends signal 0. SRCH means no such process; any other error
        // (EPERM) means it exists but is not ours to signal, so keep its directory.
        match test_kill_process(pid) {
            Ok(()) => continue,
            Err(Errno::SRCH) => {
                let _ = std::fs::remove_dir_all(entry.path());
            }
            Err(_) => continue,
        }
    }
}

fn install_templates(dir: &Path) -> std::io::Result<()> {
    std::fs::write(
        dir.join(".zshenv"),
        include_str!("../templates/zsh/.zshenv"),
    )?;
    std::fs::write(
        dir.join(".zprofile"),
        include_str!("../templates/zsh/.zprofile"),
    )?;
    std::fs::write(dir.join(".zshrc"), include_str!("../templates/zsh/.zshrc"))?;
    std::fs::write(
        dir.join("bash.rc"),
        include_str!("../templates/bash/bash.rc"),
    )?;
    std::fs::write(
        dir.join("bash.login.rc"),
        include_str!("../templates/bash/login.rc"),
    )?;
    std::fs::create_dir_all(dir.join("fish"))?;
    std::fs::write(
        dir.join("fish").join("p11k.fish"),
        include_str!("../templates/fish/p11k.fish"),
    )?;
    std::fs::write(
        dir.join("pwsh.ps1"),
        include_str!("../templates/pwsh/p11k.ps1"),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_base(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("p11k-shell-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        base
    }

    #[test]
    fn stale_run_directories_are_removed() {
        let base = temp_base("stale");
        std::fs::create_dir_all(&base).unwrap();
        let dead = base.join("run-999999999");
        std::fs::create_dir(&dead).unwrap();

        let session = session_dir_in(&base).unwrap();
        assert!(!dead.exists(), "a run directory without a process is stale");
        let own = session.path().to_path_buf();
        assert!(own.is_dir());

        drop(session);
        assert!(!own.exists(), "a clean exit removes its run directory");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn live_run_directories_are_kept() {
        let base = temp_base("live");
        std::fs::create_dir_all(&base).unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let live = base.join(format!("run-{}", child.id()));
        std::fs::create_dir(&live).unwrap();

        let session = session_dir_in(&base).unwrap();
        let kept = live.is_dir();
        let _ = child.kill();
        let _ = child.wait();
        assert!(kept, "a live pid keeps its run directory");

        drop(session);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_existing_run_directory_is_replaced() {
        let base = temp_base("replace");
        std::fs::create_dir_all(&base).unwrap();
        let own = base.join(format!("run-{}", std::process::id()));
        std::fs::create_dir(&own).unwrap();
        std::fs::write(own.join("old"), "old").unwrap();

        let session = session_dir_in(&base).unwrap();
        assert!(
            !own.join("old").exists(),
            "a stale directory for a reused pid is replaced"
        );

        drop(session);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_negative_run_name_is_ignored() {
        let base = temp_base("negative");
        std::fs::create_dir_all(&base).unwrap();
        let invalid = base.join("run--1");
        std::fs::create_dir(&invalid).unwrap();

        let session = session_dir_in(&base).unwrap();
        assert!(invalid.is_dir(), "a negative pid must not be signalled");

        drop(session);
        let _ = std::fs::remove_dir_all(&base);
    }
}
