//! Spec-shaped TOML types.
//!
//! This is the raw syntax layer. It accepts the closed top-level table, the layout input row and
//! the full presentation fields; `config::compile` resolves it against the segment registry.

use std::collections::BTreeMap;
use std::path::Path;

use schemars::JsonSchema;
use serde::Deserialize;
use serde::de;

use super::Color;
use crate::i18n;

mod theme;

pub use theme::ThemeFile;

#[derive(Debug, Clone, JsonSchema, PartialEq, Eq)]
#[serde(untagged)]
pub enum BgColor {
    Color(Color),
    None(NoneColor),
}

impl<'de> Deserialize<'de> for BgColor {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        if value == serde_json::Value::String("none".into()) {
            return Ok(Self::None(NoneColor::None));
        }
        serde_json::from_value(value)
            .map(Self::Color)
            .map_err(|_| de::Error::custom(i18n::t("config-bg-color-expected")))
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum NoneColor {
    None,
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
pub struct StyleFile {
    pub fg: Option<Color>,
    pub bg: Option<BgColor>,
    pub bold: Option<bool>,
}

/// When the engine folds the previous prompt into a single transient line.
#[derive(Debug, Clone, Copy, Default, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum TransientPrompt {
    /// Keep the full prompt in the scrollback.
    #[default]
    Off,
    /// Fold after every command.
    Always,
    /// Fold only when the command did not change the working directory.
    SameDir,
}

impl<'de> Deserialize<'de> for TransientPrompt {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        match String::deserialize(deserializer)?.as_str() {
            "off" => Ok(Self::Off),
            "always" => Ok(Self::Always),
            "same-dir" => Ok(Self::SameDir),
            _ => Err(de::Error::custom(i18n::t(
                "config-transient-prompt-invalid",
            ))),
        }
    }
}

impl TransientPrompt {
    /// Whether the prompt for `current` folds when its command is submitted.
    ///
    /// `previous` is the working directory of the prompt before `current`. The first prompt has
    /// no previous directory, so `same-dir` keeps it whole (matching p10k and the old engine).
    pub fn folds(self, previous: Option<&Path>, current: &Path) -> bool {
        match self {
            Self::Off => false,
            Self::Always => true,
            Self::SameDir => previous == Some(current),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct LayoutFile {
    pub left: Vec<Vec<Item>>,
    pub right: Vec<Vec<Item>>,
    #[serde(default)]
    pub input: Option<InputFile>,
    #[serde(default)]
    pub prompt_add_newline: u32,
    #[serde(default)]
    pub show_ruler: bool,
    #[serde(default)]
    pub transient_prompt: TransientPrompt,
    #[serde(default = "default_right_indent")]
    #[schemars(range(min = 0, max = 65535))]
    pub right_indent: u32,
}

fn default_right_indent() -> u32 {
    1
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct InputFile {
    #[serde(default)]
    #[schemars(length(max = 1))]
    pub left: Option<Vec<Vec<Item>>>,
    #[serde(default)]
    #[schemars(length(max = 1))]
    pub right: Option<Vec<Vec<Item>>>,
}

#[derive(Debug, JsonSchema)]
#[serde(untagged)]
pub enum Item {
    Segment(String),
    Instance(Instance),
    Text(TextItem),
}

impl<'de> Deserialize<'de> for Item {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::String(segment) => Ok(Self::Segment(segment)),
            serde_json::Value::Object(object) => {
                if object.contains_key("segment") && object.contains_key("text") {
                    return Err(de::Error::custom(i18n::t("config-layout-item-choice")));
                }
                if object.contains_key("text") && object.contains_key("content") {
                    return Err(de::Error::custom(i18n::t("config-text-content-conflict")));
                }
                if object.contains_key("segment") {
                    serde_json::from_value(serde_json::Value::Object(object))
                        .map(Self::Instance)
                        .map_err(de::Error::custom)
                } else if object.contains_key("text") {
                    serde_json::from_value(serde_json::Value::Object(object))
                        .map(Self::Text)
                        .map_err(de::Error::custom)
                } else {
                    Err(de::Error::custom(i18n::t("config-layout-item-choice")))
                }
            }
            _ => Err(de::Error::custom(i18n::t("config-layout-item-table"))),
        }
    }
}

#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields)]
#[serde(rename_all = "kebab-case")]
pub struct Instance {
    pub segment: String,
    #[serde(default)]
    pub joined: bool,
    #[serde(flatten)]
    pub presentation: Presentation,
}

impl<'de> Deserialize<'de> for Instance {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let mut value = serde_json::Value::deserialize(deserializer)?;
        let object = value
            .as_object_mut()
            .ok_or_else(|| de::Error::custom(i18n::t("config-layout-item-table")))?;
        let segment = match object.remove("segment") {
            Some(serde_json::Value::String(segment)) => segment,
            Some(_) => return Err(de::Error::custom(i18n::t("config-layout-instance-segment"))),
            None => return Err(de::Error::custom(i18n::t("config-layout-instance-segment"))),
        };
        let joined = match object.remove("joined") {
            Some(serde_json::Value::Bool(joined)) => joined,
            Some(_) => return Err(de::Error::custom(i18n::t("config-layout-instance-joined"))),
            None => false,
        };
        let presentation = serde_json::from_value(value).map_err(de::Error::custom)?;
        Ok(Self {
            segment,
            joined,
            presentation,
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct TextItem {
    pub text: String,
    #[serde(default)]
    pub joined: bool,
    pub fg: Option<Color>,
    pub bg: Option<BgColor>,
    pub bold: Option<bool>,
    pub icon: Option<IconSpec>,
    pub icon_fg: Option<Color>,
    pub icon_before_content: Option<IconBefore>,
    #[serde(default)]
    pub parts: Parts,
    #[serde(default)]
    pub roles: BTreeMap<String, Role>,
    #[serde(default)]
    pub states: BTreeMap<String, State>,
    pub behavior: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Presentation {
    pub fg: Option<Color>,
    pub bg: Option<BgColor>,
    pub bold: Option<bool>,
    pub icon: Option<IconSpec>,
    pub icon_fg: Option<Color>,
    pub icon_before_content: Option<IconBefore>,
    pub content: Option<String>,
    #[serde(default)]
    pub parts: Parts,
    #[serde(default)]
    pub roles: BTreeMap<String, Role>,
    #[serde(default)]
    pub states: BTreeMap<String, State>,
    pub behavior: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, JsonSchema)]
#[serde(untagged)]
pub enum IconSpec {
    Name(String),
    Inline(Icon),
}

impl<'de> Deserialize<'de> for IconSpec {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::String(name) => Ok(Self::Name(name)),
            serde_json::Value::Object(_) => serde_json::from_value(value)
                .map(Self::Inline)
                .map_err(|_| de::Error::custom(i18n::t("config-icon-spec-invalid"))),
            _ => Err(de::Error::custom(i18n::t("config-icon-spec-invalid"))),
        }
    }
}

#[derive(Debug, Clone, Copy, JsonSchema, PartialEq, Eq)]
#[serde(untagged)]
pub enum IconBefore {
    Bool(bool),
    Auto(AutoMode),
}

impl<'de> Deserialize<'de> for IconBefore {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::Bool(value) => Ok(Self::Bool(value)),
            serde_json::Value::String(value) if value == "auto" => Ok(Self::Auto(AutoMode::Auto)),
            _ => Err(de::Error::custom(i18n::t("config-icon-before-invalid"))),
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum AutoMode {
    Auto,
}

#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Parts {
    pub left: Option<Part>,
    pub middle: Option<Part>,
    pub right: Option<Part>,
}

#[derive(Clone, Debug, JsonSchema)]
#[serde(untagged)]
pub enum Part {
    Text(String),
    Styled(StyledPart),
}

impl<'de> Deserialize<'de> for Part {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::String(text) => Ok(Self::Text(text)),
            serde_json::Value::Object(object) => {
                if !object.contains_key("text") {
                    return Err(de::Error::custom(i18n::t("config-part-text-required")));
                }
                serde_json::from_value(serde_json::Value::Object(object))
                    .map(Self::Styled)
                    .map_err(de::Error::custom)
            }
            _ => Err(de::Error::custom(i18n::t("config-part-invalid"))),
        }
    }
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct StyledPart {
    pub text: String,
    pub fg: Option<Color>,
    pub bg: Option<BgColor>,
    pub bold: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Role {
    pub fg: Option<Color>,
    pub bg: Option<BgColor>,
    pub bold: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct State {
    pub fg: Option<Color>,
    pub bg: Option<BgColor>,
    pub bold: Option<bool>,
    pub icon: Option<IconSpec>,
    pub icon_fg: Option<Color>,
    pub icon_before_content: Option<IconBefore>,
    pub content: Option<String>,
    #[serde(default)]
    pub parts: Parts,
    #[serde(default)]
    pub roles: BTreeMap<String, Role>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct SeparatorFile {
    pub icon_padding: Option<IconPadding>,
    pub left: Option<SeparatorSide>,
    pub right: Option<SeparatorSide>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum IconPadding {
    None,
    Moderate,
    Always,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct SeparatorSide {
    pub segment: Option<String>,
    pub sub: Option<String>,
    pub start: Option<String>,
    pub end: Option<String>,
    pub left_space: Option<String>,
    pub right_space: Option<String>,
    pub sub_fg: Option<Color>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct FrameFile {
    #[serde(default)]
    pub style: StyleFile,
    pub first: Option<FrameRow>,
    pub newline: Option<FrameRow>,
    pub last: Option<FrameRow>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct FrameRow {
    pub prefix: Option<Part>,
    pub suffix: Option<Part>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct RulerFile {
    /// One display-width-1 character.
    #[schemars(length(equal = 1))]
    pub char: Option<String>,
    pub fg: Option<Color>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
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
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct VcsRemoteIcon {
    pub pattern: String,
    pub icon: Option<String>,
}

#[cfg(test)]
mod tests;
