//! The current directory segment.

use anyhow::{Result, bail};
use serde::Deserialize;

use super::{Registration, RenderContext, Segment, SegmentBehavior, SegmentOutput};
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

    fn parse_behavior(
        &self,
        value: Option<&serde_json::Value>,
    ) -> Result<Box<dyn SegmentBehavior>> {
        let behavior = match value {
            Some(value) => serde_json::from_value::<DirBehavior>(value.clone())
                .map_err(|error| anyhow::anyhow!(error.to_string()))?,
            None => DirBehavior::default(),
        };
        behavior.validate()?;
        Ok(Box::new(behavior))
    }
}

#[allow(dead_code)] // Fields land before every dir behavior is rendered.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct DirBehavior {
    shorten_strategy: Option<ShortenStrategy>,
    shorten_dir_length: Option<u8>,
    shorten_delimiter: Option<String>,
    shorten_folder_marker: Option<String>,
    home_abbreviation: Option<String>,
    path_separator_foreground: Option<crate::config::Color>,
    path_absolute: Option<bool>,
    omit_first_character: Option<bool>,
    path_highlight_foreground: Option<crate::config::Color>,
    path_highlight_bold: Option<bool>,
    hyperlink: Option<bool>,
    show_writable: Option<ShowWritable>,
}

impl DirBehavior {
    fn validate(&self) -> Result<()> {
        if let Some(ShowWritable::Version(value)) = &self.show_writable
            && !matches!(value.as_str(), "v2" | "v3")
        {
            bail!("{}", i18n::t("config-dir-show-writable-invalid"));
        }
        if let Some(length) = self.shorten_dir_length
            && !(1..=20).contains(&length)
        {
            bail!("{}", i18n::t("config-dir-shorten-length-invalid"));
        }
        Ok(())
    }
}

impl SegmentBehavior for DirBehavior {
    fn render(&self, context: &RenderContext) -> Option<SegmentOutput> {
        Some(SegmentOutput {
            content: context.cwd.display().to_string(),
        })
    }
}

#[allow(dead_code)]
#[allow(clippy::enum_variant_names)] // The names mirror the documented strategies.
#[derive(Debug, Clone, Copy, Deserialize)]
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
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum ShowWritable {
    Bool(bool),
    Version(String),
}
