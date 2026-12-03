//! Fluent-backed localisation.
//!
//! English is the source language (`locales/en.ftl`); `locales/zh-CN.ftl` carries the Chinese
//! translation. Both are embedded at build time.
//!
//! `P11K_LANG` overrides the language. Otherwise the platform locale list decides, as
//! `sys-locale` reports it: `LANGUAGE` comes first, then `LC_ALL`, `LC_MESSAGES` and `LANG`. A
//! leading `C`/`POSIX` keeps English. A regional tag resolves to its bare language (`en_US` →
//! `en`), and a language the catalogue does not carry falls back to English.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

use fluent_bundle::FluentValue;
use fluent_langneg::{NegotiationStrategy, negotiate_languages};
use fluent_templates::{LanguageIdentifier, Loader, static_loader};

static_loader! {
    static EMBEDDED = {
        locales: "./locales",
        fallback_language: "en",
        // Fluent inserts Unicode isolating marks around variables by default. They are
        // invisible, but they count as characters in a terminal: a copied prompt or a width
        // calculation would carry them. The prompt is plain text, so turn them off.
        customise: |bundle| bundle.set_use_isolating(false),
    };
}

static LANGUAGE: OnceLock<LanguageIdentifier> = OnceLock::new();

/// Resolve the language once per process.
pub fn init() {
    let _ = LANGUAGE.set(detect_language());
}

/// The language selected at startup (English until [`init`] runs).
pub fn language() -> LanguageIdentifier {
    LANGUAGE
        .get()
        .cloned()
        .unwrap_or_else(|| EMBEDDED.fallback().clone())
}

/// Translate one message. A message id is the key in the `.ftl` file.
pub fn t(id: &str) -> String {
    lookup(id, None)
}

/// Translate one message with variables, e.g. `t_args("engine-terminal-degraded", &[("term", "dumb")])`.
pub fn t_args(id: &str, args: &[(&str, &str)]) -> String {
    let mut values: HashMap<Cow<'static, str>, FluentValue<'_>> = HashMap::new();
    for (key, value) in args {
        values.insert(
            Cow::Owned((*key).to_owned()),
            FluentValue::String(Cow::Borrowed(*value)),
        );
    }
    lookup(id, Some(&values))
}

fn lookup(id: &str, args: Option<&HashMap<Cow<'static, str>, FluentValue<'_>>>) -> String {
    match EMBEDDED.try_lookup_complete(&language(), id, args) {
        Some(message) => message,
        None => {
            // A missing id must not reach the terminal as `Unknown localization key`. The
            // catalogue test catches a misspelt id in the source; a release build falls back to
            // the id so the message is at least recognisable.
            debug_assert!(false, "missing Fluent message id: {id}");
            id.to_string()
        }
    }
}

fn detect_language() -> LanguageIdentifier {
    if let Some(value) = std::env::var("P11K_LANG")
        .ok()
        .filter(|value| !value.trim().is_empty())
    {
        return resolve(&parse_tags(&[value]), &available());
    }

    let locales: Vec<String> = sys_locale::get_locales().collect();
    // The platform list puts the preferred locale first. A leading `C`/`POSIX` asks for the
    // untranslated interface.
    if locales.first().is_some_and(|tag| is_c_or_posix(tag)) {
        return EMBEDDED.fallback().clone();
    }
    resolve(&parse_tags(&locales), &available())
}

/// The languages the embedded catalogue carries, in a stable order. `HashMap` iteration order is
/// unspecified, and a fixed order keeps the choice reproducible when two catalogues share a base
/// language.
fn available() -> Vec<LanguageIdentifier> {
    let mut locales: Vec<LanguageIdentifier> = EMBEDDED.locales().cloned().collect();
    locales.sort_by_key(|language| language.to_string());
    locales
}

/// Parse POSIX-style tags in order, dropping the ones that cannot be languages.
fn parse_tags(tags: &[String]) -> Vec<LanguageIdentifier> {
    tags.iter().filter_map(|tag| parse_tag(tag)).collect()
}

/// `en_US.UTF-8@euro` → `en-US`; `C`/`POSIX` and empty tags have no language.
fn parse_tag(tag: &str) -> Option<LanguageIdentifier> {
    let base = tag.split(['.', '@']).next()?.trim();
    if base.is_empty() || is_c_or_posix(base) {
        return None;
    }
    base.replace('_', "-").parse().ok()
}

fn is_c_or_posix(tag: &str) -> bool {
    let base = tag.split(['.', '@']).next().unwrap_or("").trim();
    base.eq_ignore_ascii_case("C") || base.eq_ignore_ascii_case("POSIX")
}

fn resolve(
    requested: &[LanguageIdentifier],
    available: &[LanguageIdentifier],
) -> LanguageIdentifier {
    negotiate_languages(
        requested,
        available,
        Some(EMBEDDED.fallback()),
        NegotiationStrategy::Lookup,
    )
    .first()
    .map(|language| (*language).clone())
    .unwrap_or_else(|| EMBEDDED.fallback().clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lang(tag: &str) -> LanguageIdentifier {
        tag.parse().expect("test language tag")
    }

    #[test]
    fn parses_posix_locale_tags() {
        assert_eq!(parse_tag("en_US.UTF-8"), Some(lang("en-US")));
        assert_eq!(parse_tag("zh_CN.UTF-8@euro"), Some(lang("zh-CN")));
        assert_eq!(parse_tag("C"), None);
        assert_eq!(parse_tag("POSIX"), None);
        assert_eq!(parse_tag(""), None);
    }

    #[test]
    fn resolves_regional_tags_to_the_bare_language() {
        let available = available();
        assert_eq!(resolve(&[lang("en-US")], &available), lang("en"));
        assert_eq!(resolve(&[lang("zh-HK")], &available), lang("zh-CN"));
        assert_eq!(resolve(&[lang("de")], &available), lang("en"));
        assert_eq!(resolve(&[], &available), lang("en"));
    }

    #[test]
    fn takes_the_first_supported_language_of_a_list() {
        let available = available();
        assert_eq!(
            resolve(&[lang("de"), lang("zh-CN")], &available),
            lang("zh-CN")
        );
    }

    #[test]
    fn the_fallback_language_is_english() {
        assert_eq!(*EMBEDDED.fallback(), lang("en"));
    }

    #[test]
    fn catalogues_and_source_agree_on_ids() {
        let en = catalogue_ids(include_str!("../locales/en.ftl"));
        let zh = catalogue_ids(include_str!("../locales/zh-CN.ftl"));
        assert_eq!(en, zh, "the two catalogues must carry the same ids");

        let source = source_message_ids();
        for id in &source {
            assert!(
                en.contains(id),
                "source uses an id missing from en.ftl: {id}"
            );
        }
        for id in &en {
            assert!(
                source.contains(id),
                "en.ftl carries an unreferenced id: {id}; source ids: {source:?}"
            );
        }
    }

    fn catalogue_ids(text: &str) -> std::collections::BTreeSet<String> {
        text.lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    return None;
                }
                let (id, _) = line.split_once('=')?;
                Some(id.trim().to_string())
            })
            .collect()
    }

    fn source_message_ids() -> std::collections::BTreeSet<String> {
        fn walk(dir: &std::path::Path, ids: &mut std::collections::BTreeSet<String>) {
            for entry in std::fs::read_dir(dir).expect("read source directory") {
                let path = entry.expect("read source entry").path();
                if path.is_dir() {
                    walk(&path, ids);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    let source = std::fs::read_to_string(&path).expect("read source file");
                    // Strip line comments but keep the line breaks: a call may put the id on
                    // the next line.
                    let code = source
                        .lines()
                        .map(|line| line.split("//").next().unwrap_or(""))
                        .collect::<Vec<_>>()
                        .join("\n");
                    for needle in ["t_args(", "t("] {
                        let mut rest = code.as_str();
                        while let Some(index) = rest.find(needle) {
                            // `.expect("…")` ends with `t("`; only a call at a word boundary counts.
                            let before = rest.as_bytes().get(index.wrapping_sub(1));
                            let boundary = index == 0
                                || before.is_some_and(|byte| {
                                    !byte.is_ascii_alphanumeric() && *byte != b'_'
                                });
                            if boundary {
                                let after = rest[index + needle.len()..].trim_start();
                                if let Some(after) = after.strip_prefix('"')
                                    && let Some(end) = after.find('"')
                                {
                                    let id = &after[..end];
                                    // The scanner also sees the `["t_args(", "t("]` pattern below.
                                    // A message id is lower-case ASCII, digits and `-`.
                                    if !id.is_empty()
                                        && id.bytes().all(|byte| {
                                            byte.is_ascii_lowercase()
                                                || byte.is_ascii_digit()
                                                || byte == b'-'
                                        })
                                    {
                                        ids.insert(id.to_string());
                                    }
                                }
                            }
                            rest = &rest[index + needle.len()..];
                        }
                    }
                }
            }
        }

        let mut ids = std::collections::BTreeSet::new();
        walk(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut ids,
        );
        ids
    }
}
