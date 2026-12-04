//! TOML theme configuration.

#![allow(dead_code)] // The schema lands before every renderer consumes its fields.
#![allow(clippy::enum_variant_names)] // The names mirror the documented strategies.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::Deserialize;
use serde::de::{self, Visitor};

use crate::i18n;

/// The whole config file.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Config {
    pub version: u32,
    #[serde(default)]
    pub icon_mode: Option<IconMode>,
    #[serde(default)]
    pub defaults: Style,
    pub layout: Layout,
    #[serde(default)]
    pub segments: BTreeMap<String, Segment>,
    #[serde(default)]
    pub separators: Separators,
    #[serde(default)]
    pub frame: Frame,
    #[serde(default)]
    pub icons: BTreeMap<String, Icon>,
    #[serde(default)]
    pub dir_classes: Vec<DirClass>,
    #[serde(default)]
    pub vcs_remote_icons: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum IconMode {
    Nerdfont,
    Compatible,
    Ascii,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Style {
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub bold: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Layout {
    pub left: Vec<Vec<LineItem>>,
    pub right: Vec<Vec<LineItem>>,
    #[serde(default)]
    pub prompt_add_newline: u32,
    #[serde(default)]
    pub transient: Option<Transient>,
    #[serde(default)]
    pub show_ruler: bool,
    #[serde(default = "default_right_indent")]
    pub right_indent: u32,
}

fn default_right_indent() -> u32 {
    1
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Transient {
    Bool(bool),
    SameDir(String),
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum LineItem {
    Text(TextItem),
    Instance(SegmentInstance),
    Segment(String),
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct TextItem {
    pub text: String,
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub bold: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct SegmentInstance {
    pub segment: String,
    #[serde(default)]
    pub joined: bool,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Segment {
    pub icon: Option<String>,
    pub icon_fg: Option<Color>,
    pub icon_before_content: Option<bool>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub style: Style,
    #[serde(default)]
    pub states: BTreeMap<String, State>,
    #[serde(default)]
    pub behavior: Behavior,
    #[serde(default)]
    pub parts: Parts,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct State {
    #[serde(default)]
    pub style: Style,
    pub char: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Parts {
    pub left: Option<String>,
    pub middle: Option<String>,
    pub right: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Behavior {
    pub shorten_strategy: Option<ShortenStrategy>,
    pub shorten_dir_length: Option<u8>,
    pub shorten_delimiter: Option<String>,
    pub shorten_folder_marker: Option<String>,
    pub home_abbreviation: Option<String>,
    pub path_separator_foreground: Option<Color>,
    pub path_absolute: Option<bool>,
    pub omit_first_character: Option<bool>,
    pub path_highlight_foreground: Option<Color>,
    pub path_highlight_bold: Option<bool>,
    pub hyperlink: Option<bool>,
    pub show_writable: Option<ShowWritable>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShortenStrategy {
    TruncateToUnique,
    TruncateMiddle,
    TruncateFromRight,
    TruncateToLast,
    TruncateToFirstAndLast,
    TruncateAbsolute,
    TruncateAbsoluteChars,
    TruncateWithFolderMarker,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ShowWritable {
    Bool(bool),
    Version(String),
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Separators {
    pub segment: Option<String>,
    pub sub: Option<String>,
    pub gap: Option<String>,
    pub sub_fg: Option<Color>,
    pub gap_fg: Option<Color>,
    pub left: Option<SeparatorEnds>,
    pub right: Option<SeparatorEnds>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct SeparatorEnds {
    pub start: Option<String>,
    pub end: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Frame {
    #[serde(default)]
    pub style: Style,
    pub first: Option<FrameRow>,
    pub newline: Option<FrameRow>,
    pub last: Option<FrameRow>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct FrameRow {
    pub prefix: Option<Piece>,
    pub suffix: Option<Piece>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Piece {
    Text(String),
    Styled(StyledText),
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct StyledText {
    pub text: String,
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub bold: Option<bool>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Icon {
    pub nf: Option<String>,
    pub compat: Option<String>,
    pub ascii: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct DirClass {
    pub pattern: String,
    pub state: String,
    pub icon: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Color {
    Ansi(u8),
    Rgb(u8, u8, u8),
    Default,
    Named(NamedColor),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedColor {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
}

impl NamedColor {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "black" => Self::Black,
            "red" => Self::Red,
            "green" => Self::Green,
            "yellow" => Self::Yellow,
            "blue" => Self::Blue,
            "magenta" => Self::Magenta,
            "cyan" => Self::Cyan,
            "white" => Self::White,
            "brightblack" => Self::BrightBlack,
            "brightred" => Self::BrightRed,
            "brightgreen" => Self::BrightGreen,
            "brightyellow" => Self::BrightYellow,
            "brightblue" => Self::BrightBlue,
            "brightmagenta" => Self::BrightMagenta,
            "brightcyan" => Self::BrightCyan,
            "brightwhite" => Self::BrightWhite,
            _ => return None,
        })
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct ColorVisitor;

        impl Visitor<'_> for ColorVisitor {
            type Value = Color;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str(&i18n::t("config-color-expected"))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> std::result::Result<Self::Value, E> {
                u8::try_from(value)
                    .ok()
                    .map(Color::Ansi)
                    .ok_or_else(|| E::invalid_value(de::Unexpected::Signed(value), &self))
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> std::result::Result<Self::Value, E> {
                u8::try_from(value)
                    .ok()
                    .map(Color::Ansi)
                    .ok_or_else(|| E::invalid_value(de::Unexpected::Unsigned(value), &self))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Self::Value, E> {
                if value == "default" {
                    return Ok(Color::Default);
                }
                if let Some(rgb) = parse_hex(value) {
                    return Ok(Color::Rgb(rgb.0, rgb.1, rgb.2));
                }
                NamedColor::from_name(value)
                    .map(Color::Named)
                    .ok_or_else(|| E::invalid_value(de::Unexpected::Str(value), &self))
            }
        }

        deserializer.deserialize_any(ColorVisitor)
    }
}

fn parse_hex(value: &str) -> Option<(u8, u8, u8)> {
    let value = value.strip_prefix('#')?;
    if value.len() != 6 {
        return None;
    }
    Some((
        u8::from_str_radix(&value[0..2], 16).ok()?,
        u8::from_str_radix(&value[2..4], 16).ok()?,
        u8::from_str_radix(&value[4..6], 16).ok()?,
    ))
}

impl JsonSchema for Color {
    fn schema_name() -> Cow<'static, str> {
        "Color".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        schemars::json_schema!({
            "oneOf": [
                { "type": "integer", "minimum": 0, "maximum": 255 },
                { "type": "string" }
            ]
        })
    }
}

impl Config {
    pub fn load(explicit: Option<&Path>) -> Result<Option<Self>> {
        let path = match explicit {
            Some(path) => path.to_path_buf(),
            None => {
                let Some(path) = default_path() else {
                    return Ok(None);
                };
                if !path.exists() {
                    return Ok(None);
                }
                path
            }
        };
        let text = std::fs::read_to_string(&path).map_err(|error| {
            anyhow::anyhow!(i18n::t_args(
                "config-read-failed",
                &[
                    ("path", &path.display().to_string()),
                    ("error", &error.to_string())
                ]
            ))
        })?;
        let config = parse(&text).map_err(|error| {
            anyhow::anyhow!(i18n::t_args(
                "config-invalid",
                &[("error", &error.to_string())]
            ))
        })?;
        Ok(Some(config))
    }

    fn validate(&self) -> Result<()> {
        if self.version != 1 {
            bail!(
                "{}",
                i18n::t_args(
                    "config-version-unsupported",
                    &[("version", &self.version.to_string())]
                )
            );
        }
        if self.layout.right_indent > u16::MAX as u32 {
            bail!("{}", i18n::t("config-right-indent-too-large"));
        }
        if let Some(Transient::SameDir(value)) = &self.layout.transient
            && value != "same-dir"
        {
            bail!("{}", i18n::t("config-transient-invalid"));
        }
        if let Some(ShowWritable::Version(value)) = self
            .segments
            .get("dir")
            .and_then(|segment| segment.behavior.show_writable.as_ref())
            && !matches!(value.as_str(), "v2" | "v3")
        {
            bail!("{}", i18n::t("config-dir-show-writable-invalid"));
        }
        if let Some(length) = self
            .segments
            .get("dir")
            .and_then(|segment| segment.behavior.shorten_dir_length)
            && !(1..=20).contains(&length)
        {
            bail!("{}", i18n::t("config-dir-shorten-length-invalid"));
        }
        for name in self.segments.keys() {
            if !matches!(name.as_str(), "dir" | "text") {
                bail!(
                    "{}",
                    i18n::t_args("config-unknown-segment", &[("segment", name)])
                );
            }
        }
        for line in &self.layout.left {
            for item in line {
                if let LineItem::Segment(name) = item
                    && !matches!(name.as_str(), "dir" | "text")
                {
                    bail!(
                        "{}",
                        i18n::t_args("config-unknown-segment", &[("segment", name)])
                    );
                }
                if let LineItem::Instance(instance) = item
                    && !matches!(instance.segment.as_str(), "dir" | "text")
                {
                    bail!(
                        "{}",
                        i18n::t_args("config-unknown-segment", &[("segment", &instance.segment)])
                    );
                }
            }
        }
        for line in &self.layout.right {
            for item in line {
                if let LineItem::Segment(name) = item
                    && !matches!(name.as_str(), "dir" | "text")
                {
                    bail!(
                        "{}",
                        i18n::t_args("config-unknown-segment", &[("segment", name)])
                    );
                }
                if let LineItem::Instance(instance) = item
                    && !matches!(instance.segment.as_str(), "dir" | "text")
                {
                    bail!(
                        "{}",
                        i18n::t_args("config-unknown-segment", &[("segment", &instance.segment)])
                    );
                }
            }
        }
        Ok(())
    }

    /// The first header row, until the renderer takes over.
    pub fn header_line(&self, cwd: &Path) -> Option<String> {
        let line = self.layout.left.first()?;
        let mut text = String::new();
        for item in line {
            match item {
                LineItem::Segment(name) if name == "dir" => {
                    text.push_str(&cwd.display().to_string());
                }
                LineItem::Instance(instance) if instance.segment == "dir" => {
                    text.push_str(&cwd.display().to_string());
                }
                LineItem::Text(item) => text.push_str(&item.text),
                LineItem::Segment(_) | LineItem::Instance(_) => {}
            }
        }
        (!text.is_empty()).then_some(text)
    }
}

pub fn load(explicit: Option<&Path>) -> Result<Option<Config>> {
    Config::load(explicit)
}

fn parse(text: &str) -> Result<Config> {
    let deserializer = toml::de::Deserializer::parse(text)?;
    let config: Config = serde_path_to_error::deserialize(deserializer)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    config.validate()?;
    Ok(config)
}

fn default_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("p11k").join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_ok(text: &str) -> Config {
        parse(text).expect("valid config")
    }

    #[test]
    fn parses_a_minimal_config() {
        let config = parse_ok(
            r#"
                version = 1

                [layout]
                left = [["dir"]]
                right = []
            "#,
        );
        assert_eq!(config.layout.left.len(), 1);
        assert!(config.layout.right.is_empty());
    }

    #[test]
    fn rejects_unknown_fields() {
        let error = parse(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                wat = true
            "#,
        )
        .unwrap_err();
        assert!(error.to_string().contains("unknown field"));
    }

    #[test]
    fn rejects_unknown_segments() {
        let error = parse(
            r#"
                version = 1
                [layout]
                left = [["vcs"]]
                right = []
            "#,
        )
        .unwrap_err();
        assert!(error.to_string().contains("unknown segment"));
    }

    #[test]
    fn renders_dir_and_text() {
        let config = parse_ok(
            r#"
                version = 1
                [layout]
                left = [[{ text = "x" }, "dir"]]
                right = []
            "#,
        );
        let line = config.header_line(Path::new("/tmp")).expect("header line");
        assert_eq!(line, "x/tmp");
    }
}
