//! The per-session template directory and its cleanup.

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use rustix::fs::{CWD, Mode, OFlags, openat};
use rustix::io::Errno;
use rustix::process::{Pid, test_kill_process};

use crate::i18n;
use crate::protocol::PromptAck;

/// A per-session template directory. A clean exit removes it; a crash leaves it behind.
pub struct SessionDir {
    dir: PathBuf,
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

    #[cfg(test)]
    pub(crate) fn at(dir: PathBuf) -> Self {
        Self { dir }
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

impl Drop for SessionDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn session_dir() -> anyhow::Result<SessionDir> {
    let state = crate::paths::state_dir()
        .ok_or_else(|| anyhow::anyhow!(i18n::t("engine-state-dir-unavailable")))?;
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
    let announce = dir.join("announce");
    if let Err(error) = make_fifo(&announce) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(error.into());
    }
    Ok(SessionDir { dir })
}

/// Create the announce FIFO with mode 0600. `rustix::fs::mkfifoat` is not available on Apple;
/// `libc::mkfifoat` exists there and takes the same mode. The Linux path keeps the safe rustix
/// wrapper.
#[cfg(target_os = "macos")]
fn make_fifo(path: &Path) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "path contains NUL"))?;
    // SAFETY: `path` is a valid NUL-terminated string; `AT_FDCWD` is a valid directory fd. The
    // call has no output pointers.
    if unsafe { libc::mkfifoat(libc::AT_FDCWD, path.as_ptr(), 0o600 as libc::mode_t) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "macos"))]
fn make_fifo(path: &Path) -> std::io::Result<()> {
    rustix::fs::mkfifoat(CWD, path, Mode::from_raw_mode(0o600)).map_err(Into::into)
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
    fn the_ack_file_contains_the_prompt_shape() {
        use crate::protocol::PromptAck;

        let base = temp_base("ack");
        std::fs::create_dir_all(&base).unwrap();
        let session = SessionDir::at(base.clone());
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
        };
        session.write_ack(&ack).expect("write the ack");
        assert_eq!(
            std::fs::read_to_string(base.join("ack")).unwrap(),
            "4\n0\n1\n❯ \ngit \n2\n7\n❯ \n❯ \n"
        );
        assert!(!base.join("ack.tmp").exists());
    }

    #[test]
    fn an_invalid_ack_leaves_the_previous_ack_file_in_place() {
        use crate::protocol::PromptAck;

        let base = temp_base("ack-invalid");
        std::fs::create_dir_all(&base).unwrap();
        let session = SessionDir::at(base.clone());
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
        };
        session.write_ack(&valid).expect("write the valid ack");
        let invalid = PromptAck {
            input_left: "line\nbreak".to_owned(),
            ..valid.clone()
        };
        assert!(session.write_ack(&invalid).is_err());
        assert_eq!(
            std::fs::read_to_string(base.join("ack")).unwrap(),
            "2\n0\n1\n❯ \n\n1\n3\n❯ \n❯ \n"
        );
        assert!(!base.join("ack.tmp").exists());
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
