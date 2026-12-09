//! Render a parsed template with the variables supplied by a segment.

use std::collections::BTreeMap;

use crate::config::template::{Template, Token};

/// Substitute `{name}` from the segment variables, `{env:VAR}` from the engine-start
/// environment and literal text as written. A declared variable without a value
/// expands to an empty string.
pub(crate) fn render(template: &Template, variables: &BTreeMap<&'static str, String>) -> String {
    let mut out = String::new();
    for token in template.tokens() {
        match token {
            Token::Literal(value) => out.push_str(value),
            Token::Environment(name) => {
                // `{env:VAR}` reads the engine-start environment, inherited from
                // the shell that started the engine. Prompt-time shell env needs
                // the announce channel.
                if let Some(value) = std::env::var_os(name) {
                    out.push_str(&value.to_string_lossy());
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

    #[test]
    fn substitutes_variables_and_literals() {
        let template = Template::parse("x {name} {{}}", &["name"]).expect("template");
        assert_eq!(render(&template, &variables()), "x p11k {}");
    }

    #[test]
    fn a_missing_variable_expands_to_empty() {
        let template = Template::parse("[{other}]", &["other"]).expect("template");
        assert_eq!(render(&template, &variables()), "[]");
    }

    #[test]
    fn an_unset_environment_variable_expands_to_empty() {
        let template =
            Template::parse("{env:P11K_TEST_UNSET_ENVIRONMENT_VARIABLE}", &[]).expect("template");
        assert_eq!(render(&template, &variables()), "");
    }
}
