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

/// Environment inherited from an outer p11k session. A nested engine removes these before
/// setting its own session values.
pub(crate) const SESSION_VARS: &[&str] = &[
    "P11K_ACK",
    "P11K_ANNOUNCE",
    "P11K_EDIT",
    "P11K_ENGINE",
    "P11K_ENGINE_PID",
    "P11K_ENGINE_SESSION",
    "P11K_ENGINE_TOKEN",
    "P11K_ENV",
    "P11K_FISH_INIT",
    "P11K_INSTANT",
    "P11K_LOG_FILE",
    "P11K_OSC",
    "P11K_LOGIN",
    "P11K_PREFIX_ERR",
    "P11K_PREFIX_OK",
    "P11K_PWSH_INIT",
    "P11K_RC",
    "P11K_SHELL",
    "P11K_STATE",
    "P11K_TRANSIENT_PROMPT",
    "P11K_USER_PROFILE",
    "P11K_USER_ZSHRC",
    "P11K_ZDOTDIR",
];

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
    let zsh_zdotdir = match selection {
        Selection::Supported {
            shell: Shell::Zsh, ..
        } => zsh_user_zdotdir(),
        _ => None,
    };
    let mut cmd = match selection {
        Selection::Supported { program, .. } | Selection::Unsupported { program, .. } => {
            CommandBuilder::new(program)
        }
    };
    // A p11k nested inside another p11k inherits the outer session's protocol variables and, on
    // zsh, its run directory as ZDOTDIR. The inner session owns new values and must not let the
    // outer template path or announce/ack paths leak in, even when it falls back to a shell
    // without templates.
    for name in SESSION_VARS {
        cmd.env_remove(name);
    }
    if let Selection::Supported { shell, .. } = selection {
        match shell {
            // zsh reads $ZDOTDIR/.zshrc; the template is that file.
            Shell::Zsh => {
                if let Some(path) = zsh_zdotdir {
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
                // This template owns the OSC 133/633 markers. Fish 4.9+ emits its own OSC 133
                // prompt marks by default; disable them so a terminal does not see two sets.
                cmd.arg("--features=no-mark-prompt");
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
        cmd.env(
            "P11K_OSC",
            crate::escape::MarkerProtocol::detect().env_value(),
        );
        cmd.env("P11K_ACK", session.ack_path());
        cmd.env("P11K_ANNOUNCE", session.announce_path());
        cmd.env("P11K_ENV", session.env_path());
        cmd.env("P11K_STATE", session.state_path());
        cmd.env("P11K_EDIT", session.edit_path());
        cmd.env("P11K_ENGINE_SESSION", session.path());
        cmd.env("P11K_SHELL", shell.name());
    }

    finish_command(cmd, log_path)
}

/// The user's ZDOTDIR for the inner zsh.
///
/// An outer p11k session exports its run directory as ZDOTDIR. A nested p11k must not treat that
/// directory as the user's config directory: the inner zsh would source the outer p11k template
/// instead of the new one, and the two prompt protocols would not understand each other.
fn zsh_user_zdotdir() -> Option<PathBuf> {
    let nonempty = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let vscode_injection = std::env::var("VSCODE_INJECTION").is_ok_and(|value| value == "1");
    zsh_user_zdotdir_from(
        nonempty("P11K_ENGINE_SESSION"),
        nonempty("ZDOTDIR"),
        nonempty("P11K_ZDOTDIR"),
        nonempty("USER_ZDOTDIR"),
        vscode_injection,
        dirs::home_dir(),
    )
}

fn zsh_user_zdotdir_from(
    outer_session: Option<PathBuf>,
    inherited: Option<PathBuf>,
    p11k_zdotdir: Option<PathBuf>,
    user_zdotdir: Option<PathBuf>,
    vscode_injection: bool,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    // VS Code/VSCodium launches zsh with ZDOTDIR pointed at its injection wrapper and keeps the
    // user's original value in USER_ZDOTDIR. p11k emits its own OSC 633 markers, so under that
    // injection it must load the user's real .zshrc instead of the wrapper that would install a
    // second integration. Without VSCODE_INJECTION an explicit ZDOTDIR stays authoritative.
    if vscode_injection && let Some(path) = user_zdotdir {
        // VS Code/Codium records its original ZDOTDIR in USER_ZDOTDIR. When an outer p11k
        // session was started under VSCodium, that value can be the outer session's own run
        // directory; sourcing it in the nested shell would run the outer p11k template instead
        // of the user's rc. Treat a session directory as leaked state and use the home directory.
        let leaked_session = outer_session.as_ref() == Some(&path)
            || inherited.as_ref() == Some(&path)
            || is_p11k_session_dir(&path);
        if leaked_session {
            return p11k_zdotdir.or(home);
        }
        return Some(path);
    }
    if let Some(path) = inherited
        && outer_session.as_ref() != Some(&path)
    {
        return Some(path);
    }
    p11k_zdotdir.or(user_zdotdir).or(home)
}

/// Whether a directory is one of p11k's own runtime/template directories rather than a user
/// ZDOTDIR. Both nested p11k generations write a recognizable `.zshrc` marker there. Stale
/// directories that have already been removed are recognized by p11k's naming schemes.
fn is_p11k_session_dir(path: &Path) -> bool {
    if has_p11k_template_marker(path) {
        return true;
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some(parent) = path.parent() else {
        return false;
    };
    // Legacy sessions live in `<state>/p11k/run-<pid>`.
    if parent.file_name().and_then(|name| name.to_str()) == Some("p11k")
        && name
            .strip_prefix("run-")
            .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return true;
    }
    // New sessions are `tempfile` directories named `p11k-*` under the runtime or temp dir.
    if name.starts_with("p11k-") {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        if parent == std::env::temp_dir() || runtime.as_deref() == Some(parent) {
            return true;
        }
    }
    false
}

/// Read only a bounded prefix of `.zshrc` and require a regular file first, so a FIFO, device or
/// huge file at a user ZDOTDIR path cannot block startup.
fn has_p11k_template_marker(path: &Path) -> bool {
    let zshrc = path.join(".zshrc");
    let Ok(metadata) = std::fs::metadata(&zshrc) else {
        return false;
    };
    if !metadata.is_file() || metadata.len() > 64 * 1024 {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(&zshrc) else {
        return false;
    };
    let mut prefix = [0u8; 64];
    let mut read = 0;
    while read < prefix.len() {
        match std::io::Read::read(&mut file, &mut prefix[read..]) {
            Ok(0) | Err(_) => break,
            Ok(count) => read += count,
        }
    }
    let prefix = &prefix[..read];
    prefix.starts_with(b"# p11k shell layer:") || prefix.starts_with(b"# p11k engine bootstrap")
}

/// Start the selected shell without the templates. Used when the state directory cannot hold
/// the session files; the user still gets an interactive shell with the recursion marker.
pub fn command_without_templates(
    selection: &Selection,
    log_path: Option<&Path>,
    login: bool,
) -> anyhow::Result<CommandBuilder> {
    let mut cmd = match selection {
        Selection::Supported { program, .. } | Selection::Unsupported { program, .. } => {
            CommandBuilder::new(program)
        }
    };
    for name in SESSION_VARS {
        cmd.env_remove(name);
    }
    if let Selection::Supported { shell, .. } = selection {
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
    }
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
        assert_eq!(fish.get_env("P11K_ENGINE_SESSION"), Some(base.as_os_str()));
        assert_eq!(fish.get_env("P11K_ACK"), Some(base.join("ack").as_os_str()));
        assert_eq!(fish.get_env("P11K_ENV"), Some(base.join("env").as_os_str()));
        assert_eq!(
            fish.get_env("P11K_STATE"),
            Some(base.join("state").as_os_str())
        );
        assert_eq!(
            fish.get_env("P11K_EDIT"),
            Some(base.join("edit").as_os_str())
        );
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

    #[test]
    fn an_outer_p11k_session_dir_is_not_a_user_zdotdir() {
        let run = PathBuf::from("/tmp/p11k/run-123");
        let home = PathBuf::from("/home/user");
        let user_zdotdir = PathBuf::from("/home/user/.config/zsh");

        assert_eq!(
            zsh_user_zdotdir_from(
                Some(run.clone()),
                Some(run.clone()),
                None,
                None,
                false,
                Some(home.clone()),
            ),
            Some(home.clone())
        );
        assert_eq!(
            zsh_user_zdotdir_from(
                Some(run.clone()),
                Some(user_zdotdir.clone()),
                None,
                None,
                false,
                Some(home.clone()),
            ),
            Some(user_zdotdir.clone())
        );
        assert_eq!(
            zsh_user_zdotdir_from(None, Some(home.clone()), None, None, false, None),
            Some(home.clone())
        );
        // VSCodium sets ZDOTDIR to its injection wrapper, USER_ZDOTDIR to the user's value and
        // VSCODE_INJECTION=1.
        assert_eq!(
            zsh_user_zdotdir_from(
                None,
                Some(PathBuf::from("/tmp/vscode-shell-integration")),
                None,
                Some(user_zdotdir.clone()),
                true,
                Some(home.clone())
            ),
            Some(user_zdotdir.clone())
        );
        // A nested p11k under VSCodium: VSCodium records the outer p11k run directory as
        // USER_ZDOTDIR. That directory must not become the nested shell's user rc.
        assert_eq!(
            zsh_user_zdotdir_from(
                Some(run.clone()),
                Some(run.clone()),
                None,
                Some(run),
                true,
                Some(home.clone())
            ),
            Some(home.clone())
        );
        // A removed legacy run directory has no .zshrc marker left; its naming scheme is enough
        // to keep it out of the user's ZDOTDIR slot.
        assert_eq!(
            zsh_user_zdotdir_from(
                Some(PathBuf::from("/tmp/p11k/other-run")),
                Some(PathBuf::from("/tmp/p11k/third-run")),
                None,
                Some(PathBuf::from("/home/user/.local/state/p11k/run-4242")),
                true,
                Some(home.clone())
            ),
            Some(home.clone())
        );
        // The outer run directory stored in USER_ZDOTDIR can also be a different stale p11k
        // session directory left by an earlier legacy engine; its marker also falls back to home.
        let stale = tempfile::tempdir().unwrap();
        std::fs::write(
            stale.path().join(".zshrc"),
            "# p11k engine bootstrap -- protocol layer + user config.\n",
        )
        .unwrap();
        assert_eq!(
            zsh_user_zdotdir_from(
                Some(PathBuf::from("/tmp/p11k/other-run")),
                Some(PathBuf::from("/tmp/p11k/third-run")),
                None,
                Some(stale.path().to_path_buf()),
                true,
                Some(home.clone())
            ),
            Some(home.clone())
        );
        // An explicit ZDOTDIR stays authoritative outside VS Code's injection, even when
        // USER_ZDOTDIR leaked from an outer VS Code terminal.
        assert_eq!(
            zsh_user_zdotdir_from(
                None,
                Some(PathBuf::from("/custom/zdotdir")),
                None,
                Some(user_zdotdir.clone()),
                false,
                Some(home)
            ),
            Some(PathBuf::from("/custom/zdotdir"))
        );
    }

    #[test]
    fn zsh_keeps_its_user_zdotdir_and_session_paths() {
        let base = std::env::temp_dir().join(format!("p11k-zsh-env-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = SessionDir::at(base.clone());
        let zsh = command(&supported(Shell::Zsh), None, false, &dir).unwrap();
        assert_eq!(zsh.get_env("ZDOTDIR"), Some(base.as_os_str()));
        assert_eq!(
            zsh.get_env("P11K_ZDOTDIR").map(PathBuf::from),
            zsh_user_zdotdir()
        );
        assert_eq!(zsh.get_env("P11K_ENGINE_SESSION"), Some(base.as_os_str()));
        assert_eq!(zsh.get_env("P11K_ACK"), Some(base.join("ack").as_os_str()));
        assert_eq!(zsh.get_env("P11K_ENV"), Some(base.join("env").as_os_str()));
        assert_eq!(
            zsh.get_env("P11K_STATE"),
            Some(base.join("state").as_os_str())
        );
        assert_eq!(
            zsh.get_env("P11K_EDIT"),
            Some(base.join("edit").as_os_str())
        );
        assert_eq!(zsh.get_env("P11K_LOGIN"), None);
    }

    #[test]
    fn session_variables_cover_template_and_login_environment() {
        for name in [
            "P11K_ACK",
            "P11K_ANNOUNCE",
            "P11K_EDIT",
            "P11K_ENGINE_SESSION",
            "P11K_ENV",
            "P11K_FISH_INIT",
            "P11K_LOGIN",
            "P11K_OSC",
            "P11K_PWSH_INIT",
            "P11K_RC",
            "P11K_STATE",
            "P11K_ZDOTDIR",
        ] {
            assert!(SESSION_VARS.contains(&name), "{name}");
        }
    }
}
