//! Built-in icon glyphs.

mod p10k;

pub use p10k::Glyphs;
pub(crate) use p10k::P10K_ICONS;

use crate::config::raw::IconMode;

macro_rules! aliases {
    ($(($name:literal, $key:literal)),* $(,)?) => {
        /// Configuration names currently exposed for built-in icons.
        ///
        /// The vendored p10k table is larger; aliases are added here when a segment starts using
        /// a new icon.
        pub const CONFIG_NAMES: &[&str] = &[$($name),*];

        const ALIASES: &[(&str, &str)] = &[$(($name, $key)),*];
    };
}

aliases![
    ("folder", "FOLDER_ICON"),
    ("home", "HOME_ICON"),
    ("home-sub", "HOME_SUB_ICON"),
    ("etc", "ETC_ICON"),
    ("git", "VCS_GIT_ICON"),
    ("git-branch", "VCS_BRANCH_ICON"),
    ("git-untracked", "VCS_UNTRACKED_ICON"),
    ("git-commit", "VCS_COMMIT_ICON"),
    ("git-staged", "VCS_STAGED_ICON"),
    ("git-unstaged", "VCS_UNSTAGED_ICON"),
    ("git-tag", "VCS_TAG_ICON"),
    ("git-stash", "VCS_STASH_ICON"),
    ("git-remote-branch", "VCS_REMOTE_BRANCH_ICON"),
    ("git-incoming", "VCS_INCOMING_CHANGES_ICON"),
    ("git-outgoing", "VCS_OUTGOING_CHANGES_ICON"),
    ("git-loading", "VCS_LOADING_ICON"),
    ("git-archlinux", "VCS_GIT_ARCHLINUX_ICON"),
    ("git-azure", "VCS_GIT_AZURE_ICON"),
    ("git-bitbucket", "VCS_GIT_BITBUCKET_ICON"),
    ("git-codeberg", "VCS_GIT_CODEBERG_ICON"),
    ("git-debian", "VCS_GIT_DEBIAN_ICON"),
    ("git-freebsd", "VCS_GIT_FREEBSD_ICON"),
    ("git-freedesktop", "VCS_GIT_FREEDESKTOP_ICON"),
    ("git-gitea", "VCS_GIT_GITEA_ICON"),
    ("git-github", "VCS_GIT_GITHUB_ICON"),
    ("git-gitlab", "VCS_GIT_GITLAB_ICON"),
    ("git-gnome", "VCS_GIT_GNOME_ICON"),
    ("git-gnu", "VCS_GIT_GNU_ICON"),
    ("git-kde", "VCS_GIT_KDE_ICON"),
    ("git-linux", "VCS_GIT_LINUX_ICON"),
    ("git-sourcehut", "VCS_GIT_SOURCEHUT_ICON"),
    ("user", "USER_ICON"),
    ("lock", "LOCK_ICON"),
    ("ok", "OK_ICON"),
    ("error", "FAIL_ICON"),
    ("star", "STAR_ICON"),
    ("time", "TIME_ICON"),
];

/// Whether `name` follows the configuration icon-name grammar. Callers additionally check the
/// name against the built-in aliases and custom `[icons]` entries.
pub(crate) fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

pub fn lookup(name: &str) -> Option<Glyphs> {
    let key = ALIASES
        .iter()
        .find_map(|(alias, key)| (*alias == name).then_some(*key))?;
    lookup_key(key)
}

pub(crate) fn lookup_key(key: &str) -> Option<Glyphs> {
    P10K_ICONS
        .iter()
        .find(|icon| icon.key == key)
        .map(|icon| icon.glyphs)
}

pub fn glyph(glyphs: Glyphs, mode: IconMode) -> &'static str {
    match mode {
        IconMode::Nerdfont => glyphs.nf,
        IconMode::Compatible => glyphs.compat,
        IconMode::Ascii => glyphs.ascii,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_no_duplicate_keys() {
        assert_eq!(P10K_ICONS.len(), 142);
        let mut keys: Vec<_> = P10K_ICONS.iter().map(|icon| icon.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), P10K_ICONS.len());
    }

    #[test]
    fn every_config_name_resolves() {
        for name in CONFIG_NAMES {
            assert!(lookup(name).is_some(), "{name}");
        }
        let names: std::collections::BTreeSet<_> = CONFIG_NAMES.iter().copied().collect();
        let aliases: std::collections::BTreeSet<_> =
            ALIASES.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, aliases);
    }

    #[test]
    fn builtins_use_the_expected_mode_slots() {
        let star = lookup("star").expect("star");
        assert_eq!(glyph(star, IconMode::Nerdfont), "\u{f005}");
        assert_eq!(glyph(star, IconMode::Compatible), "\u{2605}");
        assert_eq!(glyph(star, IconMode::Ascii), "*");

        let user = lookup("user").expect("user");
        assert_eq!(glyph(user, IconMode::Nerdfont), "\u{f007}");
        assert_eq!(glyph(user, IconMode::Compatible), "\u{1f464}");
        assert_eq!(glyph(user, IconMode::Ascii), "u");

        let folder = lookup("folder").expect("folder");
        assert_eq!(glyph(folder, IconMode::Nerdfont), "\u{f115}");
        assert_eq!(glyph(folder, IconMode::Compatible), "");
    }

    #[test]
    fn ascii_hash_glyphs_are_preserved() {
        for key in ["ROOT_ICON", "VCS_STASH_ICON"] {
            let glyphs = lookup_key(key).expect(key);
            assert_eq!(glyph(glyphs, IconMode::Ascii), "#", "{key}");
        }
    }
}
