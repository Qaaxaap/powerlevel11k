//! The user and host context segment.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::OnceLock;

use anyhow::Result;
use schemars::{JsonSchema, Schema};
use serde::Deserialize;

use super::{
    Behavior, InputRow, Registration, RenderContext, Segment, SegmentBehavior, SegmentOutput,
    SegmentSpan,
};
use crate::env::EnvironmentSnapshot;

const SSH_VARIABLES: [&str; 3] = ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"];
const SUDO_VARIABLES: [&str; 1] = ["SUDO_COMMAND"];

pub struct Context;

static CONTEXT: Context = Context;

inventory::submit! {
    Registration { segment: &CONTEXT }
}

impl Segment for Context {
    fn name(&self) -> &'static str {
        "context"
    }

    fn states(&self) -> &'static [&'static str] {
        &["ROOT", "REMOTE_SUDO", "REMOTE", "SUDO", "DEFAULT"]
    }

    fn roles(&self) -> &'static [&'static str] {
        &[]
    }

    fn variables(&self) -> &'static [&'static str] {
        &["user", "host", "host_short"]
    }

    fn input_row(&self) -> InputRow {
        InputRow::Yes
    }

    fn behavior_schema(&self) -> Schema {
        schemars::schema_for!(ContextBehaviorConfig)
    }

    fn parse_behavior(&self, value: Option<&serde_json::Value>) -> Result<Behavior> {
        let config = match value {
            Some(value) => serde_json::from_value::<ContextBehaviorConfig>(value.clone())
                .map_err(|error| anyhow::anyhow!(error.to_string()))?,
            None => ContextBehaviorConfig::default(),
        };
        Ok(Behavior::Sync(std::sync::Arc::new(ContextBehavior {
            default_user: config.default_user,
            always_show_context: config.always_show_context,
        })))
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct ContextBehaviorConfig {
    /// User name shortened locally when the session is not remote. Empty disables it.
    #[serde(default)]
    default_user: String,
    /// Disable the `default-user` shortening (p10k's `ALWAYS_SHOW_CONTEXT`).
    #[serde(default)]
    always_show_context: bool,
}

struct Identity {
    user: String,
    root: bool,
    remote: bool,
}

fn identity() -> &'static Identity {
    static IDENTITY: OnceLock<Identity> = OnceLock::new();
    IDENTITY.get_or_init(|| {
        let euid = rustix::process::geteuid().as_raw();
        identity_with(euid, user_name(euid), session_remote())
    })
}

fn identity_with(euid: u32, user: Option<String>, remote: bool) -> Identity {
    let user = user.unwrap_or_else(|| {
        log::warn!("cannot resolve the effective user name; using the numeric user id");
        euid.to_string()
    });
    Identity {
        user,
        root: euid == 0,
        remote,
    }
}

fn session_remote() -> bool {
    let env = EnvironmentSnapshot::engine_static();
    session_remote_with_who(&env, who_reports_remote)
}

fn session_remote_with_who(env: &EnvironmentSnapshot, who_remote: impl FnOnce() -> bool) -> bool {
    env_has_value(env, &SSH_VARIABLES) || who_remote()
}

fn who_reports_remote() -> bool {
    who_reports_remote_from(run_who, tty_name().as_deref())
}

fn run_who(args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("who")
        .args(args)
        .stdin(std::process::Stdio::inherit())
        .output()
        .map_err(|error| log::debug!("cannot run who for remote-session detection: {error}"))
        .ok()?;
    if !output.status.success() {
        log::debug!("who {args:?} exited with status {}", output.status);
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn who_reports_remote_from(
    mut run: impl FnMut(&[&str]) -> Option<String>,
    tty: Option<&str>,
) -> bool {
    if let Some(output) = run(&["-m"]) {
        return who_host_is_remote(&output);
    }
    let Some(tty) = tty else {
        return false;
    };
    run(&[]).is_some_and(|output| who_remote_for_tty(&output, tty))
}

fn tty_name() -> Option<String> {
    rustix::termios::ttyname(rustix::stdio::stdin(), Vec::new())
        .ok()
        .map(|name| name.to_string_lossy().into_owned())
}

fn who_remote_for_tty(output: &str, tty: &str) -> bool {
    let short = tty.strip_prefix("/dev/").unwrap_or(tty);
    output
        .lines()
        .filter(|line| line.split_whitespace().any(|field| field == short))
        .any(who_host_is_remote)
}

fn who_host_is_remote(output: &str) -> bool {
    output.lines().any(|line| {
        line.split_whitespace()
            .last()
            .is_some_and(is_remote_host_token)
    })
}

fn is_remote_host_token(token: &str) -> bool {
    let host = token.strip_suffix(')').unwrap_or(token);
    let host = host.strip_prefix('(').unwrap_or(host);
    is_ipv4(host) || is_ipv6(host) || is_hostname(host)
}

fn is_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|part| {
            !part.is_empty() && part.len() <= 3 && part.bytes().all(|b| b.is_ascii_digit())
        })
}

fn is_ipv6(host: &str) -> bool {
    host.matches(':').count() >= 2
        && host
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b':' || byte == b'.')
}

fn is_hostname(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() >= 3 && parts.iter().all(|part| !part.is_empty())
}

fn user_name(euid: u32) -> Option<String> {
    use std::ffi::CStr;
    use std::mem::MaybeUninit;

    let mut buffer_size = 1024usize;
    loop {
        let mut buffer = vec![0u8; buffer_size];
        let mut passwd = MaybeUninit::<libc::passwd>::uninit();
        let mut result = std::ptr::null_mut();
        // SAFETY: `passwd`, `buffer`, and `result` are valid writable storage for the call.
        let status = unsafe {
            libc::getpwuid_r(
                euid,
                passwd.as_mut_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut result,
            )
        };
        if status == libc::EINTR {
            continue;
        }
        if status == libc::ERANGE {
            if buffer_size >= 1 << 20 {
                return None;
            }
            buffer_size = buffer_size.saturating_mul(2);
            continue;
        }
        if status != 0 || result.is_null() {
            return None;
        }
        // SAFETY: `result` points into the initialized `passwd`, and `pw_name` is a
        // NUL-terminated string valid while `buffer` is alive.
        let name = unsafe { (*result).pw_name };
        if name.is_null() {
            return None;
        }
        // SAFETY: `name` is a non-null NUL-terminated string owned by the passwd result.
        let name = unsafe { CStr::from_ptr(name) }.to_str().ok()?;
        if name.is_empty() {
            return None;
        }
        return Some(name.to_owned());
    }
}

fn host() -> &'static str {
    static HOST: OnceLock<String> = OnceLock::new();
    HOST.get_or_init(|| match sysinfo::System::host_name() {
        Ok(host) if !host.is_empty() => host,
        _ => {
            log::warn!("cannot read the hostname; falling back to HOSTNAME");
            std::env::var("HOSTNAME").unwrap_or_default()
        }
    })
}

fn short_host(host: &str) -> &str {
    host.split('.').next().unwrap_or(host)
}

fn env_has_value(env: &EnvironmentSnapshot, names: &[&str]) -> bool {
    names
        .iter()
        .any(|name| env.get(name).is_some_and(|value| !value.is_empty()))
}

fn select_state(root: bool, remote: bool, sudo: bool) -> &'static str {
    if root {
        "ROOT"
    } else if remote && sudo {
        "REMOTE_SUDO"
    } else if remote {
        "REMOTE"
    } else if sudo {
        "SUDO"
    } else {
        "DEFAULT"
    }
}

fn context_text(
    identity: &Identity,
    host_short: &str,
    default_user: &str,
    always_show_context: bool,
) -> (String, bool) {
    let shorten = !always_show_context
        && !identity.remote
        && !default_user.is_empty()
        && identity.user == default_user;
    let text = if shorten {
        identity.user.clone()
    } else {
        format!("{}@{}", identity.user, host_short)
    };
    (text, shorten)
}

#[derive(Default)]
struct ContextBehavior {
    default_user: String,
    always_show_context: bool,
}

impl SegmentBehavior for ContextBehavior {
    fn render(&self, context: &RenderContext) -> Result<Option<SegmentOutput>> {
        let identity = identity();
        let host = host();
        let host_short = short_host(host);
        let sudo = env_has_value(context.env.as_ref(), &SUDO_VARIABLES);
        let state = select_state(identity.root, identity.remote, sudo);
        let (text, override_content) = context_text(
            identity,
            host_short,
            &self.default_user,
            self.always_show_context,
        );
        Ok(Some(SegmentOutput {
            spans: vec![SegmentSpan {
                text,
                role: None,
                icon: None,
            }],
            states: vec![Cow::Borrowed(state)],
            variables: BTreeMap::from([
                ("user", identity.user.clone()),
                ("host", host.to_owned()),
                ("host_short", host_short.to_owned()),
            ]),
            icon: None,
            placeholder: false,
            override_content,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::Shell;
    use std::sync::Arc;

    fn context_with_env(entries: &[&str]) -> RenderContext {
        let mut bytes = Vec::new();
        for entry in entries {
            bytes.extend_from_slice(entry.as_bytes());
            bytes.push(0);
        }
        let env = Arc::new(EnvironmentSnapshot::parse(&bytes).expect("environment parses"));
        RenderContext::with_env("/", Shell::Zsh, 80, 24, Arc::clone(&env), env)
    }

    #[test]
    fn selects_one_context_state() {
        assert_eq!(select_state(true, false, false), "ROOT");
        assert_eq!(select_state(true, true, true), "ROOT");
        assert_eq!(select_state(false, true, true), "REMOTE_SUDO");
        assert_eq!(select_state(false, true, false), "REMOTE");
        assert_eq!(select_state(false, false, true), "SUDO");
        assert_eq!(select_state(false, false, false), "DEFAULT");
    }

    #[test]
    fn unresolved_user_falls_back_to_the_numeric_id() {
        let regular = identity_with(1000, None, false);
        assert_eq!(regular.user, "1000");
        assert!(!regular.root);
        assert!(!regular.remote);

        let root = identity_with(0, None, true);
        assert_eq!(root.user, "0");
        assert!(root.root);
        assert!(root.remote);
    }

    #[test]
    fn keeps_only_the_host_part_before_the_first_dot() {
        assert_eq!(short_host("build.example.test"), "build");
        assert_eq!(short_host("localhost"), "localhost");
        assert_eq!(short_host(""), "");
    }

    #[test]
    fn reads_sudo_from_the_prompt_environment() {
        let context = context_with_env(&["SUDO_COMMAND=/bin/true"]);
        let output = ContextBehavior::default()
            .render(&context)
            .expect("context renders")
            .expect("context has output");
        assert_eq!(
            output.states[0].as_ref(),
            if identity().root {
                "ROOT"
            } else if identity().remote {
                "REMOTE_SUDO"
            } else {
                "SUDO"
            }
        );
        assert_eq!(output.variables["user"], identity().user);
        assert_eq!(output.variables["host"], host());
        assert_eq!(output.variables["host_short"], short_host(host()));
        assert_eq!(
            output.spans[0].text,
            format!("{}@{}", identity().user, short_host(host()))
        );
        assert_eq!(output.states.len(), 1);
    }

    #[test]
    fn prompt_ssh_variables_do_not_change_the_session_remote_state() {
        let expected = select_state(identity().root, identity().remote, false);
        for context in [
            context_with_env(&[]),
            context_with_env(&["SSH_CONNECTION=192.0.2.1 22 192.0.2.2 2222"]),
            context_with_env(&["SSH_CLIENT=192.0.2.1 1234 22"]),
            context_with_env(&["SSH_TTY=/dev/pts/9"]),
        ] {
            let output = ContextBehavior::default()
                .render(&context)
                .expect("context renders")
                .expect("context has output");
            assert_eq!(output.states[0].as_ref(), expected);
        }
    }

    #[test]
    fn default_user_shortens_only_a_matching_local_context() {
        let local = Identity {
            user: "alice".to_owned(),
            root: false,
            remote: false,
        };
        let remote = Identity {
            user: "alice".to_owned(),
            root: false,
            remote: true,
        };
        let root = Identity {
            user: "root".to_owned(),
            root: true,
            remote: false,
        };
        assert_eq!(
            context_text(&local, "host", "alice", false),
            ("alice".to_owned(), true)
        );
        assert_eq!(
            context_text(&local, "host", "bob", false),
            ("alice@host".to_owned(), false)
        );
        assert_eq!(
            context_text(&local, "host", "", false),
            ("alice@host".to_owned(), false)
        );
        assert_eq!(
            context_text(&local, "host", "alice", true),
            ("alice@host".to_owned(), false)
        );
        assert_eq!(
            context_text(&remote, "host", "alice", false),
            ("alice@host".to_owned(), false)
        );
        assert_eq!(
            context_text(&root, "host", "root", false),
            ("root".to_owned(), true)
        );
    }

    #[test]
    fn parses_default_user_behavior() {
        Context
            .parse_behavior(Some(&serde_json::json!({
                "default-user": "alice",
                "always-show-context": true
            })))
            .expect("default-user behavior is valid");
        Context
            .parse_behavior(Some(&serde_json::json!({ "default-user": "" })))
            .expect("empty default-user is valid");
        assert!(
            Context
                .parse_behavior(Some(&serde_json::json!({ "other": 1 })))
                .is_err()
        );
    }

    #[test]
    fn detects_remote_hosts_in_who_output() {
        assert!(!who_host_is_remote(""));
        assert!(!who_host_is_remote("p11k tty2 2026-12-30 00:00"));
        assert!(!who_host_is_remote(
            "p11k pts/0 2026-12-30 00:00 (localhost)"
        ));
        assert!(!who_host_is_remote("p11k pts/0 2026-12-30 00:00 (a.b)"));
        assert!(!who_host_is_remote("p11k pts/0 2026-12-30 01:00"));
        assert!(who_host_is_remote(
            "p11k pts/0 2026-12-30 00:00 (192.0.2.1)"
        ));
        assert!(who_host_is_remote("p11k pts/0 2026-12-30 00:00 (a.b.c)"));
        assert!(who_host_is_remote(
            "p11k pts/0 2026-12-30 00:00 (2001:db8::1)"
        ));
        assert!(who_host_is_remote("p11k pts/0 2026-12-30 00:00 192.0.2.1"));
        assert!(who_host_is_remote(
            "p11k pts/0 2026-12-30 00:00 2001:db8::1"
        ));
        assert!(who_host_is_remote("p11k pts/0 2026-12-30 00:00 a.b.c"));
        assert!(!is_ipv4("192.0.2"));
        assert!(!is_ipv4("9999.0.0.1"));
        assert!(!is_ipv6("01:00"));
        assert!(!is_hostname("localhost"));
    }

    #[test]
    fn session_remote_prefers_ssh_and_accepts_who_detection() {
        let local = context_with_env(&[]);
        let ssh = context_with_env(&["SSH_CONNECTION=192.0.2.1 22 192.0.2.2 2222"]);
        assert!(!session_remote_with_who(local.env_static.as_ref(), || {
            false
        }));
        assert!(session_remote_with_who(local.env_static.as_ref(), || true));
        let mut called = false;
        assert!(session_remote_with_who(ssh.env_static.as_ref(), || {
            called = true;
            false
        }));
        assert!(!called, "SSH variables must short-circuit who detection");
    }

    #[test]
    fn who_detection_falls_back_to_the_current_tty_only_after_m_fails() {
        let remote_line = "p11k pts/3 2026-12-30 00:00 (198.51.100.1)";
        let local_line = "p11k pts/3 2026-12-30 00:00";
        assert!(who_reports_remote_from(
            |args| (args == ["-m"]).then(|| remote_line.to_owned()),
            Some("/dev/pts/3")
        ));
        assert!(!who_reports_remote_from(
            |args| (args == ["-m"]).then(|| local_line.to_owned()),
            Some("/dev/pts/3")
        ));
        assert!(who_reports_remote_from(
            |args| (args.is_empty()).then(|| remote_line.to_owned()),
            Some("/dev/pts/3")
        ));
        assert!(!who_reports_remote_from(
            |args| (args.is_empty()).then(|| remote_line.to_owned()),
            Some("/dev/pts/9")
        ));
        assert!(!who_reports_remote_from(|_| None, Some("/dev/pts/3")));
        assert!(!who_reports_remote_from(
            |args| (args.is_empty()).then(|| remote_line.to_owned()),
            None
        ));
    }

    #[test]
    fn accepts_only_an_empty_behavior_table() {
        Context
            .parse_behavior(Some(&serde_json::json!({})))
            .expect("empty behavior table is valid");
        assert!(
            Context
                .parse_behavior(Some(&serde_json::json!({ "content": "x" })))
                .is_err()
        );
    }
}
