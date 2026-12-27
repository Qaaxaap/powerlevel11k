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
        if let Some(value) = value {
            serde_json::from_value::<ContextBehaviorConfig>(value.clone())
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        }
        Ok(Behavior::Sync(std::sync::Arc::new(ContextBehavior)))
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ContextBehaviorConfig {}

struct Identity {
    user: String,
    root: bool,
}

fn identity() -> &'static Identity {
    static IDENTITY: OnceLock<Identity> = OnceLock::new();
    IDENTITY.get_or_init(|| {
        let euid = rustix::process::geteuid().as_raw();
        let user = user_name(euid).unwrap_or_else(|| {
            log::warn!("cannot resolve the effective user name; falling back to USER/LOGNAME");
            ["USER", "LOGNAME"]
                .into_iter()
                .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
                .unwrap_or_default()
        });
        Identity {
            user,
            root: euid == 0,
        }
    })
}

fn user_name(euid: u32) -> Option<String> {
    let uid = sysinfo::Uid::try_from(euid as usize).ok()?;
    let users = sysinfo::Users::new_with_refreshed_list().ok()?;
    users
        .get_user_by_id(&uid)
        .map(|user| user.name().to_owned())
        .filter(|name| !name.is_empty())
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

struct ContextBehavior;

impl SegmentBehavior for ContextBehavior {
    fn render(&self, context: &RenderContext) -> Result<Option<SegmentOutput>> {
        let identity = identity();
        let host = host();
        let host_short = short_host(host);
        let remote = env_has_value(context.env.as_ref(), &SSH_VARIABLES);
        let sudo = env_has_value(context.env.as_ref(), &SUDO_VARIABLES);
        let state = select_state(identity.root, remote, sudo);
        let text = format!("{}@{}", identity.user, host_short);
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
    fn keeps_only_the_host_part_before_the_first_dot() {
        assert_eq!(short_host("build.example.test"), "build");
        assert_eq!(short_host("localhost"), "localhost");
        assert_eq!(short_host(""), "");
    }

    #[test]
    fn reads_remote_and_sudo_from_the_prompt_environment() {
        let context = context_with_env(&[
            "SSH_CONNECTION=192.0.2.1 22 192.0.2.2 2222",
            "SUDO_COMMAND=/bin/true",
        ]);
        let output = ContextBehavior
            .render(&context)
            .expect("context renders")
            .expect("context has output");
        assert_eq!(
            output.states[0].as_ref(),
            if identity().root {
                "ROOT"
            } else {
                "REMOTE_SUDO"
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
    fn uses_each_ssh_variable_and_ignores_empty_values() {
        let ssh_client = context_with_env(&["SSH_CLIENT=192.0.2.1 1234 22"]);
        let output = ContextBehavior
            .render(&ssh_client)
            .expect("context renders")
            .expect("context has output");
        if !identity().root {
            assert_eq!(output.states[0].as_ref(), "REMOTE");
        }

        let empty = context_with_env(&["SSH_CONNECTION=", "SUDO_COMMAND="]);
        let output = ContextBehavior
            .render(&empty)
            .expect("context renders")
            .expect("context has output");
        if !identity().root {
            assert_eq!(output.states[0].as_ref(), "DEFAULT");
        }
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
