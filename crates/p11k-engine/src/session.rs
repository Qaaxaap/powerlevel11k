//! The per-session template directory and its cleanup.

use std::path::{Path, PathBuf};

use rustix::io::Errno;
use rustix::process::{Pid, test_kill_process};

use crate::i18n;

/// A per-session template directory. A clean exit removes it; a crash leaves it behind.
pub struct SessionDir {
    dir: PathBuf,
}

impl SessionDir {
    pub fn path(&self) -> &Path {
        &self.dir
    }

    #[cfg(test)]
    pub(crate) fn at(dir: PathBuf) -> Self {
        Self { dir }
    }
}

impl Drop for SessionDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn session_dir() -> anyhow::Result<SessionDir> {
    let state = dirs::state_dir()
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
