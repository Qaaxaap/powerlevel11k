//! Spec-shaped TOML types.
//!
//! This module is deliberately separate from the legacy [`crate::config::Config`] model. It is the
//! raw syntax layer: it accepts the closed top-level table, the layout input row and the full
//! presentation fields. Compilation and registry lookup belong in a later layer.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;
use serde::de;
use unicode_width::UnicodeWidthChar;

use super::Color;
use crate::i18n;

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

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ThemeFile {
    #[schemars(range(min = 1, max = 1))]
    pub version: u32,
    #[serde(default)]
    pub icon_mode: Option<IconMode>,
    #[serde(default)]
    pub defaults: StyleFile,
    pub layout: LayoutFile,
    #[serde(default)]
    pub segments: BTreeMap<String, Presentation>,
    #[serde(default)]
    pub separators: SeparatorFile,
    #[serde(default)]
    pub frame: FrameFile,
    #[serde(default)]
    pub ruler: RulerFile,
    #[serde(default)]
    pub icons: BTreeMap<String, Icon>,
    /// When the key is absent the built-in classes are used; an empty array replaces them.
    #[serde(default)]
    pub dir_classes: Option<Vec<DirClass>>,
    #[serde(default)]
    pub vcs_remote_icons: Vec<VcsRemoteIcon>,
}

impl ThemeFile {
    /// Validate the parts that do not need the segment registry.
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.version == 1,
            i18n::t_args(
                "config-version-unsupported",
                &[("version", &self.version.to_string())]
            )
        );
        anyhow::ensure!(
            self.layout.right_indent <= u32::from(u16::MAX),
            i18n::t("config-right-indent-too-large")
        );
        if let Some(input) = &self.layout.input {
            for rows in [&input.left, &input.right]
                .into_iter()
                .filter_map(|rows| rows.as_ref())
            {
                anyhow::ensure!(rows.len() <= 1, i18n::t("config-input-row-too-many-rows"));
            }
        }
        if let Some(ruler) = &self.ruler.char {
            let mut chars = ruler.chars();
            let Some(character) = chars.next() else {
                anyhow::bail!(i18n::t("config-ruler-char-invalid"));
            };
            anyhow::ensure!(
                chars.next().is_none() && character.width() == Some(1),
                i18n::t("config-ruler-char-invalid")
            );
        }
        Ok(())
    }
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

#[derive(Clone, Debug, JsonSchema)]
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

#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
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

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct VcsRemoteIcon {
    pub pattern: String,
    pub icon: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
        version = 1

        [layout]
        left = [["dir"]]
        right = []
    "#;

    #[test]
    fn parses_the_minimal_file() {
        let theme: ThemeFile = toml::from_str(MINIMAL).expect("minimal config parses");
        assert_eq!(theme.version, 1);
        assert_eq!(theme.layout.left.len(), 1);
        assert!(theme.layout.input.is_none());
        assert!(theme.dir_classes.is_none());
    }

    #[test]
    fn keeps_the_input_row() {
        let theme: ThemeFile = toml::from_str(
            r#"
                version = 1

                [layout]
                left = []
                right = []

                [layout.input]
                left = [["dir", { segment = "text", content = "> ", fg = 1 }]]
                right = [[]]
            "#,
        )
        .expect("input row parses");
        let input = theme.layout.input.expect("input table");
        let left = input.left.expect("left rows");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].len(), 2);
        assert!(input.right.expect("right rows").iter().all(Vec::is_empty));
    }

    #[test]
    fn distinguishes_absent_and_empty_dir_classes() {
        let absent: ThemeFile = toml::from_str(MINIMAL).expect("minimal config parses");
        assert!(absent.dir_classes.is_none());

        let empty: ThemeFile = toml::from_str(
            r#"
                version = 1
                dir-classes = []

                [layout]
                left = []
                right = []
            "#,
        )
        .expect("empty class table parses");
        assert!(empty.dir_classes.is_some_and(|classes| classes.is_empty()));
    }

    #[test]
    fn rejects_unknown_top_level_keys() {
        let error = toml::from_str::<ThemeFile>(
            r#"
                version = 1
                shell = "zsh"

                [layout]
                left = []
                right = []
            "#,
        )
        .expect_err("unknown key must fail");
        assert!(error.to_string().contains("unknown field"), "{error}");
    }

    #[test]
    fn rejects_unknown_instance_fields() {
        let error = toml::from_str::<ThemeFile>(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", unknown = 1 }]]
                right = []
            "#,
        )
        .expect_err("unknown instance field must fail");
        assert!(error.to_string().contains("unknown field"), "{error}");
    }

    #[test]
    fn rejects_text_plus_content() {
        let error = toml::from_str::<ThemeFile>(
            r#"
                version = 1

                [layout]
                left = [[{ text = "a", content = "b" }]]
                right = []
            "#,
        )
        .expect_err("text and content must not coexist");
        assert!(
            error
                .to_string()
                .contains(&i18n::t("config-text-content-conflict")),
            "{error}"
        );
    }

    #[test]
    fn rejects_a_non_boolean_joined() {
        let error = toml::from_str::<ThemeFile>(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", joined = "yes" }]]
                right = []
            "#,
        )
        .expect_err("joined must be boolean");
        assert!(
            error
                .to_string()
                .contains(&i18n::t("config-layout-instance-joined")),
            "{error}"
        );
    }

    #[test]
    fn parses_states_roles_and_parts() {
        let theme: ThemeFile = toml::from_str(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", states = { WORK = { fg = 2 } } }]]
                right = []

                [segments.dir]
                content = "{cwd}"
                icon = ""
                parts = { left = { text = "in ", fg = 8 }, middle = " " }
                [segments.dir.roles.ANCHOR]
                fg = 1
            "#,
        )
        .expect("presentation parses");
        let dir = theme.segments.get("dir").expect("dir definition");
        assert!(dir.parts.left.is_some());
        assert!(dir.roles.contains_key("ANCHOR"));
    }
}
