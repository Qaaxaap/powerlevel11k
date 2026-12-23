//! The top-level theme file.

use unicode_width::UnicodeWidthChar;

use super::*;
use crate::i18n;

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
    /// When the key is absent the built-in p10k domain map is used; a present array, including
    /// an empty one, replaces it.
    #[serde(default)]
    pub vcs_remote_icons: Option<Vec<VcsRemoteIcon>>,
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
