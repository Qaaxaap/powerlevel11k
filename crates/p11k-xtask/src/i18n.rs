//! xtask localisation: language detection comes from the engine, the catalog is xtask's own.

use std::borrow::Cow;
use std::collections::HashMap;

use fluent_bundle::FluentValue;
use fluent_templates::{Loader, static_loader};

static_loader! {
    static EMBEDDED = {
        locales: "./locales",
        fallback_language: "en",
        customise: |bundle| bundle.set_use_isolating(false),
    };
}

pub(crate) fn init() {
    p11k_engine::i18n::init();
}

pub(crate) fn t(id: &str) -> String {
    lookup(id, None)
}

pub(crate) fn t_args(id: &str, args: &[(&str, &str)]) -> String {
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
    match EMBEDDED.try_lookup_complete(&p11k_engine::i18n::language(), id, args) {
        Some(message) => message,
        None => {
            debug_assert!(false, "missing Fluent message id: {id}");
            id.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogs_contain_every_used_message() {
        for id in [
            "xtask-test-root-prompt",
            "xtask-test-root-skip-noninteractive",
            "xtask-test-root-skip-declined",
            "xtask-test-root-running",
            "xtask-test-root-passed",
            "xtask-test-root-no-executable",
            "xtask-test-root-refuse-root",
        ] {
            assert_ne!(t(id), id, "missing Fluent message {id}");
        }
        assert!(
            t_args("xtask-test-root-skip-timeout", &[("seconds", "60")]).contains("60"),
            "timeout message must interpolate the duration"
        );
        assert!(
            t_args("xtask-test-root-failed", &[("status", "1")]).contains('1'),
            "failure message must interpolate the status"
        );
        assert!(
            t_args("xtask-test-root-compile-failed", &[("error", "eof")]).contains("eof"),
            "build failure must interpolate the error"
        );
        assert!(
            t_args("xtask-test-root-run-failed", &[("error", "spawn")]).contains("spawn"),
            "run failure must interpolate the error"
        );
        assert!(
            t_args("xtask-test-root-env-missing", &[("name", "env")]).contains("env"),
            "missing environment tool must interpolate the name"
        );
    }

    #[test]
    fn locale_catalogues_have_the_same_ids() {
        fn ids(source: &str) -> Vec<&str> {
            source
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .filter_map(|line| line.split_once('=').map(|(id, _)| id.trim()))
                .collect()
        }
        let mut english = ids(include_str!("../locales/en.ftl"));
        let mut chinese = ids(include_str!("../locales/zh-CN.ftl"));
        english.sort_unstable();
        chinese.sort_unstable();
        assert_eq!(english, chinese);
    }
}
