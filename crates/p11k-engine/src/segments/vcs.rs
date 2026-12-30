//! The git VCS segment.
//!
//! The worker runs the in-process scanner (`p11k-gitstatus`) and caches its data-only variables.
//! The p10k-compatible default formatting and the p11k state/role selection happen on the main
//! thread in `render`, so theme icons, custom glyphs and the icon mode never enter the async key.
//! A prompt-time environment snapshot supplies `GIT_DIR` and `GIT_WORK_TREE` (the scanner does not
//! read the engine process environment).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow, bail, ensure};
use schemars::{JsonSchema, Schema};
use serde::Deserialize;

use super::{
    AsyncKey, AsyncSegmentBehavior, AsyncState, AsyncView, Behavior, BehaviorContext, InputRow,
    Refresh, Registration, RenderContext, Segment, SegmentOutput, SegmentSpan,
};
use crate::config::pattern;
use crate::config::raw::{IconSpec, VcsRemoteIcon};
use crate::i18n;
use crate::icons;
use p11k_gitstatus::{Presence, Query, QueryOptions, QueryOutcome, VcsCache, VcsStatus};

mod format;

/// States p10k uses plus p11k's action-family extension states. The action states are emitted
/// before the p10k state and have no default styling, so they stay invisible until configured.
const STATES: &[&str] = &[
    "CLEAN",
    "MODIFIED",
    "UNTRACKED",
    "LOADING",
    "CONFLICTED",
    "MERGING",
    "REBASING",
    "REVERTING",
    "CHERRY_PICKING",
    "BISECTING",
    "APPLYING",
];

/// Component roles of the default formatter.
const ROLES: &[&str] = &[
    "COMMIT",
    "BRANCH",
    "TAG",
    "ACTION",
    "REMOTE_BRANCH",
    "DIRTY",
    "STAGED",
    "UNSTAGED",
    "UNTRACKED",
    "INCOMING",
    "OUTGOING",
    "STASH",
];

/// Template variables exposed by the segment. Counts are the capped values computed by the
/// scanner (p10k's `VCS_STATUS_NUM_*` semantics); `has_*` is `1`, `0` or `-1` when unknown
/// because the index exceeded `max-index-size-dirty` (the dirty limit affects the unstaged,
/// untracked and conflicted presence flags, not `has_staged`).
const VARIABLES: &[&str] = &[
    "workdir",
    "branch",
    "commit",
    "commit_short",
    "commit_summary",
    "commit_encoding",
    "tag",
    "action",
    "remote",
    "remote_name",
    "remote_branch",
    "remote_url",
    "ahead",
    "behind",
    "push_remote_name",
    "push_remote_url",
    "push_ahead",
    "push_behind",
    "stash",
    "index_size",
    "staged",
    "staged_new",
    "staged_deleted",
    "unstaged",
    "unstaged_deleted",
    "untracked",
    "conflicted",
    "skip_worktree",
    "assume_unchanged",
    "has_staged",
    "has_unstaged",
    "has_untracked",
    "has_conflicted",
    "state",
    "loading",
];

pub struct Vcs;

static VCS: Vcs = Vcs;

inventory::submit! {
    Registration { segment: &VCS }
}

impl Segment for Vcs {
    fn name(&self) -> &'static str {
        "vcs"
    }

    fn states(&self) -> &'static [&'static str] {
        STATES
    }

    fn roles(&self) -> &'static [&'static str] {
        ROLES
    }

    fn variables(&self) -> &'static [&'static str] {
        VARIABLES
    }

    fn input_row(&self) -> InputRow {
        InputRow::Snapshot
    }

    fn behavior_schema(&self) -> Schema {
        schemars::schema_for!(VcsBehaviorFile)
    }

    fn parse_behavior(&self, value: Option<&serde_json::Value>) -> Result<Behavior> {
        let known: BTreeSet<String> = icons::CONFIG_NAMES
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
        let remote_icons = builtin_vcs_remote_icons();
        let context = BehaviorContext {
            known_icons: &known,
            vcs_remote_icons: &remote_icons,
        };
        self.parse_behavior_with_context(value, &context)
    }

    fn parse_behavior_with_context(
        &self,
        value: Option<&serde_json::Value>,
        context: &BehaviorContext<'_>,
    ) -> Result<Behavior> {
        let file = match value {
            Some(value) => serde_json::from_value::<VcsBehaviorFile>(value.clone())
                .map_err(|error| anyhow!(error.to_string()))?,
            None => VcsBehaviorFile::default(),
        };
        let config = VcsConfig::from_file(file, context)?;
        Ok(Behavior::Async(Arc::new(VcsBehavior {
            config,
            cache: Mutex::new(VcsCache::new()),
        })))
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct VcsBehaviorFile {
    branch_icon: Option<String>,
    commit_icon: Option<String>,
    untracked_icon: Option<String>,
    staged_icon: Option<String>,
    unstaged_icon: Option<String>,
    dirty_icon: Option<String>,
    tag_icon: Option<String>,
    stash_icon: Option<String>,
    remote_branch_icon: Option<String>,
    ahead_icon: Option<String>,
    behind_icon: Option<String>,
    loading_icon: Option<String>,
    #[schemars(range(min = -1))]
    max_num_staged: Option<i64>,
    #[schemars(range(min = -1))]
    max_num_unstaged: Option<i64>,
    #[schemars(range(min = -1))]
    max_num_untracked: Option<i64>,
    #[schemars(range(min = -1))]
    max_num_conflicted: Option<i64>,
    #[schemars(range(min = -1))]
    max_num_ahead: Option<i64>,
    #[schemars(range(min = -1))]
    max_num_behind: Option<i64>,
    #[schemars(range(min = -1))]
    max_index_size_dirty: Option<i64>,
    #[schemars(range(min = 0))]
    max_commit_summary_length: Option<u32>,
    conflicted_state: Option<bool>,
    hide_tags: Option<bool>,
    show_changeset: Option<bool>,
    #[schemars(range(min = 1, max = 64))]
    changeset_hash_length: Option<u8>,
    loading_text: Option<String>,
    recurse_untracked_dirs: Option<bool>,
    shorten_strategy: Option<ShortenStrategy>,
    #[schemars(range(min = 1))]
    shorten_length: Option<u32>,
    #[schemars(range(min = 1))]
    shorten_min_length: Option<u32>,
    shorten_delimiter: Option<String>,
    disabled_workdir_pattern: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum ShortenStrategy {
    TruncateMiddle,
    TruncateFromRight,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RemoteIconRule {
    pub(super) pattern: String,
    pub(super) icon: String,
}

/// The default remote-icon table, matching p10k's built-in domain map. A present
/// `vcs-remote-icons` array replaces this table, including an empty array.
pub(crate) fn builtin_vcs_remote_icons() -> Vec<VcsRemoteIcon> {
    let entries = [
        ("archlinux.org", "git-archlinux"),
        ("dev.azure.com", "git-azure"),
        ("visualstudio.com", "git-azure"),
        ("bitbucket.org", "git-bitbucket"),
        ("codeberg.org", "git-codeberg"),
        ("debian.org", "git-debian"),
        ("freebsd.org", "git-freebsd"),
        ("freedesktop.org", "git-freedesktop"),
        ("gitea.com", "git-gitea"),
        ("gitea.io", "git-gitea"),
        ("github.com", "git-github"),
        ("gitlab.com", "git-gitlab"),
        ("gnome.org", "git-gnome"),
        ("gnu.org", "git-gnu"),
        ("kde.org", "git-kde"),
        ("kernel.org", "git-linux"),
        ("sr.ht", "git-sourcehut"),
    ];
    entries
        .into_iter()
        .map(|(pattern, icon)| VcsRemoteIcon {
            pattern: pattern.to_owned(),
            icon: Some(icon.to_owned()),
        })
        .collect()
}

fn remote_icon_rules(entries: &[VcsRemoteIcon]) -> Vec<RemoteIconRule> {
    entries
        .iter()
        .map(|entry| RemoteIconRule {
            pattern: entry.pattern.to_lowercase(),
            icon: entry.icon.clone().unwrap_or_else(|| "git".to_owned()),
        })
        .collect()
}

#[derive(Debug)]
pub(super) struct VcsConfig {
    pub(super) branch_icon: String,
    pub(super) commit_icon: String,
    pub(super) untracked_icon: String,
    pub(super) staged_icon: String,
    pub(super) unstaged_icon: String,
    pub(super) dirty_icon: String,
    pub(super) tag_icon: String,
    pub(super) stash_icon: String,
    pub(super) remote_branch_icon: String,
    pub(super) ahead_icon: String,
    pub(super) behind_icon: String,
    pub(super) loading_icon: String,
    pub(super) max_num_staged: i64,
    pub(super) max_num_unstaged: i64,
    pub(super) max_num_untracked: i64,
    pub(super) max_num_conflicted: i64,
    pub(super) max_num_ahead: i64,
    pub(super) max_num_behind: i64,
    pub(super) max_index_size_dirty: i64,
    pub(super) max_commit_summary_length: usize,
    pub(super) conflicted_state: bool,
    pub(super) hide_tags: bool,
    pub(super) show_changeset: bool,
    pub(super) changeset_hash_length: usize,
    /// `None` uses the localised `vcs-loading` message; `Some("")` hides the text.
    pub(super) loading_text: Option<String>,
    pub(super) recurse_untracked_dirs: bool,
    pub(super) shorten_strategy: Option<ShortenStrategy>,
    pub(super) shorten_length: Option<usize>,
    pub(super) shorten_min_length: Option<usize>,
    pub(super) shorten_delimiter: String,
    pub(super) disabled_workdir_pattern: Option<String>,
    pub(super) remote_icons: Vec<RemoteIconRule>,
}

impl Default for VcsConfig {
    fn default() -> Self {
        Self {
            branch_icon: "git-branch".to_owned(),
            commit_icon: "git-commit".to_owned(),
            untracked_icon: "git-untracked".to_owned(),
            staged_icon: "git-staged".to_owned(),
            unstaged_icon: "git-unstaged".to_owned(),
            dirty_icon: String::new(),
            tag_icon: "git-tag".to_owned(),
            stash_icon: "git-stash".to_owned(),
            remote_branch_icon: "git-remote-branch".to_owned(),
            ahead_icon: "git-outgoing".to_owned(),
            behind_icon: "git-incoming".to_owned(),
            loading_icon: "git-loading".to_owned(),
            max_num_staged: 1,
            max_num_unstaged: 1,
            max_num_untracked: 1,
            max_num_conflicted: 1,
            max_num_ahead: -1,
            max_num_behind: -1,
            max_index_size_dirty: -1,
            max_commit_summary_length: 256,
            conflicted_state: true,
            hide_tags: false,
            show_changeset: false,
            changeset_hash_length: 8,
            loading_text: None,
            recurse_untracked_dirs: false,
            shorten_strategy: None,
            shorten_length: None,
            shorten_min_length: None,
            shorten_delimiter: "…".to_owned(),
            disabled_workdir_pattern: None,
            remote_icons: remote_icon_rules(&builtin_vcs_remote_icons()),
        }
    }
}

fn validate_icon(name: &str, context: &BehaviorContext<'_>) -> Result<()> {
    if name.is_empty() {
        return Ok(());
    }
    ensure!(
        icons::valid_name(name),
        "{}",
        i18n::t_args("config-icon-name-invalid", &[("icon", name)])
    );
    ensure!(
        context.known_icons.contains(name),
        "{}",
        i18n::t_args("config-icon-unknown", &[("icon", name)])
    );
    Ok(())
}

fn check_cap(field: &str, value: Option<i64>) -> Result<Option<i64>> {
    if let Some(value) = value {
        ensure!(
            value >= -1,
            "{}",
            i18n::t_args("config-vcs-max-num-invalid", &[("field", field)])
        );
    }
    Ok(value)
}

impl VcsConfig {
    fn from_file(file: VcsBehaviorFile, context: &BehaviorContext<'_>) -> Result<Self> {
        let defaults = Self::default();
        let icons = [
            ("branch-icon", &file.branch_icon, &defaults.branch_icon),
            ("commit-icon", &file.commit_icon, &defaults.commit_icon),
            (
                "untracked-icon",
                &file.untracked_icon,
                &defaults.untracked_icon,
            ),
            ("staged-icon", &file.staged_icon, &defaults.staged_icon),
            (
                "unstaged-icon",
                &file.unstaged_icon,
                &defaults.unstaged_icon,
            ),
            ("dirty-icon", &file.dirty_icon, &defaults.dirty_icon),
            ("tag-icon", &file.tag_icon, &defaults.tag_icon),
            ("stash-icon", &file.stash_icon, &defaults.stash_icon),
            (
                "remote-branch-icon",
                &file.remote_branch_icon,
                &defaults.remote_branch_icon,
            ),
            ("ahead-icon", &file.ahead_icon, &defaults.ahead_icon),
            ("behind-icon", &file.behind_icon, &defaults.behind_icon),
            ("loading-icon", &file.loading_icon, &defaults.loading_icon),
        ];
        for (_, value, _) in &icons {
            if let Some(value) = value {
                validate_icon(value, context)?;
            }
        }
        let icon_value = |value: &Option<String>, default: &str| {
            value.clone().unwrap_or_else(|| default.to_owned())
        };
        let max_num_staged = check_cap("max-num-staged", file.max_num_staged)?;
        let max_num_unstaged = check_cap("max-num-unstaged", file.max_num_unstaged)?;
        let max_num_untracked = check_cap("max-num-untracked", file.max_num_untracked)?;
        let max_num_conflicted = check_cap("max-num-conflicted", file.max_num_conflicted)?;
        let max_num_ahead = check_cap("max-num-ahead", file.max_num_ahead)?;
        let max_num_behind = check_cap("max-num-behind", file.max_num_behind)?;
        let max_index_size_dirty = check_cap("max-index-size-dirty", file.max_index_size_dirty)?;
        if let Some(length) = file.changeset_hash_length
            && !(1..=64).contains(&length)
        {
            bail!("{}", i18n::t("config-vcs-changeset-hash-length-invalid"));
        }
        for (field, value) in [
            ("shorten-length", file.shorten_length),
            ("shorten-min-length", file.shorten_min_length),
        ] {
            if let Some(value) = value
                && value < 1
            {
                bail!(
                    "{}",
                    i18n::t_args("config-vcs-shorten-length-invalid", &[("field", field)])
                );
            }
        }
        if let Some(pattern) = &file.disabled_workdir_pattern {
            pattern::validate(pattern)?;
        }
        Ok(Self {
            branch_icon: icon_value(&file.branch_icon, &defaults.branch_icon),
            commit_icon: icon_value(&file.commit_icon, &defaults.commit_icon),
            untracked_icon: icon_value(&file.untracked_icon, &defaults.untracked_icon),
            staged_icon: icon_value(&file.staged_icon, &defaults.staged_icon),
            unstaged_icon: icon_value(&file.unstaged_icon, &defaults.unstaged_icon),
            dirty_icon: icon_value(&file.dirty_icon, &defaults.dirty_icon),
            tag_icon: icon_value(&file.tag_icon, &defaults.tag_icon),
            stash_icon: icon_value(&file.stash_icon, &defaults.stash_icon),
            remote_branch_icon: icon_value(&file.remote_branch_icon, &defaults.remote_branch_icon),
            ahead_icon: icon_value(&file.ahead_icon, &defaults.ahead_icon),
            behind_icon: icon_value(&file.behind_icon, &defaults.behind_icon),
            loading_icon: icon_value(&file.loading_icon, &defaults.loading_icon),
            max_num_staged: max_num_staged.unwrap_or(defaults.max_num_staged),
            max_num_unstaged: max_num_unstaged.unwrap_or(defaults.max_num_unstaged),
            max_num_untracked: max_num_untracked.unwrap_or(defaults.max_num_untracked),
            max_num_conflicted: max_num_conflicted.unwrap_or(defaults.max_num_conflicted),
            max_num_ahead: max_num_ahead.unwrap_or(defaults.max_num_ahead),
            max_num_behind: max_num_behind.unwrap_or(defaults.max_num_behind),
            max_index_size_dirty: max_index_size_dirty.unwrap_or(defaults.max_index_size_dirty),
            max_commit_summary_length: file
                .max_commit_summary_length
                .map(|value| value as usize)
                .unwrap_or(defaults.max_commit_summary_length),
            conflicted_state: file.conflicted_state.unwrap_or(defaults.conflicted_state),
            hide_tags: file.hide_tags.unwrap_or(defaults.hide_tags),
            show_changeset: file.show_changeset.unwrap_or(defaults.show_changeset),
            changeset_hash_length: file
                .changeset_hash_length
                .map(usize::from)
                .unwrap_or(defaults.changeset_hash_length),
            loading_text: file.loading_text,
            recurse_untracked_dirs: file
                .recurse_untracked_dirs
                .unwrap_or(defaults.recurse_untracked_dirs),
            shorten_strategy: file.shorten_strategy,
            shorten_length: file.shorten_length.map(|value| value as usize),
            shorten_min_length: file.shorten_min_length.map(|value| value as usize),
            shorten_delimiter: file.shorten_delimiter.unwrap_or(defaults.shorten_delimiter),
            disabled_workdir_pattern: file.disabled_workdir_pattern,
            remote_icons: remote_icon_rules(context.vcs_remote_icons),
        })
    }
}

fn presence_text(presence: Presence) -> &'static str {
    match presence {
        Presence::Present => "1",
        Presence::Absent => "0",
        Presence::Unknown => "-1",
    }
}

fn parse_presence(value: Option<&String>) -> Presence {
    match value.map(String::as_str) {
        Some("1") => Presence::Present,
        Some("-1") => Presence::Unknown,
        _ => Presence::Absent,
    }
}

fn parse_usize(value: Option<&String>) -> usize {
    value.and_then(|value| value.parse().ok()).unwrap_or(0)
}

/// Data returned by the worker. It is stored in `SegmentOutput.variables`; `render` parses it
/// back for formatting and keeps the variables for custom `content` templates.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct VcsData {
    pub(super) workdir: String,
    pub(super) branch: String,
    pub(super) commit: String,
    pub(super) commit_short: String,
    pub(super) commit_summary: String,
    pub(super) commit_encoding: String,
    pub(super) tag: String,
    pub(super) action: String,
    pub(super) remote: String,
    pub(super) remote_name: String,
    pub(super) remote_branch: String,
    pub(super) remote_url: String,
    pub(super) push_remote_name: String,
    pub(super) push_remote_url: String,
    pub(super) ahead: usize,
    pub(super) behind: usize,
    pub(super) push_ahead: usize,
    pub(super) push_behind: usize,
    pub(super) stash: usize,
    pub(super) index_size: usize,
    pub(super) staged: usize,
    pub(super) staged_new: usize,
    pub(super) staged_deleted: usize,
    pub(super) unstaged: usize,
    pub(super) unstaged_deleted: usize,
    pub(super) untracked: usize,
    pub(super) conflicted: usize,
    pub(super) skip_worktree: usize,
    pub(super) assume_unchanged: usize,
    pub(super) has_staged: Presence,
    pub(super) has_unstaged: Presence,
    pub(super) has_untracked: Presence,
    pub(super) has_conflicted: Presence,
}

impl VcsData {
    fn from_status(status: &VcsStatus, commit_short_length: usize) -> Self {
        let commit = status.commit.clone().unwrap_or_default();
        let commit_short = commit.chars().take(commit_short_length).collect();
        let remote_name = status.remote_name.clone().unwrap_or_default();
        Self {
            workdir: status.workdir.to_string_lossy().into_owned(),
            branch: status.branch.clone().unwrap_or_default(),
            commit,
            commit_short,
            commit_summary: status.commit_summary.clone().unwrap_or_default(),
            commit_encoding: status.commit_encoding.clone().unwrap_or_default(),
            tag: status.tag.clone().unwrap_or_default(),
            action: status.action.clone().unwrap_or_default(),
            remote: remote_name.clone(),
            remote_name,
            remote_branch: status.remote_branch.clone().unwrap_or_default(),
            remote_url: status.remote_url.clone().unwrap_or_default(),
            push_remote_name: status.push_remote_name.clone().unwrap_or_default(),
            push_remote_url: status.push_remote_url.clone().unwrap_or_default(),
            ahead: status.ahead,
            behind: status.behind,
            push_ahead: status.push_ahead,
            push_behind: status.push_behind,
            stash: status.stash,
            index_size: status.index_size,
            staged: status.staged,
            staged_new: status.staged_new,
            staged_deleted: status.staged_deleted,
            unstaged: status.unstaged,
            unstaged_deleted: status.unstaged_deleted,
            untracked: status.untracked,
            conflicted: status.conflicted,
            skip_worktree: status.skip_worktree,
            assume_unchanged: status.assume_unchanged,
            has_staged: status.has_staged,
            has_unstaged: status.has_unstaged,
            has_untracked: status.has_untracked,
            has_conflicted: status.has_conflicted,
        }
    }

    fn to_variables(&self) -> BTreeMap<&'static str, String> {
        let mut variables = BTreeMap::new();
        let mut insert = |name: &'static str, value: String| {
            variables.insert(name, value);
        };
        insert("workdir", self.workdir.clone());
        insert("branch", self.branch.clone());
        insert("commit", self.commit.clone());
        insert("commit_short", self.commit_short.clone());
        insert("commit_summary", self.commit_summary.clone());
        insert("commit_encoding", self.commit_encoding.clone());
        insert("tag", self.tag.clone());
        insert("action", self.action.clone());
        insert("remote", self.remote.clone());
        insert("remote_name", self.remote_name.clone());
        insert("remote_branch", self.remote_branch.clone());
        insert("remote_url", self.remote_url.clone());
        insert("ahead", self.ahead.to_string());
        insert("behind", self.behind.to_string());
        insert("push_remote_name", self.push_remote_name.clone());
        insert("push_remote_url", self.push_remote_url.clone());
        insert("push_ahead", self.push_ahead.to_string());
        insert("push_behind", self.push_behind.to_string());
        insert("stash", self.stash.to_string());
        insert("index_size", self.index_size.to_string());
        insert("staged", self.staged.to_string());
        insert("staged_new", self.staged_new.to_string());
        insert("staged_deleted", self.staged_deleted.to_string());
        insert("unstaged", self.unstaged.to_string());
        insert("unstaged_deleted", self.unstaged_deleted.to_string());
        insert("untracked", self.untracked.to_string());
        insert("conflicted", self.conflicted.to_string());
        insert("skip_worktree", self.skip_worktree.to_string());
        insert("assume_unchanged", self.assume_unchanged.to_string());
        insert("has_staged", presence_text(self.has_staged).to_owned());
        insert("has_unstaged", presence_text(self.has_unstaged).to_owned());
        insert(
            "has_untracked",
            presence_text(self.has_untracked).to_owned(),
        );
        insert(
            "has_conflicted",
            presence_text(self.has_conflicted).to_owned(),
        );
        variables
    }

    fn from_variables(variables: &BTreeMap<&'static str, String>) -> Self {
        let text = |name: &str| variables.get(name).cloned().unwrap_or_default();
        Self {
            workdir: text("workdir"),
            branch: text("branch"),
            commit: text("commit"),
            commit_short: text("commit_short"),
            commit_summary: text("commit_summary"),
            commit_encoding: text("commit_encoding"),
            tag: text("tag"),
            action: text("action"),
            remote: text("remote"),
            remote_name: text("remote_name"),
            remote_branch: text("remote_branch"),
            remote_url: text("remote_url"),
            push_remote_name: text("push_remote_name"),
            push_remote_url: text("push_remote_url"),
            ahead: parse_usize(variables.get("ahead")),
            behind: parse_usize(variables.get("behind")),
            push_ahead: parse_usize(variables.get("push_ahead")),
            push_behind: parse_usize(variables.get("push_behind")),
            stash: parse_usize(variables.get("stash")),
            index_size: parse_usize(variables.get("index_size")),
            staged: parse_usize(variables.get("staged")),
            staged_new: parse_usize(variables.get("staged_new")),
            staged_deleted: parse_usize(variables.get("staged_deleted")),
            unstaged: parse_usize(variables.get("unstaged")),
            unstaged_deleted: parse_usize(variables.get("unstaged_deleted")),
            untracked: parse_usize(variables.get("untracked")),
            conflicted: parse_usize(variables.get("conflicted")),
            skip_worktree: parse_usize(variables.get("skip_worktree")),
            assume_unchanged: parse_usize(variables.get("assume_unchanged")),
            has_staged: parse_presence(variables.get("has_staged")),
            has_unstaged: parse_presence(variables.get("has_unstaged")),
            has_untracked: parse_presence(variables.get("has_untracked")),
            has_conflicted: parse_presence(variables.get("has_conflicted")),
        }
    }
}

fn action_family(action: &str) -> Option<&'static str> {
    let action = action.split_whitespace().next().unwrap_or("");
    match action {
        "merge" => Some("MERGING"),
        "revert" | "revert-seq" => Some("REVERTING"),
        "cherry" | "cherry-seq" => Some("CHERRY_PICKING"),
        "bisect" => Some("BISECTING"),
        "rebase" | "rebase-i" | "rebase-m" => Some("REBASING"),
        "am" | "am/rebase" => Some("APPLYING"),
        _ => None,
    }
}

/// State names for one result, most specific first. A pending refresh emits only `LOADING`,
/// matching p10k: a restored old result is formatted under the loading style and does not fall
/// through to dirty/conflict states. When `conflicted-state` is off, conflicts do not select
/// `MODIFIED`; a conflict-only repository is `CLEAN` like p10k's default, and `-1` unknown
/// counts are treated as dirty like p10k's `HAS_* != 0` checks.
pub(super) fn state_stack(config: &VcsConfig, data: &VcsData, pending: bool) -> Vec<&'static str> {
    if pending {
        return vec!["LOADING"];
    }
    let mut states = Vec::new();
    if let Some(action) = action_family(&data.action) {
        states.push(action);
    }
    if config.conflicted_state && data.has_conflicted == Presence::Present {
        states.push("CONFLICTED");
    }
    let base = if data.has_staged != Presence::Absent || data.has_unstaged != Presence::Absent {
        "MODIFIED"
    } else if data.has_untracked != Presence::Absent {
        "UNTRACKED"
    } else {
        "CLEAN"
    };
    states.push(base);
    states
}

struct VcsBehavior {
    config: VcsConfig,
    cache: Mutex<VcsCache>,
}

fn nonempty_env<'a>(env: &'a crate::env::EnvironmentSnapshot, name: &str) -> Option<&'a OsStr> {
    env.get(name).filter(|value| !value.is_empty())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn key_bytes(value: Option<&OsStr>) -> String {
    match value {
        Some(value) => hex(value.as_bytes()),
        None => "-".to_owned(),
    }
}

fn loading_output(config: &VcsConfig) -> SegmentOutput {
    let text = config
        .loading_text
        .clone()
        .unwrap_or_else(|| i18n::t("vcs-loading"));
    let spans = if text.is_empty() {
        Vec::new()
    } else {
        vec![SegmentSpan {
            text,
            role: None,
            icon: None,
        }]
    };
    let icon =
        (!config.loading_icon.is_empty()).then(|| IconSpec::Name(config.loading_icon.clone()));
    SegmentOutput {
        spans,
        states: vec!["LOADING".into()],
        variables: BTreeMap::from([("state", "LOADING".to_owned()), ("loading", "1".to_owned())]),
        icon,
        placeholder: true,
        override_content: false,
    }
}

fn formatted_output(
    config: &VcsConfig,
    data: &VcsData,
    variables_base: &BTreeMap<&'static str, String>,
    pending: bool,
) -> SegmentOutput {
    let states = state_stack(config, data, pending);
    let mut variables = variables_base.clone();
    variables.insert(
        "state",
        states.first().copied().unwrap_or("CLEAN").to_owned(),
    );
    variables.insert("loading", if pending { "1" } else { "0" }.to_owned());
    let icon = Some(IconSpec::Name(
        format::remote_icon(config, &data.remote_url).to_owned(),
    ));
    SegmentOutput {
        spans: format::default_spans(config, data),
        states: states.into_iter().map(Into::into).collect(),
        variables,
        icon,
        placeholder: false,
        override_content: false,
    }
}

impl AsyncSegmentBehavior for VcsBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        let git_dir = nonempty_env(&context.env, "GIT_DIR");
        let work_tree = nonempty_env(&context.env, "GIT_WORK_TREE");
        AsyncKey::new(format!(
            "cwd={};git_dir={};work_tree={}",
            hex(context.cwd.as_os_str().as_bytes()),
            key_bytes(git_dir),
            key_bytes(work_tree),
        ))
    }

    fn refresh(&self, _context: &RenderContext, _cached: Option<&super::AsyncEntry>) -> Refresh {
        Refresh::Run
    }

    fn compute(
        &self,
        context: &RenderContext,
        cancel: &super::CancelToken,
    ) -> Result<Option<SegmentOutput>> {
        let git_dir = nonempty_env(&context.env, "GIT_DIR").map(std::path::PathBuf::from);
        let work_tree = nonempty_env(&context.env, "GIT_WORK_TREE").map(std::path::PathBuf::from);
        let options = QueryOptions {
            max_num_staged: self.config.max_num_staged,
            max_num_unstaged: self.config.max_num_unstaged,
            max_num_untracked: self.config.max_num_untracked,
            max_num_conflicted: self.config.max_num_conflicted,
            dirty_max_index_size: self.config.max_index_size_dirty,
            recurse_untracked_dirs: self.config.recurse_untracked_dirs,
            max_commit_summary_length: self.config.max_commit_summary_length,
            git_dir,
            work_tree,
            ..QueryOptions::default()
        };
        let outcome = {
            let mut cache = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            cache.query(&Query {
                cwd: &context.cwd,
                options: &options,
                cancel: &|| cancel.is_cancelled(),
            })?
        };
        let status = match outcome {
            QueryOutcome::NotRepository => return Ok(None),
            QueryOutcome::Status(status) => *status,
        };
        let data = VcsData::from_status(&status, self.config.changeset_hash_length);
        if let Some(pattern) = &self.config.disabled_workdir_pattern {
            let home = context.env.get_lossy("HOME");
            if pattern::matches(pattern, &data.workdir, home.as_deref()) {
                return Ok(None);
            }
        }
        Ok(Some(SegmentOutput {
            spans: Vec::new(),
            states: Vec::new(),
            variables: data.to_variables(),
            icon: None,
            placeholder: false,
            override_content: false,
        }))
    }

    fn render(
        &self,
        _context: &RenderContext,
        view: AsyncView<'_>,
    ) -> Result<Option<SegmentOutput>> {
        let pending = view.state == Some(AsyncState::Pending);
        // A completed hidden result (non-repository, disabled workdir, or a missing segment)
        // stays hidden while a refresh is pending; only a key with no result yet shows the
        // loading placeholder.
        if view.completed.is_none() && view.completed_hidden {
            return Ok(None);
        }
        match view.completed {
            Some(completed) => {
                let data = VcsData::from_variables(&completed.variables);
                Ok(Some(formatted_output(
                    &self.config,
                    &data,
                    &completed.variables,
                    pending,
                )))
            }
            None if pending => Ok(Some(loading_output(&self.config))),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(value: serde_json::Value) -> Result<Behavior> {
        Vcs.parse_behavior(Some(&value))
    }

    fn config(value: serde_json::Value) -> VcsConfig {
        let known: BTreeSet<String> = icons::CONFIG_NAMES
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
        let remote = builtin_vcs_remote_icons();
        let context = BehaviorContext {
            known_icons: &known,
            vcs_remote_icons: &remote,
        };
        let file: VcsBehaviorFile = serde_json::from_value(value).expect("behavior file");
        VcsConfig::from_file(file, &context).expect("config")
    }

    #[test]
    fn default_behavior_has_p10k_defaults() {
        let config = config(serde_json::json!({}));
        assert_eq!(config.max_num_staged, 1);
        assert_eq!(config.max_num_ahead, -1);
        assert_eq!(config.max_num_behind, -1);
        assert_eq!(config.max_index_size_dirty, -1);
        assert!(config.conflicted_state, "p11k defaults to CONFLICTED");
        assert_eq!(config.changeset_hash_length, 8);
        assert_eq!(config.loading_text, None);
        assert_eq!(config.shorten_delimiter, "…");
        assert_eq!(config.branch_icon, "git-branch");
    }

    #[test]
    fn rejects_unknown_and_malformed_icons() {
        assert!(parse(serde_json::json!({ "branch-icon": "no-such-icon" })).is_err());
        assert!(parse(serde_json::json!({ "branch-icon": "Bad Icon" })).is_err());
        assert!(parse(serde_json::json!({ "branch-icon": "" })).is_ok());
        assert!(parse(serde_json::json!({ "branch-icon": "git-github" })).is_ok());
    }

    #[test]
    fn validates_caps_lengths_and_patterns() {
        assert!(parse(serde_json::json!({ "max-num-staged": -2 })).is_err());
        assert!(parse(serde_json::json!({ "max-num-staged": -1 })).is_ok());
        assert!(parse(serde_json::json!({ "max-num-untracked": 5 })).is_ok());
        assert!(parse(serde_json::json!({ "changeset-hash-length": 0 })).is_err());
        assert!(parse(serde_json::json!({ "changeset-hash-length": 65 })).is_err());
        assert!(parse(serde_json::json!({ "changeset-hash-length": 64 })).is_ok());
        assert!(parse(serde_json::json!({ "shorten-length": 0 })).is_err());
        assert!(parse(serde_json::json!({ "shorten-min-length": 0 })).is_err());
        assert!(parse(serde_json::json!({ "shorten-strategy": "truncate_middle", "shorten-length": 4, "shorten-min-length": 8 })).is_ok());
        assert!(parse(serde_json::json!({ "disabled-workdir-pattern": "[" })).is_err());
        assert!(parse(serde_json::json!({ "disabled-workdir-pattern": "~/work/**" })).is_ok());
        assert!(parse(serde_json::json!({ "unknown": true })).is_err());
    }

    #[test]
    fn exposes_all_declared_variables_in_data() {
        let data = VcsData::default();
        let keys: BTreeSet<&str> = data.to_variables().keys().copied().collect();
        let declared: BTreeSet<&str> = VARIABLES
            .iter()
            .copied()
            .filter(|name| *name != "state" && *name != "loading")
            .collect();
        assert_eq!(keys, declared);
        let back = VcsData::from_variables(&data.to_variables());
        assert_eq!(back, data);
    }

    #[test]
    fn round_trips_counts_and_presence() {
        let data = VcsData {
            staged: 3,
            unstaged: 2,
            untracked: 7,
            conflicted: 1,
            has_staged: Presence::Present,
            has_unstaged: Presence::Unknown,
            has_untracked: Presence::Absent,
            has_conflicted: Presence::Present,
            ahead: 4,
            behind: 5,
            commit: "0123456789abcdef".to_owned(),
            commit_short: "01234567".to_owned(),
            ..VcsData::default()
        };
        let variables = data.to_variables();
        assert_eq!(variables["has_staged"], "1");
        assert_eq!(variables["has_unstaged"], "-1");
        assert_eq!(variables["has_untracked"], "0");
        assert_eq!(variables["staged"], "3");
        assert_eq!(VcsData::from_variables(&variables), data);
    }

    #[test]
    fn states_follow_p10k_and_action_families() {
        let config = config(serde_json::json!({}));
        let mut data = VcsData::default();
        assert_eq!(state_stack(&config, &data, false), vec!["CLEAN"]);
        data.has_untracked = Presence::Present;
        assert_eq!(state_stack(&config, &data, false), vec!["UNTRACKED"]);
        data.has_staged = Presence::Present;
        assert_eq!(state_stack(&config, &data, false), vec!["MODIFIED"]);
        data.has_conflicted = Presence::Present;
        assert_eq!(
            state_stack(&config, &data, false),
            vec!["CONFLICTED", "MODIFIED"]
        );
        data.action = "rebase-i 1/3".to_owned();
        assert_eq!(
            state_stack(&config, &data, false),
            vec!["REBASING", "CONFLICTED", "MODIFIED"]
        );
        assert_eq!(state_stack(&config, &data, true), vec!["LOADING"]);
    }

    #[test]
    fn conflict_only_defaults_to_conflicted_and_can_match_p10k() {
        let default_config = config(serde_json::json!({}));
        let p10k_config = config(serde_json::json!({ "conflicted-state": false }));
        let data = VcsData {
            has_conflicted: Presence::Present,
            ..VcsData::default()
        };
        assert_eq!(
            state_stack(&default_config, &data, false),
            vec!["CONFLICTED", "CLEAN"]
        );
        assert_eq!(state_stack(&p10k_config, &data, false), vec!["CLEAN"]);
    }

    #[test]
    fn unknown_counts_are_dirty_and_action_states_map() {
        let config = config(serde_json::json!({ "conflicted-state": false }));
        let mut data = VcsData {
            has_unstaged: Presence::Unknown,
            ..VcsData::default()
        };
        assert_eq!(state_stack(&config, &data, false), vec!["MODIFIED"]);
        for (action, expected) in [
            ("merge", "MERGING"),
            ("revert", "REVERTING"),
            ("revert-seq", "REVERTING"),
            ("cherry", "CHERRY_PICKING"),
            ("cherry-seq", "CHERRY_PICKING"),
            ("bisect", "BISECTING"),
            ("rebase", "REBASING"),
            ("rebase-m 2/4", "REBASING"),
            ("am", "APPLYING"),
            ("am/rebase", "APPLYING"),
        ] {
            data = VcsData::default();
            data.action = action.to_owned();
            assert_eq!(state_stack(&config, &data, false)[0], expected, "{action}");
        }
    }

    #[test]
    fn loading_placeholder_uses_the_localized_text_and_configured_overrides() {
        let default_config = config(serde_json::json!({}));
        let output = loading_output(&default_config);
        assert_eq!(output.states, vec!["LOADING"]);
        assert!(output.placeholder);
        assert_eq!(output.variables["state"], "LOADING");
        assert_eq!(output.variables["loading"], "1");
        assert_eq!(output.icon, Some(IconSpec::Name("git-loading".to_owned())));
        assert_eq!(output.spans.len(), 1);
        assert_eq!(output.spans[0].text, i18n::t("vcs-loading"));
        assert_eq!(output.spans[0].role, None);

        let custom = config(serde_json::json!({
            "loading-text": "wait",
            "loading-icon": ""
        }));
        let output = loading_output(&custom);
        assert_eq!(output.spans[0].text, "wait");
        assert_eq!(output.icon, None);

        let hidden = config(serde_json::json!({ "loading-text": "" }));
        let output = loading_output(&hidden);
        assert!(
            output.spans.is_empty(),
            "an empty loading-text hides the text"
        );
        assert!(output.placeholder, "the segment still occupies its slot");
    }

    #[test]
    fn pending_without_a_result_renders_loading_and_pending_with_one_renders_stale_data() {
        use crate::segments::{AsyncState, AsyncView};
        let behavior = VcsBehavior {
            config: config(serde_json::json!({ "max-num-unstaged": 2 })),
            cache: Mutex::new(VcsCache::new()),
        };
        let context = RenderContext::new("/tmp", crate::shell::Shell::Zsh, 80, 24);
        let loading = behavior
            .render(
                &context,
                AsyncView {
                    state: Some(AsyncState::Pending),
                    completed: None,
                    completed_hidden: false,
                },
            )
            .expect("render")
            .expect("a pending segment without a result shows the loading placeholder");
        assert!(loading.placeholder);
        assert_eq!(loading.states, vec!["LOADING"]);
        assert_eq!(loading.spans[0].text, i18n::t("vcs-loading"));

        let data = VcsData {
            branch: "main".to_owned(),
            has_unstaged: Presence::Present,
            unstaged: 1,
            ..VcsData::default()
        };
        let completed = SegmentOutput {
            variables: data.to_variables(),
            ..SegmentOutput::default()
        };
        let stale = behavior
            .render(
                &context,
                AsyncView {
                    state: Some(AsyncState::Pending),
                    completed: Some(&completed),
                    completed_hidden: false,
                },
            )
            .expect("render")
            .expect("stale data is rendered while pending");
        assert!(!stale.placeholder);
        assert_eq!(stale.states, vec!["LOADING"]);
        assert_eq!(stale.variables["loading"], "1");
        assert_eq!(stale.variables["branch"], "main");
        assert!(
            stale.spans.iter().any(|span| span.text == "main"),
            "the restored result keeps its content"
        );
        let ready = behavior
            .render(
                &context,
                AsyncView {
                    state: Some(AsyncState::Ready),
                    completed: Some(&completed),
                    completed_hidden: false,
                },
            )
            .expect("render")
            .expect("ready result");
        assert!(!ready.placeholder);
        assert_eq!(ready.states, vec!["MODIFIED"]);
        assert_eq!(ready.variables["loading"], "0");
    }

    #[test]
    fn unknown_conflicts_are_not_selected_as_conflicted() {
        let cfg = config(serde_json::json!({}));
        let data = VcsData {
            has_conflicted: Presence::Unknown,
            ..VcsData::default()
        };
        assert_eq!(state_stack(&cfg, &data, false), vec!["CLEAN"]);
        let data = VcsData {
            has_conflicted: Presence::Unknown,
            has_unstaged: Presence::Unknown,
            ..VcsData::default()
        };
        assert_eq!(state_stack(&cfg, &data, false), vec!["MODIFIED"]);
    }

    #[test]
    fn a_known_hidden_result_keeps_pending_refreshes_hidden() {
        use crate::segments::AsyncView;
        let behavior = VcsBehavior {
            config: config(serde_json::json!({})),
            cache: Mutex::new(VcsCache::new()),
        };
        let context = RenderContext::new("/tmp", crate::shell::Shell::Zsh, 80, 24);
        let hidden = behavior
            .render(
                &context,
                AsyncView {
                    state: Some(crate::segments::AsyncState::Pending),
                    completed: None,
                    completed_hidden: true,
                },
            )
            .expect("render");
        assert!(
            hidden.is_none(),
            "a remembered hidden result must not flash loading"
        );
        let fresh = behavior
            .render(
                &context,
                AsyncView {
                    state: Some(crate::segments::AsyncState::Pending),
                    completed: None,
                    completed_hidden: false,
                },
            )
            .expect("render")
            .expect("a new key still shows loading");
        assert!(fresh.placeholder);
    }

    #[test]
    fn remote_icon_rules_use_builtins_and_fallback() {
        let cfg = config(serde_json::json!({}));
        assert_eq!(
            format::remote_icon(&cfg, "git@github.com:me/x.git"),
            "git-github"
        );
        assert_eq!(
            format::remote_icon(&cfg, "https://gitlab.com/me/x"),
            "git-gitlab"
        );
        assert_eq!(format::remote_icon(&cfg, "https://example.com/x"), "git");
        let uppercase = config(serde_json::json!({}));
        assert_eq!(
            format::remote_icon(&uppercase, "HTTPS://GITHUB.COM/x"),
            "git-github"
        );
    }
}
