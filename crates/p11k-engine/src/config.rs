//! TOML theme loading and shared color types.

use std::borrow::Cow;
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::Result;
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::Deserialize;
use serde::de::{self, Visitor};

use crate::i18n;

pub mod compile;
pub mod pattern;
pub mod raw;
pub mod schema;
pub mod template;

use self::compile::CompiledTheme;
use self::raw::ThemeFile;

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

fn default_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("p11k").join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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
    fn rejects_a_non_ascii_hex_color_without_panicking() {
        assert_eq!(parse_hex("#界abc"), None);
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
