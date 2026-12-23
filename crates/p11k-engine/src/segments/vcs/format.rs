//! The p10k-compatible default VCS formatter.
//!
//! The worker returns data only. This module turns that data into role-bearing spans and icon
//! names on the main thread, so the renderer can resolve theme icons, custom glyphs and the
//! runtime icon mode without invalidating cached computations. Order, spacing, counts, action
//! suppression and shortening follow p10k's built-in `_p9k_vcs_render`.

use std::borrow::Cow;

use crate::config::raw::IconSpec;
use crate::segments::SegmentSpan;
use p11k_gitstatus::Presence;

use super::{ShortenStrategy, VcsConfig, VcsData};

fn icon(name: &str) -> Option<IconSpec> {
    (!name.is_empty()).then(|| IconSpec::Name(name.to_owned()))
}

fn plain(spans: &mut Vec<SegmentSpan>, text: impl Into<String>, role: &'static str) {
    let text = text.into();
    if !text.is_empty() {
        spans.push(SegmentSpan {
            text,
            role: Some(role),
            icon: None,
        });
    }
}

/// Append `[leading space] icon text` for one component. p10k emits the leading space even
/// when the icon and count are both hidden (for example `staged-icon = ""` with an icon-only
/// cap), so the space is kept for parity; the empty icon/text span itself is dropped by the
/// renderer.
fn component(
    spans: &mut Vec<SegmentSpan>,
    leading_space: bool,
    icon_name: &str,
    text: &str,
    role: &'static str,
) {
    if leading_space {
        spans.push(SegmentSpan {
            text: " ".to_owned(),
            role: Some(role),
            icon: None,
        });
    }
    spans.push(SegmentSpan {
        text: text.to_owned(),
        role: Some(role),
        icon: icon(icon_name),
    });
}

fn shorten_branch<'a>(config: &VcsConfig, branch: &'a str) -> Cow<'a, str> {
    let Some(strategy) = config.shorten_strategy else {
        return Cow::Borrowed(branch);
    };
    let (Some(length), Some(min_length)) = (config.shorten_length, config.shorten_min_length)
    else {
        return Cow::Borrowed(branch);
    };
    let characters = branch.chars().count();
    if characters <= min_length || characters <= length {
        return Cow::Borrowed(branch);
    }
    let first: String = branch.chars().take(length).collect();
    let delimiter = &config.shorten_delimiter;
    match strategy {
        ShortenStrategy::TruncateFromRight => Cow::Owned(format!("{first}{delimiter}")),
        ShortenStrategy::TruncateMiddle => {
            let last: String = branch
                .chars()
                .rev()
                .take(length)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            Cow::Owned(format!("{first}{delimiter}{last}"))
        }
    }
}

/// Directional ahead/behind counts follow p10k's `max-num-*` encoding: `-1` unlimited, `0`
/// hide, `1` icon only, `>1` icon plus the count capped at the maximum.
pub(super) fn directional_count(value: usize, maximum: i64) -> Option<(usize, bool)> {
    if maximum == 0 {
        return None;
    }
    let capped = if maximum > 0 {
        value.min(maximum as usize)
    } else {
        value
    };
    if capped == 0 {
        return None;
    }
    Some((capped, maximum != 1))
}

/// Select the visual segment icon from the remote URL. p10k's built-in table is represented as
/// ordered domain substrings; first match wins, and the unmatched fallback is `git`.
pub(super) fn remote_icon<'a>(config: &'a VcsConfig, remote_url: &str) -> &'a str {
    let url = remote_url.to_lowercase();
    for rule in &config.remote_icons {
        if url.contains(&rule.pattern) {
            return &rule.icon;
        }
    }
    "git"
}

/// Build the default content spans from worker data. The returned spans carry role names and
/// icon names; the renderer resolves glyphs and styles.
pub(super) fn default_spans(config: &VcsConfig, data: &VcsData) -> Vec<SegmentSpan> {
    let mut spans = Vec::new();
    let mut leading = false;

    if config.show_changeset || data.branch.is_empty() {
        let hash = if data.commit.is_empty() {
            "HEAD"
        } else {
            &data.commit_short
        };
        component(&mut spans, false, &config.commit_icon, hash, "COMMIT");
        leading = true;
    }

    if !data.branch.is_empty() {
        let branch = shorten_branch(config, &data.branch);
        component(
            &mut spans,
            leading,
            &config.branch_icon,
            branch.as_ref(),
            "BRANCH",
        );
    }

    if !config.hide_tags && !data.tag.is_empty() {
        component(&mut spans, true, &config.tag_icon, &data.tag, "TAG");
    }

    if !data.action.is_empty() {
        plain(&mut spans, format!(" | {}", data.action), "ACTION");
        return spans;
    }

    if !data.remote_branch.is_empty() && data.remote_branch != data.branch {
        component(
            &mut spans,
            true,
            &config.remote_branch_icon,
            &data.remote_branch,
            "REMOTE_BRANCH",
        );
    }

    let has_staged = data.has_staged == Presence::Present;
    let has_unstaged = data.has_unstaged == Presence::Present;
    let has_untracked = data.has_untracked == Presence::Present;
    if has_staged || has_unstaged || has_untracked {
        if !config.dirty_icon.is_empty() {
            spans.push(SegmentSpan {
                text: String::new(),
                role: Some("DIRTY"),
                icon: icon(&config.dirty_icon),
            });
        }
        if has_staged {
            let count = if config.max_num_staged != 1 {
                data.staged.to_string()
            } else {
                String::new()
            };
            component(&mut spans, true, &config.staged_icon, &count, "STAGED");
        }
        if has_unstaged {
            let count = if config.max_num_unstaged != 1 {
                data.unstaged.to_string()
            } else {
                String::new()
            };
            component(&mut spans, true, &config.unstaged_icon, &count, "UNSTAGED");
        }
        if has_untracked {
            let count = if config.max_num_untracked != 1 {
                data.untracked.to_string()
            } else {
                String::new()
            };
            component(
                &mut spans,
                true,
                &config.untracked_icon,
                &count,
                "UNTRACKED",
            );
        }
    }

    if let Some((count, show_count)) = directional_count(data.behind, config.max_num_behind) {
        let text = if show_count {
            count.to_string()
        } else {
            String::new()
        };
        component(&mut spans, true, &config.behind_icon, &text, "INCOMING");
    }
    if let Some((count, show_count)) = directional_count(data.ahead, config.max_num_ahead) {
        let text = if show_count {
            count.to_string()
        } else {
            String::new()
        };
        component(&mut spans, true, &config.ahead_icon, &text, "OUTGOING");
    }
    if data.stash > 0 {
        component(
            &mut spans,
            true,
            &config.stash_icon,
            &data.stash.to_string(),
            "STASH",
        );
    }

    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(value: serde_json::Value) -> VcsConfig {
        let known: std::collections::BTreeSet<String> = crate::icons::CONFIG_NAMES
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
        let remote = super::super::builtin_vcs_remote_icons();
        let context = crate::segments::BehaviorContext {
            known_icons: &known,
            vcs_remote_icons: &remote,
        };
        let file: super::super::VcsBehaviorFile =
            serde_json::from_value(value).expect("behavior file");
        super::super::VcsConfig::from_file(file, &context).expect("config")
    }

    fn roles(spans: &[SegmentSpan]) -> Vec<&'static str> {
        spans.iter().filter_map(|span| span.role).collect()
    }

    fn text(spans: &[SegmentSpan]) -> String {
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    fn icons(spans: &[SegmentSpan]) -> Vec<Option<&str>> {
        spans
            .iter()
            .map(|span| match &span.icon {
                Some(IconSpec::Name(name)) => Some(name.as_str()),
                _ => None,
            })
            .collect()
    }

    fn dirty_data() -> VcsData {
        VcsData {
            branch: "main".to_owned(),
            commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
            commit_short: "01234567".to_owned(),
            has_staged: Presence::Present,
            staged: 2,
            has_unstaged: Presence::Present,
            unstaged: 1,
            has_untracked: Presence::Present,
            untracked: 3,
            ..VcsData::default()
        }
    }

    #[test]
    fn clean_branch_uses_branch_role_and_icon() {
        let data = VcsData {
            branch: "main".to_owned(),
            ..VcsData::default()
        };
        let spans = default_spans(&config(serde_json::json!({})), &data);
        assert_eq!(text(&spans), "main");
        assert_eq!(roles(&spans), vec!["BRANCH"]);
        assert_eq!(icons(&spans), vec![Some("git-branch")]);
    }

    #[test]
    fn commit_hash_is_shown_for_detached_and_show_changeset() {
        let data = VcsData {
            commit: "0123456789abcdef".to_owned(),
            commit_short: "01234567".to_owned(),
            ..VcsData::default()
        };
        let spans = default_spans(&config(serde_json::json!({})), &data);
        assert_eq!(text(&spans), "01234567");
        assert_eq!(roles(&spans), vec!["COMMIT"]);

        let unborn = VcsData::default();
        let spans = default_spans(&config(serde_json::json!({})), &unborn);
        assert_eq!(text(&spans), "HEAD");
        assert_eq!(roles(&spans), vec!["COMMIT"]);

        let with_branch = VcsData {
            has_staged: Presence::Absent,
            has_unstaged: Presence::Absent,
            has_untracked: Presence::Absent,
            ..dirty_data()
        };
        let spans = default_spans(
            &config(
                serde_json::json!({ "show-changeset": true, "max-num-staged": 1, "max-num-unstaged": 1, "max-num-untracked": 1 }),
            ),
            &with_branch,
        );
        assert_eq!(text(&spans), "01234567 main");
        // The leading space before the branch belongs to the BRANCH role, as in p10k's
        // `_p9k_vcs_render`; icons render after that space span.
        assert_eq!(roles(&spans), vec!["COMMIT", "BRANCH", "BRANCH"]);
        assert_eq!(
            icons(&spans),
            vec![Some("git-commit"), None, Some("git-branch")]
        );
    }

    #[test]
    fn tags_and_remote_branch_follow_p10k_order() {
        let mut data = dirty_data();
        data.has_staged = Presence::Absent;
        data.has_unstaged = Presence::Absent;
        data.has_untracked = Presence::Absent;
        data.tag = "v1.0".to_owned();
        data.remote_branch = "origin/main".to_owned();
        let spans = default_spans(&config(serde_json::json!({})), &data);
        assert_eq!(text(&spans), "main v1.0 origin/main");
        assert_eq!(
            roles(&spans),
            vec!["BRANCH", "TAG", "TAG", "REMOTE_BRANCH", "REMOTE_BRANCH"]
        );
        assert_eq!(
            icons(&spans),
            vec![
                Some("git-branch"),
                None,
                Some("git-tag"),
                None,
                Some("git-remote-branch")
            ]
        );
        let hidden = default_spans(&config(serde_json::json!({ "hide-tags": true })), &data);
        assert_eq!(text(&hidden), "main origin/main");
        let same = {
            let mut data = data.clone();
            data.remote_branch = "main".to_owned();
            default_spans(&config(serde_json::json!({})), &data)
        };
        assert_eq!(text(&same), "main v1.0");
    }

    #[test]
    fn action_suppresses_remote_dirty_ahead_behind_and_stash() {
        let mut data = dirty_data();
        data.action = "merge".to_owned();
        data.ahead = 3;
        data.behind = 2;
        data.stash = 4;
        data.remote_branch = "origin/main".to_owned();
        let spans = default_spans(&config(serde_json::json!({})), &data);
        assert_eq!(text(&spans), "main | merge");
        assert_eq!(roles(&spans), vec!["BRANCH", "ACTION"]);
    }

    #[test]
    fn dirty_counts_respect_caps_and_roles() {
        let data = dirty_data();
        let spans = default_spans(&config(serde_json::json!({})), &data);
        // Default caps are 1: icon only. Each dirty component contributes a leading space span
        // (styled with the component role) followed by its icon span with empty text, matching
        // p10k's `_$0_fmt STAGED " $_p9k__ret"`.
        assert_eq!(text(&spans), "main   ");
        assert_eq!(
            roles(&spans),
            vec![
                "BRANCH",
                "STAGED",
                "STAGED",
                "UNSTAGED",
                "UNSTAGED",
                "UNTRACKED",
                "UNTRACKED"
            ]
        );
        assert_eq!(
            icons(&spans),
            vec![
                Some("git-branch"),
                None,
                Some("git-staged"),
                None,
                Some("git-unstaged"),
                None,
                Some("git-untracked")
            ]
        );
        let unlimited = default_spans(
            &config(serde_json::json!({
                "max-num-staged": -1,
                "max-num-unstaged": -1,
                "max-num-untracked": -1
            })),
            &data,
        );
        assert_eq!(text(&unlimited), "main 2 1 3");
        // Staged/unstaged/untracked caps are applied by the scanner (as in p10k, which passes
        // them to gitstatusd); the formatter only renders the capped data it receives.
        let mut capped_data = data.clone();
        capped_data.untracked = 2;
        let capped = default_spans(
            &config(serde_json::json!({
                "max-num-staged": 2,
                "max-num-unstaged": 2,
                "max-num-untracked": 2
            })),
            &capped_data,
        );
        assert_eq!(text(&capped), "main 2 1 2");
        let hidden_icons = default_spans(
            &config(serde_json::json!({
                "staged-icon": "",
                "unstaged-icon": "",
                "untracked-icon": "",
                "max-num-staged": 1,
                "max-num-unstaged": 1,
                "max-num-untracked": 1
            })),
            &data,
        );
        assert_eq!(
            text(&hidden_icons),
            "main   ",
            "p10k keeps the leading space of each dirty component even when icon and count are hidden"
        );
        let dirty_icon = default_spans(&config(serde_json::json!({ "dirty-icon": "git" })), &data);
        // p10k renders VCS_DIRTY_ICON without a leading space; the first dirty component then
        // supplies its own leading space.
        assert_eq!(dirty_icon[1].role, Some("DIRTY"));
        assert_eq!(icons(&dirty_icon)[1], Some("git"));
    }

    #[test]
    fn ahead_behind_and_stash_caps() {
        let data = VcsData {
            branch: "main".to_owned(),
            ahead: 5,
            behind: 3,
            stash: 2,
            ..VcsData::default()
        };
        let spans = default_spans(&config(serde_json::json!({})), &data);
        assert_eq!(text(&spans), "main 3 5 2");
        assert_eq!(
            roles(&spans),
            vec![
                "BRANCH", "INCOMING", "INCOMING", "OUTGOING", "OUTGOING", "STASH", "STASH"
            ]
        );
        let icon_only = default_spans(
            &config(serde_json::json!({
                "max-num-ahead": 1,
                "max-num-behind": 1
            })),
            &data,
        );
        // Behind and ahead are icon-only; stash still shows its count. The leading spaces of all
        // three components stay in the text stream, so only the icons separate them on screen.
        assert_eq!(text(&icon_only), "main   2");
        assert_eq!(
            roles(&icon_only),
            vec![
                "BRANCH", "INCOMING", "INCOMING", "OUTGOING", "OUTGOING", "STASH", "STASH"
            ]
        );
        let capped = default_spans(
            &config(serde_json::json!({
                "max-num-ahead": 2,
                "max-num-behind": 3
            })),
            &data,
        );
        assert_eq!(text(&capped), "main 3 2 2");
        let hidden = default_spans(
            &config(serde_json::json!({
                "max-num-ahead": 0,
                "max-num-behind": 0,
                "stash-icon": ""
            })),
            &data,
        );
        assert_eq!(text(&hidden), "main 2");
    }

    #[test]
    fn shortening_applies_only_with_strategy_and_both_lengths() {
        let data = VcsData {
            branch: "feature/very-long-branch".to_owned(),
            ..VcsData::default()
        };
        let middle = default_spans(
            &config(serde_json::json!({
                "shorten-strategy": "truncate_middle",
                "shorten-length": 3,
                "shorten-min-length": 5,
                "shorten-delimiter": ".."
            })),
            &data,
        );
        assert_eq!(text(&middle), "fea..nch");
        let right = default_spans(
            &config(serde_json::json!({
                "shorten-strategy": "truncate_from_right",
                "shorten-length": 3,
                "shorten-min-length": 5
            })),
            &data,
        );
        assert_eq!(text(&right), "fea…");
        let no_strategy = default_spans(
            &config(serde_json::json!({
                "shorten-length": 3,
                "shorten-min-length": 5
            })),
            &data,
        );
        assert_eq!(text(&no_strategy), "feature/very-long-branch");
        let short_enough = default_spans(
            &config(serde_json::json!({
                "shorten-strategy": "truncate_from_right",
                "shorten-length": 3,
                "shorten-min-length": 100
            })),
            &data,
        );
        assert_eq!(text(&short_enough), "feature/very-long-branch");
    }

    #[test]
    fn remote_icon_matches_custom_rules_before_builtins() {
        let mut config = config(serde_json::json!({}));
        config.remote_icons = vec![
            super::super::RemoteIconRule {
                pattern: "github.com".to_owned(),
                icon: "git".to_owned(),
            },
            super::super::RemoteIconRule {
                pattern: "gitlab.com".to_owned(),
                icon: String::new(),
            },
        ];
        assert_eq!(remote_icon(&config, "https://github.com/x"), "git");
        assert_eq!(remote_icon(&config, "https://gitlab.com/x"), "");
        assert_eq!(remote_icon(&config, "https://example.com/x"), "git");
    }

    #[test]
    fn unknown_counts_do_not_draw_dirty_components() {
        let mut data = dirty_data();
        data.has_staged = Presence::Absent;
        data.has_unstaged = Presence::Unknown;
        data.has_untracked = Presence::Unknown;
        let spans = default_spans(&config(serde_json::json!({})), &data);
        assert_eq!(text(&spans), "main");
    }
}
