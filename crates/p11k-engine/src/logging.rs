//! Engine diagnostics log.
//!
//! The log lives under the engine state directory, not `/tmp`: the bug report template asks for
//! it, and it should survive long enough for a user to attach it. Each engine writes its own
//! file, named by pid; a shared file would be split when one process rotates while another still
//! writes the renamed inode. `log4rs` owns the formatting, the level filter and the rotation.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use log4rs::append::rolling_file::RollingFileAppender;
use log4rs::append::rolling_file::policy::compound::CompoundPolicy;
use log4rs::append::rolling_file::policy::compound::roll::fixed_window::FixedWindowRoller;
use log4rs::append::rolling_file::policy::compound::trigger::size::SizeTrigger;
use log4rs::config::{Appender, Config, Root};
use log4rs::encode::pattern::PatternEncoder;
use rustix::io::Errno;
use rustix::process::{Pid, test_kill_process};

/// Rotate the log once it grows past this size. One generation is kept.
const MAX_LOG_BYTES: u64 = 1 << 20;

/// Dead sessions kept on disk. A crash closes the terminal, so the next engine must not delete
/// the previous session's log before the user can attach it. Live sessions are never removed.
const KEEP_LOGS: usize = 5;

/// A broken log must say so once, not on every prompt.
static WRITE_ERROR_REPORTED: AtomicBool = AtomicBool::new(false);

/// Install the global logger. The caller decides whether a failure is fatal; the engine keeps
/// running without a log, with the warning on stderr. The returned path is the session's log,
/// handed to the inner shell as `P11K_LOG_FILE`.
pub fn init(level: log::LevelFilter) -> anyhow::Result<PathBuf> {
    let path = log_path()?;

    // `log4rs` creates the parent directory itself. The archive uses the `.log.1` convention.
    let roller = FixedWindowRoller::builder()
        .base(1)
        .build(&format!("{}.{{}}", path.display()), 1)?;
    let policy = CompoundPolicy::new(Box::new(SizeTrigger::new(MAX_LOG_BYTES)), Box::new(roller));
    let appender = RollingFileAppender::builder()
        .encoder(Box::new(PatternEncoder::new(
            "[{d(%Y-%m-%d %H:%M:%S%.3f)}] [{l}] {m}{n}",
        )))
        .build(path.clone(), Box::new(policy))?;
    let config = Config::builder()
        .appender(Appender::builder().build("file", Box::new(appender)))
        .build(Root::builder().appender("file").build(level))?;

    let logger = log4rs::Logger::new_with_err_handler(
        config,
        Box::new(|error| {
            if !WRITE_ERROR_REPORTED.swap(true, Ordering::Relaxed) {
                eprintln!(
                    "p11k: {}",
                    crate::i18n::t_args("log-write-failed", &[("error", &error.to_string())])
                );
            }
        }),
    );
    let max_level = logger.max_log_level();
    log::set_boxed_logger(Box::new(logger))?;
    log::set_max_level(max_level);

    if let Some(dir) = path.parent() {
        cleanup_old_logs(dir);
    }
    Ok(path)
}

/// `$XDG_STATE_HOME/p11k/logs/p11k-engine-<pid>.log`, `~/.local/state/...` on Linux or
/// `~/Library/Application Support/...` on macOS when the variable is unset.
fn log_path() -> anyhow::Result<PathBuf> {
    let state = crate::paths::state_dir()
        .ok_or_else(|| anyhow::anyhow!(crate::i18n::t("engine-state-dir-unavailable")))?;
    Ok(state
        .join("p11k")
        .join("logs")
        .join(format!("p11k-engine-{}.log", std::process::id())))
}

/// Keep the newest [`KEEP_LOGS`] dead sessions, including their rotated `.log.1` archives. A live
/// session is skipped: unlinking its file would leave `P11K_LOG_FILE` pointing at nothing while
/// the engine keeps writing to the inode.
fn cleanup_old_logs(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    // `.log` and `.log.1` belong to the same session; group them by the part before `.log`.
    let mut sessions: HashMap<String, (SystemTime, Vec<PathBuf>)> = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some((key, _)) = name.split_once(".log") else {
            continue;
        };
        if !key.starts_with("p11k-engine-") {
            continue;
        }
        let modified = path
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let session = sessions
            .entry(key.to_string())
            .or_insert((modified, Vec::new()));
        session.0 = session.0.max(modified);
        session.1.push(path);
    }

    let mut dead: Vec<(SystemTime, Vec<PathBuf>)> = sessions
        .into_iter()
        .filter(|(key, _)| {
            !key.strip_prefix("p11k-engine-")
                .and_then(|pid| pid.parse::<u32>().ok())
                .is_some_and(session_alive)
        })
        .map(|(_, (modified, paths))| (modified, paths))
        .collect();
    if dead.len() <= KEEP_LOGS {
        return;
    }
    dead.sort_by_key(|(modified, _)| *modified);
    for (_, paths) in dead.iter().take(dead.len() - KEEP_LOGS) {
        for path in paths {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Whether a session pid still exists. `kill(pid, 0)` checks existence without sending a signal
/// and works on Linux and macOS; `/proc` does not exist on macOS. A permission error means the
/// process exists, and an unexpected error is treated as alive so a log is never deleted on doubt.
fn session_alive(pid: u32) -> bool {
    let Ok(raw) = i32::try_from(pid) else {
        return false;
    };
    let Some(pid) = Pid::from_raw(raw) else {
        return false;
    };
    match test_kill_process(pid) {
        Ok(()) => true,
        Err(Errno::SRCH) => false,
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn a_session_lives_only_while_its_pid_exists() {
        assert!(session_alive(std::process::id()));
        assert!(!session_alive(999_999_999));
    }

    #[test]
    fn keeps_the_newest_dead_sessions_and_their_archives() {
        let dir = std::env::temp_dir().join(format!("p11k-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for index in 0..(KEEP_LOGS + 2) {
            let pid = 900_000 + index;
            for suffix in [".log", ".log.1"] {
                let path = dir.join(format!("p11k-engine-{pid}{suffix}"));
                let file = std::fs::File::create(&path).unwrap();
                file.set_modified(UNIX_EPOCH + Duration::from_secs(index as u64))
                    .unwrap();
            }
        }
        // A live session must survive regardless of its age.
        let live = dir.join(format!("p11k-engine-{}.log", std::process::id()));
        std::fs::File::create(&live).unwrap();

        cleanup_old_logs(&dir);

        assert!(!dir.join("p11k-engine-900000.log").exists());
        assert!(!dir.join("p11k-engine-900000.log.1").exists());
        assert!(dir.join("p11k-engine-900005.log").exists());
        assert!(live.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
