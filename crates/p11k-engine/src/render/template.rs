//! Render a parsed template with the variables supplied by a segment.

use std::collections::BTreeMap;

use crate::config::template::{Template, Token};
use crate::env::EnvironmentSnapshot;

/// Substitute `{name}` from the segment variables, `{env:VAR}` from the prompt-time
/// environment snapshot and literal text as written. A declared variable without a value
/// expands to an empty string.
pub(crate) fn render(
    template: &Template,
    variables: &BTreeMap<&'static str, String>,
    env: &EnvironmentSnapshot,
) -> String {
    let mut out = String::new();
    for token in template.tokens() {
        match token {
            Token::Literal(value) => out.push_str(value),
            Token::Environment(name) => {
                // `{env:VAR}` follows the shell: the snapshot comes from the environment
                // exported when this prompt was announced. An unset variable expands to
                // nothing, and a non-UTF-8 value is converted lossily for terminal text.
                if let Some(value) = env.get_lossy(name) {
                    out.push_str(&value);
                }
            }
            Token::Variable(name) => {
                if let Some(value) = variables.get(name.as_str()) {
                    out.push_str(value);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variables() -> BTreeMap<&'static str, String> {
        BTreeMap::from([("name", "p11k".to_owned())])
    }

    fn env(bytes: &[u8]) -> EnvironmentSnapshot {
        EnvironmentSnapshot::parse(bytes).expect("snapshot")
    }

    #[test]
    fn substitutes_variables_and_literals() {
        let template = Template::parse("x {name} {{}}", &["name"]).expect("template");
        assert_eq!(render(&template, &variables(), &env(b"")), "x p11k {}");
    }

    #[test]
    fn a_missing_variable_expands_to_empty() {
        let template = Template::parse("[{other}]", &["other"]).expect("template");
        assert_eq!(render(&template, &variables(), &env(b"")), "[]");
    }

    #[test]
    fn an_unset_environment_variable_expands_to_empty() {
        let template =
            Template::parse("{env:P11K_TEST_UNSET_ENVIRONMENT_VARIABLE}", &[]).expect("template");
        assert_eq!(render(&template, &variables(), &env(b"")), "");
    }

    #[test]
    fn environment_values_come_from_the_snapshot_not_the_process() {
        // PATH is set in the test process. A snapshot with its own PATH must win, so this
        // fails if the renderer still calls `std::env::var_os`.
        let snapshot = env(b"PATH=/snapshot/bin\0P11K_TEST_ENV=from-prompt\0");
        let template = Template::parse("{env:PATH}|{env:P11K_TEST_ENV}", &[]).expect("template");
        assert_eq!(
            render(&template, &variables(), &snapshot),
            "/snapshot/bin|from-prompt"
        );
    }

    #[test]
    fn a_non_utf8_environment_value_is_converted_lossily() {
        let snapshot = env(b"P11K_TEST_ENV=bad\xffvalue\0");
        let template = Template::parse("[{env:P11K_TEST_ENV}]", &[]).expect("template");
        assert_eq!(
            render(&template, &variables(), &snapshot),
            "[bad\u{fffd}value]"
        );
    }
}
