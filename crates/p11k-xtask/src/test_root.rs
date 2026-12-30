//! Run the ignored root-required tests with temporary privilege elevation.

use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use rustix::process::{Pid, Signal, kill_process};

use crate::{i18n, workspace};

const ELEVATION_TIMEOUT: Duration = Duration::from_secs(60);
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Only these variables are passed to the root test process when elevation has to reset the
/// environment. Everything else (tokens, sockets, preload settings) stays with the caller.
const FORWARDED_ENVIRONMENT: &[&str] = &[
    "PATH",
    "TERMINFO",
    "TERMINFO_DIRS",
    "LOCALE_ARCHIVE",
    "LANG",
    "LC_ALL",
    "LC_TIME",
    "TZ",
    "RUST_BACKTRACE",
    "P11K_TEST_ZSH_AUTOCOMPLETE",
    "P11K_TEST_ZSH_SYNTAX_HIGHLIGHTING",
    "P11K_TEST_BLESH",
    "P11K_TEST_BASH_PREEXEC",
];

#[derive(Clone, Debug, Eq, PartialEq)]
enum Elevation {
    Unshare(PathBuf),
    Sudo(PathBuf),
}

pub fn run() -> Result<()> {
    let root = workspace::root();
    if let Some(unshare) = find_executable("unshare")
        && probe_unshare(&unshare)
    {
        let test_exe = build_test(&root)?;
        return run_root_tests(&test_exe, &Elevation::Unshare(unshare));
    }

    let sudo = find_executable("sudo");
    let interactive = io::stdin().is_terminal() && io::stderr().is_terminal();
    let sudo_ready = sudo.as_deref().is_some_and(probe_sudo);
    if sudo.is_none() && !sudo_ready {
        if interactive {
            eprintln!(
                "{}",
                i18n::t_args(
                    "xtask-test-root-skip-failed",
                    &[("error", "sudo not found")]
                )
            );
        } else {
            eprintln!("{}", i18n::t("xtask-test-root-skip-noninteractive"));
        }
        return Ok(());
    }
    if !sudo_ready && !interactive {
        eprintln!("{}", i18n::t("xtask-test-root-skip-noninteractive"));
        return Ok(());
    }

    // Build as the invoking user. A passwordless sudo timestamp may expire while this runs, so
    // probe sudo again before running the tests.
    let test_exe = build_test(&root)?;
    if let Some(sudo) = sudo.as_ref()
        && probe_sudo(sudo)
    {
        return run_root_tests(&test_exe, &Elevation::Sudo(sudo.clone()));
    }
    if !interactive {
        eprintln!("{}", i18n::t("xtask-test-root-skip-noninteractive"));
        return Ok(());
    }
    let Some(sudo) = sudo else {
        return Ok(());
    };
    let Some(elevation) = ask_for_sudo(&sudo) else {
        return Ok(());
    };
    run_root_tests(&test_exe, &elevation)
}

fn probe_unshare(program: &Path) -> bool {
    command_succeeds(
        program,
        &["-Ur", "--", "/bin/sh", "-c", "true"],
        PROBE_TIMEOUT,
    )
}

fn probe_sudo(program: &Path) -> bool {
    command_succeeds(
        program,
        &["-n", "--", "/bin/sh", "-c", "true"],
        PROBE_TIMEOUT,
    )
}

fn command_succeeds(program: &Path, args: &[&str], timeout: Duration) -> bool {
    let Ok(mut child) = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    matches!(
        wait_with_timeout(&mut child, timeout),
        Ok(Some(status)) if status.success()
    )
}

fn ask_for_sudo(program: &Path) -> Option<Elevation> {
    eprint!("{} ", i18n::t("xtask-test-root-prompt"));
    let _ = io::stderr().flush();
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer).is_err() {
        eprintln!("{}", i18n::t("xtask-test-root-skip-declined"));
        return None;
    }
    let answer = answer.trim();
    if !answer.eq_ignore_ascii_case("y") && !answer.eq_ignore_ascii_case("yes") {
        eprintln!("{}", i18n::t("xtask-test-root-skip-declined"));
        return None;
    }

    let mut child = match Command::new(program)
        .arg("-v")
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            eprintln!(
                "{}",
                i18n::t_args(
                    "xtask-test-root-skip-failed",
                    &[("error", &error.to_string())]
                )
            );
            return None;
        }
    };

    match wait_with_timeout(&mut child, ELEVATION_TIMEOUT) {
        Ok(Some(status)) if status.success() => {}
        Ok(Some(status)) => {
            eprintln!(
                "{}",
                i18n::t_args(
                    "xtask-test-root-skip-failed",
                    &[("error", &format!("sudo -v exited with {status}"))]
                )
            );
            return None;
        }
        Ok(None) => {
            eprintln!(
                "{}",
                i18n::t_args(
                    "xtask-test-root-skip-timeout",
                    &[("seconds", &ELEVATION_TIMEOUT.as_secs().to_string())]
                )
            );
            return None;
        }
        Err(error) => {
            eprintln!(
                "{}",
                i18n::t_args(
                    "xtask-test-root-skip-failed",
                    &[("error", &error.to_string())]
                )
            );
            return None;
        }
    }

    if probe_sudo(program) {
        Some(Elevation::Sudo(program.to_path_buf()))
    } else {
        eprintln!(
            "{}",
            i18n::t_args(
                "xtask-test-root-skip-failed",
                &[("error", "sudo credentials did not become usable")]
            )
        );
        None
    }
}

fn wait_with_timeout(child: &mut Child, timeout: Duration) -> io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            if let Some(pid) = Pid::from_raw(child.id() as i32) {
                let _ = kill_process(pid, Signal::TERM);
            }
            let grace = Instant::now() + Duration::from_secs(1);
            loop {
                if child.try_wait()?.is_some() {
                    return Ok(None);
                }
                if Instant::now() >= grace {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn build_test(root: &Path) -> Result<PathBuf> {
    let output = Command::new("cargo")
        .current_dir(root)
        .args([
            "test",
            "-p",
            "p11k-engine",
            "--test",
            "context_root",
            "--locked",
            "--features",
            "p11k-engine/test-segments",
            "--no-run",
            "--message-format=json",
        ])
        .output()
        .map_err(|error| {
            anyhow!(
                "{}",
                i18n::t_args(
                    "xtask-test-root-compile-failed",
                    &[("error", &error.to_string())]
                )
            )
        })?;
    let _ = io::stderr().write_all(&output.stderr);
    if !output.status.success() {
        bail!(
            "{}",
            i18n::t_args(
                "xtask-test-root-compile-failed",
                &[("error", &format!("cargo exited with {}", output.status))]
            )
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if message["reason"] == "compiler-artifact"
            && message["target"]["name"] == "context_root"
            && message["target"]["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "test"))
            && let Some(executable) = message["executable"].as_str()
        {
            return Ok(PathBuf::from(executable));
        }
    }
    Err(anyhow!("{}", i18n::t("xtask-test-root-no-executable")))
}

fn run_root_tests(test_exe: &Path, elevation: &Elevation) -> Result<()> {
    eprintln!("{}", i18n::t("xtask-test-root-running"));
    let temp = tempfile::Builder::new()
        .prefix("p11k-root-tests-")
        .tempdir()
        .context("cannot create the root test scratch directory")?;

    let status = match elevation {
        Elevation::Unshare(program) => Command::new(program)
            .args(["-Ur", "--"])
            .arg(test_exe)
            .args(["--ignored", "--nocapture"])
            .env("TMPDIR", temp.path())
            .status()
            .map_err(|error| run_failed(&error))?,
        Elevation::Sudo(program) => {
            let env_exe = find_executable("env").ok_or_else(|| {
                anyhow!(
                    "{}",
                    i18n::t_args("xtask-test-root-env-missing", &[("name", "env")])
                )
            })?;
            let mut command = Command::new(program);
            command.args(["-n", "--"]).arg(env_exe);
            for (key, value) in root_environment(|name| std::env::var_os(name), temp.path()) {
                command.arg(environment_entry(&key, &value));
            }
            command
                .arg("/bin/sh")
                .args([
                    "-c",
                    "status=0; trap 'rm -rf \"$TMPDIR\"' EXIT; \"$1\" --ignored --nocapture || status=$?; exit $status",
                    "sh",
                ])
                .arg(test_exe)
                .status()
                .map_err(|error| run_failed(&error))?
        }
    };

    if status.success() {
        eprintln!("{}", i18n::t("xtask-test-root-passed"));
        Ok(())
    } else {
        Err(anyhow!(
            "{}",
            i18n::t_args("xtask-test-root-failed", &[("status", &status.to_string())])
        ))
    }
}

fn run_failed(error: &dyn std::fmt::Display) -> anyhow::Error {
    anyhow!(
        "{}",
        i18n::t_args(
            "xtask-test-root-run-failed",
            &[("error", &error.to_string())]
        )
    )
}

fn root_environment(
    get: impl Fn(&str) -> Option<OsString>,
    tmpdir: &Path,
) -> Vec<(OsString, OsString)> {
    let mut environment: Vec<(OsString, OsString)> = FORWARDED_ENVIRONMENT
        .iter()
        .filter_map(|name| get(name).map(|value| (OsString::from(*name), value)))
        .collect();
    environment.push((OsString::from("TMPDIR"), tmpdir.as_os_str().to_owned()));
    environment
}

fn environment_entry(key: &OsString, value: &OsString) -> OsString {
    let mut entry = key.clone();
    entry.push("=");
    entry.push(value);
    entry
}

fn find_executable(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(name))
        .find(|candidate| {
            candidate.metadata().is_ok_and(|metadata| {
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_with_timeout_kills_a_hung_child() {
        let mut child = Command::new("sleep").arg("5").spawn().expect("spawn sleep");
        let start = Instant::now();
        assert!(
            wait_with_timeout(&mut child, Duration::from_millis(100))
                .expect("wait")
                .is_none()
        );
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn wait_with_timeout_returns_the_exit_status() {
        let mut child = Command::new("sh")
            .args(["-c", "exit 0"])
            .spawn()
            .expect("spawn sh");
        assert!(
            wait_with_timeout(&mut child, Duration::from_secs(5))
                .expect("wait")
                .expect("exited")
                .success()
        );
    }

    #[test]
    fn root_environment_uses_a_whitelist_and_ignores_user_tmpdir() {
        let get = |name: &str| match name {
            "PATH" => Some(OsString::from("/bin")),
            "P11K_TEST_BLESH" => Some(OsString::from("/nix/store/blesh")),
            "TMPDIR" => Some(OsString::from("/user/tmp")),
            "ACTIONS_RUNTIME_TOKEN" => Some(OsString::from("secret")),
            "LD_PRELOAD" => Some(OsString::from("/evil.so")),
            _ => None,
        };
        let environment = root_environment(get, Path::new("/safe/root/tmp"));
        assert!(environment.contains(&(OsString::from("PATH"), OsString::from("/bin"))));
        assert!(environment.contains(&(
            OsString::from("P11K_TEST_BLESH"),
            OsString::from("/nix/store/blesh")
        )));
        assert!(
            environment.contains(&(OsString::from("TMPDIR"), OsString::from("/safe/root/tmp")))
        );
        assert!(
            !environment
                .iter()
                .any(|(key, _)| key == "ACTIONS_RUNTIME_TOKEN")
        );
        assert!(!environment.iter().any(|(key, _)| key == "LD_PRELOAD"));
        assert!(!environment.iter().any(|(_, value)| value == "/user/tmp"));
    }
}
