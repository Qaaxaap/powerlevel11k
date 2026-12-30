//! The current directory segment.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use schemars::{JsonSchema, Schema};
use serde::Deserialize;

use super::{
    Behavior, InputRow, Registration, RenderContext, Segment, SegmentBehavior, SegmentOutput,
    SegmentSpan,
};
use crate::i18n;

pub struct Dir;

static DIR: Dir = Dir;

inventory::submit! {
    Registration { segment: &DIR }
}

impl Segment for Dir {
    fn name(&self) -> &'static str {
        "dir"
    }

    fn states(&self) -> &'static [&'static str] {
        &["NOT_WRITABLE", "NON_EXISTENT"]
    }

    fn roles(&self) -> &'static [&'static str] {
        &["ANCHOR", "SHORTENED"]
    }

    fn variables(&self) -> &'static [&'static str] {
        &["cwd"]
    }

    fn input_row(&self) -> InputRow {
        InputRow::Yes
    }

    fn behavior_schema(&self) -> Schema {
        schemars::schema_for!(DirBehavior)
    }

    fn parse_behavior(&self, value: Option<&serde_json::Value>) -> Result<Behavior> {
        let behavior = match value {
            Some(value) => serde_json::from_value::<DirBehavior>(value.clone())
                .map_err(|error| anyhow::anyhow!(error.to_string()))?,
            None => DirBehavior::default(),
        };
        behavior.validate()?;
        Ok(Behavior::Sync(std::sync::Arc::new(behavior)))
    }
}

#[expect(
    dead_code,
    reason = "schema-only until the dir renderer implements shortening and writable states; see docs/design/config.md"
)]
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct DirBehavior {
    shorten_strategy: Option<ShortenStrategy>,
    #[schemars(range(min = 1, max = 20))]
    shorten_dir_length: Option<u8>,
    shorten_delimiter: Option<String>,
    shorten_folder_marker: Option<String>,
    home_abbreviation: Option<String>,
    path_separator_foreground: Option<crate::config::Color>,
    path_absolute: Option<bool>,
    omit_first_character: Option<bool>,
    path_highlight_foreground: Option<crate::config::Color>,
    path_highlight_bold: Option<bool>,
    show_writable: Option<ShowWritable>,
}

impl DirBehavior {
    fn validate(&self) -> Result<()> {
        if let Some(length) = self.shorten_dir_length
            && !(1..=20).contains(&length)
        {
            bail!("{}", i18n::t("config-dir-shorten-length-invalid"));
        }
        if let Some(marker) = &self.shorten_folder_marker {
            crate::config::pattern::validate(marker)?;
        }
        Ok(())
    }
}

impl SegmentBehavior for DirBehavior {
    fn render(&self, context: &RenderContext) -> Result<Option<SegmentOutput>> {
        Ok(Some(SegmentOutput {
            spans: vec![SegmentSpan {
                text: context.cwd.display().to_string(),
                role: None,
                icon: None,
            }],
            // The full dir renderer will report writable, class and shortening states.
            states: Vec::new(),
            variables: BTreeMap::from([("cwd", context.cwd.display().to_string())]),
            icon: Some(crate::config::raw::IconSpec::Name("folder".to_owned())),
            placeholder: false,
            override_content: false,
        }))
    }
}

#[expect(
    clippy::enum_variant_names,
    reason = "the names mirror the documented shortening strategies"
)]
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ShortenStrategy {
    TruncateToUnique,
    TruncateMiddle,
    TruncateFromRight,
    TruncateToLast,
    TruncateToFirstAndLast,
    TruncateAbsolute,
    TruncateAbsoluteChars,
    TruncateWithFolderMarker,
    TruncateWithPackageName,
}

#[expect(
    dead_code,
    reason = "schema-only until the dir renderer implements writable states; see docs/design/config.md"
)]
#[derive(Debug, Clone, JsonSchema)]
#[serde(untagged)]
enum ShowWritable {
    Bool(bool),
    Version(ShowWritableVersion),
}

impl<'de> Deserialize<'de> for ShowWritable {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::Bool(value) => Ok(Self::Bool(value)),
            serde_json::Value::String(value) if value == "v2" => {
                Ok(Self::Version(ShowWritableVersion::V2))
            }
            serde_json::Value::String(value) if value == "v3" => {
                Ok(Self::Version(ShowWritableVersion::V3))
            }
            _ => Err(serde::de::Error::custom(i18n::t(
                "config-dir-show-writable-invalid",
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum ShowWritableVersion {
    V2,
    V3,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_every_documented_shorten_strategy() {
        for strategy in [
            "truncate_to_unique",
            "truncate_middle",
            "truncate_from_right",
            "truncate_to_last",
            "truncate_to_first_and_last",
            "truncate_absolute",
            "truncate_absolute_chars",
            "truncate_with_folder_marker",
            "truncate_with_package_name",
        ] {
            Dir.parse_behavior(Some(&serde_json::json!({ "shorten-strategy": strategy })))
                .unwrap_or_else(|error| panic!("{strategy}: {error}"));
        }
    }

    #[test]
    fn rejects_invalid_show_writable() {
        assert!(
            Dir.parse_behavior(Some(&serde_json::json!({ "show-writable": "foo" })))
                .is_err()
        );
    }

    #[test]
    fn accepts_every_documented_show_writable() {
        for value in [
            serde_json::json!(false),
            serde_json::json!(true),
            serde_json::json!("v2"),
            serde_json::json!("v3"),
        ] {
            Dir.parse_behavior(Some(&serde_json::json!({ "show-writable": value })))
                .expect("documented show-writable value");
        }
    }

    #[test]
    fn rejects_shorten_length_outside_the_documented_range() {
        for length in [0, 21] {
            assert!(
                Dir.parse_behavior(Some(&serde_json::json!({
                    "shorten-dir-length": length
                })))
                .is_err()
            );
        }
    }

    #[test]
    fn rejects_an_invalid_folder_marker_pattern() {
        assert!(
            Dir.parse_behavior(Some(&serde_json::json!({
                "shorten-folder-marker": "["
            })))
            .is_err()
        );
    }

    #[test]
    fn renders_the_cwd_as_one_plain_span() {
        let behavior = Dir.parse_behavior(None).expect("default behavior");
        let output = behavior
            .as_sync()
            .expect("dir is synchronous")
            .render(&RenderContext::new(
                "/tmp/project",
                crate::shell::Shell::Zsh,
                100,
                24,
            ))
            .expect("dir renders")
            .expect("dir output");
        assert_eq!(output.spans.len(), 1);
        assert_eq!(output.spans[0].text, "/tmp/project");
        assert_eq!(output.spans[0].role, None);
        // State detection belongs to the full dir renderer.
        assert!(output.states.is_empty());
        assert_eq!(output.variables["cwd"], "/tmp/project");
        assert_eq!(
            output.icon,
            Some(crate::config::raw::IconSpec::Name("folder".to_owned()))
        );
    }
}
