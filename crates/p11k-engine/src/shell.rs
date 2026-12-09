//! Shell selection and the per-shell startup layer.
//!
//! `--shell` selects one of the four shells p11k can draw a header for. Without it, `$SHELL`
//! decides. A shell p11k does not know still starts, without the template, so the user keeps an
//! interactive shell instead of being dropped into a different one.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use clap::ValueEnum;
use portable_pty::CommandBuilder;

use crate::i18n;
use crate::session::SessionDir;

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
                    cmd.env("P11K_FISH_INIT", dir.join("fish").join("p11k.fish"));
                    cmd.arg("--init-command");
                    cmd.arg("source \"$P11K_FISH_INIT\"");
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
                    cmd.env("P11K_PWSH_INIT", dir.join("pwsh.ps1"));
                    cmd.arg("-Command");
                    cmd.arg(". $env:P11K_PWSH_INIT");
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
    let cwd = std::env::current_dir().map_err(|error| {
        anyhow::anyhow!(i18n::t_args(
            "engine-current-dir-failed",
            &[("error", &error.to_string())]
        ))
    })?;
    cmd.cwd(cwd);
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionDir;

    fn supported(shell: Shell) -> Selection {
        Selection::Supported {
            shell,
            program: PathBuf::from(shell.name()),
        }
    }

    #[test]
    fn fish_and_pwsh_pass_the_template_path_through_the_environment() {
        // The test owns the directory, so SessionDir's drop removes exactly this one. The quote is
        // the character that broke the old inline quoting.
        let base = std::env::temp_dir().join(format!("p11k-shell-{}-'quote", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("quote directory");
        let dir = SessionDir::at(base.clone());

        let fish = command(&supported(Shell::Fish), None, false, &dir).unwrap();
        let fish_init = base.join("fish").join("p11k.fish");
        assert_eq!(fish.get_env("P11K_FISH_INIT"), Some(fish_init.as_os_str()));
        assert!(
            fish.get_argv()
                .iter()
                .any(|arg| arg == "source \"$P11K_FISH_INIT\"")
        );
        assert!(
            !fish
                .get_argv()
                .iter()
                .any(|arg| arg.to_string_lossy().contains("'quote"))
        );

        let pwsh = command(&supported(Shell::Pwsh), None, false, &dir).unwrap();
        let pwsh_init = base.join("pwsh.ps1");
        assert_eq!(pwsh.get_env("P11K_PWSH_INIT"), Some(pwsh_init.as_os_str()));
        assert!(
            pwsh.get_argv()
                .iter()
                .any(|arg| arg == ". $env:P11K_PWSH_INIT")
        );
        assert!(
            !pwsh
                .get_argv()
                .iter()
                .any(|arg| arg.to_string_lossy().contains("'quote"))
        );
    }
}
