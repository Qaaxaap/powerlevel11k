//! Shell selection and the per-shell startup layer.
//!
//! `--shell` selects one of the four shells p11k can draw a header for. Without it, `$SHELL`
//! decides. A shell p11k does not know still starts, without the template, so the user keeps an
//! interactive shell instead of being dropped into a different one.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use clap::ValueEnum;
use portable_pty::CommandBuilder;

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

    fn from_name(name: &str) -> Option<Self> {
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

/// Build the command that starts the selected shell.
pub fn command(selection: &Selection, log_path: Option<&Path>) -> anyhow::Result<CommandBuilder> {
    let mut cmd = match selection {
        Selection::Supported { shell, program } => {
            let dir = session_dir()?;
            install_templates(&dir)?;
            let mut cmd = CommandBuilder::new(program);
            match shell {
                // zsh reads $ZDOTDIR/.zshrc; the template is that file.
                Shell::Zsh => {
                    cmd.env("ZDOTDIR", &dir);
                }
                // Only an interactive bash reads --rcfile.
                Shell::Bash => {
                    cmd.arg("--rcfile");
                    cmd.arg(dir.join("bash.rc"));
                }
                // fish reads $XDG_CONFIG_HOME/fish/config.fish.
                Shell::Fish => {
                    cmd.env("XDG_CONFIG_HOME", &dir);
                }
                // pwsh has no rcfile: -NoProfile drops the default profile and -Command runs the
                // template before the interactive session starts.
                Shell::Pwsh => {
                    cmd.arg("-NoProfile");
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

    cmd.env("P11K_ENGINE", "1");
    if let Some(path) = log_path {
        cmd.env("P11K_LOG_FILE", path);
    }
    cmd.cwd(std::env::current_dir()?);
    Ok(cmd)
}

fn session_dir() -> anyhow::Result<PathBuf> {
    let state =
        dirs::state_dir().ok_or_else(|| anyhow::anyhow!("cannot locate the state directory"))?;
    let dir = state
        .join("p11k")
        .join(format!("run-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn install_templates(dir: &Path) -> std::io::Result<()> {
    std::fs::write(dir.join(".zshrc"), include_str!("../templates/zsh.rc"))?;
    std::fs::write(dir.join("bash.rc"), include_str!("../templates/bash.rc"))?;
    std::fs::create_dir_all(dir.join("fish"))?;
    std::fs::write(
        dir.join("fish").join("config.fish"),
        include_str!("../templates/fish/config.fish"),
    )?;
    std::fs::write(dir.join("pwsh.ps1"), include_str!("../templates/pwsh.ps1"))?;
    Ok(())
}
