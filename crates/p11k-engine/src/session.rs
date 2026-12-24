//! The per-session template directory and its cleanup.

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use crate::protocol::PromptAck;
use rustix::fs::{CWD, Mode, OFlags, openat};
use rustix::io::Errno;

/// A per-session template directory. It lives in a private temporary directory: under
/// `$XDG_RUNTIME_DIR` when that is a valid XDG runtime directory, otherwise in the platform
/// temporary directory. `tempfile::TempDir` creates it with mode 0700 and removes it on drop;
/// a crash leaves it for the runtime/temporary directory's own cleanup.
pub struct SessionDir {
    dir: PathBuf,
    _temp: Option<tempfile::TempDir>,
}

/// The announce FIFO opened for the engine's poll loop.
///
/// The read end is non-blocking so a prompt request wakes the loop without waiting. The engine
/// also holds a write end so the FIFO stays open when the shell closes its own writer between
/// prompts; otherwise the read end would report EOF after the first request.
pub struct Announce {
    read: OwnedFd,
    _keepalive: OwnedFd,
}

impl Announce {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let flags = OFlags::CLOEXEC | OFlags::NONBLOCK;
        let read = openat(CWD, path, OFlags::RDONLY | flags, Mode::empty())
            .map_err(std::io::Error::from)?;
        let keepalive = openat(CWD, path, OFlags::WRONLY | flags, Mode::empty())
            .map_err(std::io::Error::from)?;
        Ok(Self {
            read,
            _keepalive: keepalive,
        })
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.read.as_fd()
    }

    pub fn read(&self, buf: &mut [u8]) -> Result<usize, Errno> {
        rustix::io::read(&self.read, buf)
    }
}

impl SessionDir {
    pub fn path(&self) -> &Path {
        &self.dir
    }

    pub fn ack_path(&self) -> PathBuf {
        self.dir.join("ack")
    }

    pub fn announce_path(&self) -> PathBuf {
        self.dir.join("announce")
    }

    /// The exported-environment snapshot the shell writes before announcing each prompt. The
    /// engine precreates it empty with mode 0600; a shell overwrites it with `KEY=VALUE\0`
    /// entries, and an empty file at read time means the shell did not write one.
    pub fn env_path(&self) -> PathBuf {
        self.dir.join("env")
    }

    /// The shell-state snapshot the shell writes before announcing each prompt. The engine
    /// precreates it empty with mode 0600, like the environment snapshot.
    pub fn state_path(&self) -> PathBuf {
        self.dir.join("state")
    }

    /// The editing-state snapshot written by zle hooks when the keymap, overwrite flag or visual
    /// region changes. The engine precreates it empty with mode 0600.
    pub fn edit_path(&self) -> PathBuf {
        self.dir.join("edit")
    }

    #[cfg(test)]
    pub(crate) fn at(dir: PathBuf) -> Self {
        Self { dir, _temp: None }
    }

    /// Write the prompt ack atomically so the shell never reads a partial shape.
    pub(crate) fn write_ack(&self, ack: &PromptAck) -> std::io::Result<()> {
        let text = ack
            .encode()
            .map_err(|message| std::io::Error::new(std::io::ErrorKind::InvalidInput, message))?;
        let path = self.ack_path();
        let temporary = self.dir.join("ack.tmp");
        std::fs::write(&temporary, text)?;
        std::fs::rename(temporary, path)
    }
}

pub fn session_dir() -> anyhow::Result<SessionDir> {
    let dirs = xdg::BaseDirectories::new();
    let runtime = dirs.get_runtime_directory().ok();
    let temp = choose_session_tempdir(runtime.map(|path| path.as_path()))?;
    prepare_session(temp).map_err(Into::into)
}

/// Pick the private temporary directory for one session. `XDG_RUNTIME_DIR` is used when
/// `xdg` accepts it (it must be an accessible, non-group/world-accessible directory); when it
/// is absent or unusable, `tempfile` falls back to the platform temporary directory (a per-user
/// `$TMPDIR` on macOS, `/tmp` or `$TMPDIR` on Linux). The returned directory is 0700 and is
/// removed when dropped.
fn choose_session_tempdir(runtime: Option<&Path>) -> std::io::Result<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt;

    let mut builder = tempfile::Builder::new();
    builder.prefix("p11k-");
    // `tempfile` creates directories with the process umask by default; the session directory
    // holds templates, the ack file and the environment snapshot, so ask for owner-only access.
    builder.permissions(std::fs::Permissions::from_mode(0o700));
    if let Some(runtime) = runtime {
        match builder.tempdir_in(runtime) {
            Ok(dir) => return Ok(dir),
            Err(error) => {
                log::warn!(
                    "cannot create a session directory in the runtime directory; using the temporary directory: {error}"
                );
            }
        }
    }
    builder.tempdir()
}

fn prepare_session(temp: tempfile::TempDir) -> std::io::Result<SessionDir> {
    let dir = temp.path().to_path_buf();
    install_templates(&dir)?;
    make_fifo(&dir.join("announce"))?;
    make_snapshot_file(&dir.join("env"))?;
    make_snapshot_file(&dir.join("state"))?;
    make_snapshot_file(&dir.join("edit"))?;
    Ok(SessionDir {
        dir,
        _temp: Some(temp),
    })
}

#[cfg(test)]
fn session_dir_in(base: &Path) -> std::io::Result<SessionDir> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::create_dir_all(base)?;
    let temp = tempfile::Builder::new()
        .prefix("p11k-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(base)?;
    prepare_session(temp)
}

/// Precreate the environment and prompt-state snapshot files with mode 0600 so the shell's
/// redirection keeps that mode when it truncates the file on each prompt. An empty file is the
/// fallback marker when a shell cannot write the snapshot.
fn make_snapshot_file(path: &Path) -> std::io::Result<()> {
    rustix::fs::openat(
        CWD,
        path,
        OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )
    .map_err(std::io::Error::from)?;
    Ok(())
}

/// Create the announce FIFO with mode 0600.
fn make_fifo(path: &Path) -> std::io::Result<()> {
    rustix::fs::mkfifoat(CWD, path, Mode::from_raw_mode(0o600)).map_err(Into::into)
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
    std::fs::write(
        dir.join("prompt.rc"),
        include_str!("../templates/bash/prompt.rc"),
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
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777
    }

    #[test]
    fn session_directory_is_private_and_cleaned_up() {
        let base = tempfile::tempdir().expect("base");
        let session = session_dir_in(base.path()).expect("session");
        let dir = session.path().to_path_buf();
        assert!(dir.is_dir());
        assert_eq!(mode(&dir), 0o700, "session directory is private");
        assert!(dir.starts_with(base.path()));
        let env = session.env_path();
        let metadata = std::fs::metadata(&env).expect("snapshot file exists");
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
        assert_eq!(metadata.len(), 0);
        let state = session.state_path();
        let metadata = std::fs::metadata(&state).expect("state file exists");
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
        assert_eq!(metadata.len(), 0);
        let edit = session.edit_path();
        let metadata = std::fs::metadata(&edit).expect("edit file exists");
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
        assert_eq!(metadata.len(), 0);
        let announce = std::fs::symlink_metadata(session.announce_path()).expect("announce");
        assert!(announce.file_type().is_fifo(), "announce is a FIFO");
        assert!(dir.join(".zshrc").is_file());
        assert!(dir.join("bash.rc").is_file());
        assert!(dir.join("fish/p11k.fish").is_file());
        assert!(dir.join("pwsh.ps1").is_file());
        drop(session);
        assert!(!dir.exists(), "dropping the session removes its directory");
    }

    #[test]
    fn runtime_directory_is_used_when_available() {
        let runtime = tempfile::tempdir().expect("runtime");
        std::fs::set_permissions(runtime.path(), std::fs::Permissions::from_mode(0o700))
            .expect("runtime mode");
        let dir = choose_session_tempdir(Some(runtime.path())).expect("session tempdir");
        assert_eq!(dir.path().parent(), Some(runtime.path()));
        assert_eq!(mode(dir.path()), 0o700);
        assert!(
            dir.path()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("p11k-")
        );
        let path = dir.path().to_path_buf();
        drop(dir);
        assert!(!path.exists());
    }

    #[test]
    fn missing_runtime_directory_falls_back_to_the_temporary_directory() {
        let dir = choose_session_tempdir(None).expect("session tempdir");
        assert_eq!(mode(dir.path()), 0o700);
        let parent = dir.path().parent().expect("parent");
        assert_eq!(
            std::fs::canonicalize(parent).unwrap(),
            std::fs::canonicalize(std::env::temp_dir()).unwrap()
        );
    }

    #[test]
    fn an_unusable_runtime_directory_falls_back_to_the_temporary_directory() {
        let runtime = tempfile::tempdir().expect("runtime");
        std::fs::set_permissions(runtime.path(), std::fs::Permissions::from_mode(0o500))
            .expect("runtime mode");
        // The directory is not writable; creation inside it fails and the temporary directory is
        // used instead. (Running as root would bypass the mode; skip that case.)
        // SAFETY: `geteuid` has no preconditions and does not dereference pointers.
        if unsafe { libc::geteuid() } != 0 {
            let dir = choose_session_tempdir(Some(runtime.path())).expect("session tempdir");
            assert_ne!(dir.path().parent(), Some(runtime.path()));
            assert_eq!(mode(dir.path()), 0o700);
        }
        let _ = std::fs::set_permissions(runtime.path(), std::fs::Permissions::from_mode(0o700));
    }

    #[test]
    fn the_ack_file_contains_the_prompt_shape() {
        use crate::protocol::PromptAck;

        let base = tempfile::tempdir().expect("base");
        let session = SessionDir::at(base.path().to_path_buf());
        let ack = PromptAck {
            header_rows: 4,
            fold: false,
            input_row: true,
            input_left: "❯ ".to_owned(),
            input_right: "git ".to_owned(),
            right_indent: 2,
            generation: 7,
            transient_prompt: "❯ ".to_owned(),
            prompt_text: "❯ ".to_owned(),
            input_left_columns: 2,
        };
        session.write_ack(&ack).expect("write the ack");
        assert_eq!(
            std::fs::read_to_string(base.path().join("ack")).unwrap(),
            "4\n0\n1\n❯ \ngit \n2\n7\n❯ \n❯ \n2\n"
        );
        assert!(!base.path().join("ack.tmp").exists());
    }

    #[test]
    fn an_invalid_ack_leaves_the_previous_ack_file_in_place() {
        use crate::protocol::PromptAck;

        let base = tempfile::tempdir().expect("base");
        let session = SessionDir::at(base.path().to_path_buf());
        let valid = PromptAck {
            header_rows: 2,
            fold: false,
            input_row: true,
            input_left: "❯ ".to_owned(),
            input_right: String::new(),
            right_indent: 1,
            generation: 3,
            transient_prompt: "❯ ".to_owned(),
            prompt_text: "❯ ".to_owned(),
            input_left_columns: 2,
        };
        session.write_ack(&valid).expect("write the valid ack");
        let invalid = PromptAck {
            input_left: "line\nbreak".to_owned(),
            ..valid.clone()
        };
        assert!(session.write_ack(&invalid).is_err());
        assert_eq!(
            std::fs::read_to_string(base.path().join("ack")).unwrap(),
            "2\n0\n1\n❯ \n\n1\n3\n❯ \n❯ \n2\n"
        );
        assert!(!base.path().join("ack.tmp").exists());
    }
}
