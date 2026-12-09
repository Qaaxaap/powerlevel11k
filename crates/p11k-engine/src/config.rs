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
use crate::segments::{self, RenderContext, SegmentBehavior};

pub mod compile;
pub mod pattern;
pub mod raw;
pub mod schema;
pub mod template;

use self::compile::CompiledTheme;
use self::raw::ThemeFile;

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
    pub behavior: Option<serde_json::Value>,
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
    if value.len() != 6 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(value, 16).ok()?;
    Some(((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
}

impl JsonSchema for Color {
    fn schema_name() -> Cow<'static, str> {
        "Color".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        schemars::json_schema!({
            "oneOf": [
                { "type": "integer", "minimum": 0, "maximum": 255 },
                { "type": "string", "pattern": "^#[0-9a-fA-F]{6}$" },
                {
                    "type": "string",
                    "enum": [
                        "default",
                        "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
                        "brightblack", "brightred", "brightgreen", "brightyellow",
                        "brightblue", "brightmagenta", "brightcyan", "brightwhite"
                    ]
                }
            ]
        })
    }
}

/// The legacy loader, kept as scaffolding until the styled renderer and input row land.
impl Config {
    pub fn load(explicit: Option<&Path>) -> Result<Option<CompiledConfig>> {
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
        let config = config.compile().map_err(|error| {
            anyhow::anyhow!(i18n::t_args(
                "config-invalid",
                &[("error", &format!("{}: {error}", path.display()))]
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
        Ok(())
    }

    pub fn compile(self) -> Result<CompiledConfig> {
        let registry = segments::registry();
        let mut compiled = BTreeMap::new();
        for (name, segment) in &self.segments {
            compiled.insert(
                name.clone(),
                compile_segment(name, segment.behavior.as_ref(), registry)?,
            );
        }
        for line in self.layout.left.iter().chain(self.layout.right.iter()) {
            for item in line {
                let name = match item {
                    LineItem::Segment(name) => Some(name.as_str()),
                    LineItem::Instance(instance) => Some(instance.segment.as_str()),
                    LineItem::Text(_) => None,
                };
                if let Some(name) = name {
                    if name == "text" {
                        bail!("{}", i18n::t("config-text-layout-invalid"));
                    }
                    if !compiled.contains_key(name) {
                        compiled.insert(name.to_string(), compile_segment(name, None, registry)?);
                    }
                }
            }
        }
        Ok(CompiledConfig {
            layout: self.layout,
            segments: compiled,
        })
    }
}

pub struct CompiledConfig {
    layout: Layout,
    segments: BTreeMap<String, Box<dyn SegmentBehavior>>,
}

impl CompiledConfig {
    /// The first header row, until the renderer takes over.
    pub fn header_line(&self, cwd: &Path) -> Option<String> {
        let line = self.layout.left.first()?;
        let context = RenderContext { cwd };
        let mut text = String::new();
        for item in line {
            match item {
                LineItem::Text(item) => text.push_str(&item.text),
                LineItem::Segment(name) => self.append_segment(name, &context, &mut text),
                LineItem::Instance(instance) => {
                    self.append_segment(&instance.segment, &context, &mut text);
                }
            }
        }
        (!text.is_empty()).then_some(text)
    }

    fn append_segment(&self, name: &str, context: &RenderContext, text: &mut String) {
        if let Some(behavior) = self.segments.get(name)
            && let Some(output) = behavior.render(context)
        {
            // The legacy header renderer paints text only; the compiled renderer owns
            // roles, states and styling.
            for span in output.spans {
                text.push_str(&span.text);
            }
        }
    }
}

fn compile_segment(
    name: &str,
    behavior: Option<&serde_json::Value>,
    registry: &BTreeMap<&'static str, &'static dyn segments::Segment>,
) -> Result<Box<dyn SegmentBehavior>> {
    let Some(segment) = registry.get(name) else {
        bail!(
            "{}",
            i18n::t_args("config-unknown-segment", &[("segment", name)])
        );
    };
    segment.parse_behavior(behavior).map_err(|error| {
        anyhow::anyhow!(i18n::t_args(
            "config-behavior-invalid",
            &[("segment", name), ("error", &error.to_string())]
        ))
    })
}

pub fn load(explicit: Option<&Path>) -> Result<Option<CompiledTheme>> {
    let path = match explicit {
        Some(path) => path.to_path_buf(),
        None => {
            let Some(path) = default_path() else {
                return Ok(None);
            };
            if !path.try_exists().map_err(|error| {
                anyhow::anyhow!(i18n::t_args(
                    "config-read-failed",
                    &[
                        ("path", &path.display().to_string()),
                        ("error", &error.to_string())
                    ]
                ))
            })? {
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
    let theme = parse_theme(&text).map_err(|error| {
        anyhow::anyhow!(i18n::t_args(
            "config-invalid",
            &[("error", &format!("{}: {error}", path.display()))]
        ))
    })?;
    let theme = theme.compile().map_err(|error| {
        anyhow::anyhow!(i18n::t_args(
            "config-invalid",
            &[("error", &format!("{}: {error}", path.display()))]
        ))
    })?;
    Ok(Some(theme))
}

fn parse_theme(text: &str) -> Result<ThemeFile> {
    let deserializer = toml::de::Deserializer::parse(text)?;
    serde_path_to_error::deserialize(deserializer).map_err(|error| anyhow::anyhow!("{error}"))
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
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn parse_ok(text: &str) -> Config {
        parse(text).expect("valid config")
    }

    fn compile_ok(text: &str) -> CompiledConfig {
        parse_ok(text).compile().expect("valid config")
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
    fn rejects_a_non_ascii_hex_color_without_panicking() {
        assert_eq!(parse_hex("#界abc"), None);
    }

    #[test]
    fn rejects_unknown_segments() {
        let error = parse_ok(
            r#"
                version = 1
                [layout]
                left = [["vcs"]]
                right = []
            "#,
        )
        .compile()
        .err()
        .expect("unknown segment");
        assert!(error.to_string().contains("unknown segment"));
    }

    #[test]
    fn rejects_unknown_behavior() {
        let error = parse_ok(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []

                [segments.dir.behavior]
                wat = true
            "#,
        )
        .compile()
        .err()
        .expect("unknown behavior");
        assert!(error.to_string().contains("unknown field"));
        assert!(
            error.to_string().contains("dir"),
            "the error should name the segment: {error}"
        );
    }

    // The legacy loader treats `text` as a layout item only. The compiled theme
    // accepts it as a segment reference; the runtime path no longer uses this loader.
    #[test]
    fn rejects_text_as_a_segment_reference() {
        let error = parse_ok(
            r#"
                version = 1
                [layout]
                left = [["text"]]
                right = []
            "#,
        )
        .compile()
        .err()
        .expect("text layout reference");
        assert!(error.to_string().contains("layout item"));
    }

    #[test]
    fn rejects_a_text_behavior_table() {
        let error = parse_ok(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []

                [segments.text.behavior]
                wat = true
            "#,
        )
        .compile()
        .err()
        .expect("text behavior");
        assert!(error.to_string().contains("text"));
    }

    #[test]
    fn renders_dir_and_text() {
        let config = compile_ok(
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

    fn temp_config_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "p11k-config-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp config dir");
        dir
    }

    #[test]
    fn loads_an_explicit_theme() {
        let dir = temp_config_dir();
        let path = dir.join("config.toml");
        std::fs::write(
            &path,
            r#"
                version = 1

                [layout]
                left = [["dir"]]
                right = []
            "#,
        )
        .expect("write temp config");

        let theme = load(Some(&path)).expect("load").expect("theme");
        assert_eq!(theme.layout.left.len(), 1);
        std::fs::remove_dir_all(&dir).expect("remove temp config dir");
    }

    #[test]
    fn an_invalid_explicit_file_reports_its_path() {
        let dir = temp_config_dir();
        let path = dir.join("config.toml");
        std::fs::write(&path, "version = 1\n[layout]\nleft = [\n").expect("write temp config");

        let error = load(Some(&path))
            .map(|_| ())
            .expect_err("invalid theme")
            .to_string();
        assert!(
            error.contains(&path.display().to_string()),
            "the parse error should name the file: {error}"
        );
        std::fs::remove_dir_all(&dir).expect("remove temp config dir");
    }

    #[test]
    fn a_missing_explicit_file_reports_its_path() {
        let dir = temp_config_dir();
        let path = dir.join("missing.toml");

        let error = load(Some(&path))
            .map(|_| ())
            .expect_err("missing theme")
            .to_string();
        assert!(
            error.contains(&path.display().to_string()),
            "the read error should name the file: {error}"
        );
        std::fs::remove_dir_all(&dir).expect("remove temp config dir");
    }
}
