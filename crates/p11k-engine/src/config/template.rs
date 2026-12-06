//! The small `{name}` / `{env:VAR}` template language.

use anyhow::{Result, bail};

use crate::i18n;

/// One parsed template component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Literal(String),
    Variable(String),
    Environment(String),
}

/// A parsed template. Rendering belongs to the prompt layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    tokens: Vec<Token>,
}

impl Template {
    pub fn parse(source: &str, variables: &[&str]) -> Result<Self> {
        let mut tokens = Vec::new();
        let mut literal = String::new();
        let mut chars = source.char_indices().peekable();

        while let Some((_, character)) = chars.next() {
            match character {
                '{' => {
                    if chars.peek().is_some_and(|(_, next)| *next == '{') {
                        chars.next();
                        literal.push('{');
                        continue;
                    }
                    if !literal.is_empty() {
                        tokens.push(Token::Literal(std::mem::take(&mut literal)));
                    }
                    let mut placeholder = String::new();
                    let mut closed = false;
                    for (_, next) in chars.by_ref() {
                        if next == '}' {
                            closed = true;
                            break;
                        }
                        placeholder.push(next);
                    }
                    if !closed {
                        bail!("{}", i18n::t("config-template-brace"));
                    }
                    tokens.push(parse_placeholder(&placeholder, variables)?);
                }
                '}' => {
                    if chars.peek().is_some_and(|(_, next)| *next == '}') {
                        chars.next();
                        literal.push('}');
                    } else {
                        bail!("{}", i18n::t("config-template-brace"));
                    }
                }
                other => literal.push(other),
            }
        }
        if !literal.is_empty() {
            tokens.push(Token::Literal(literal));
        }
        Ok(Self { tokens })
    }

    pub fn tokens(&self) -> &[Token] {
        &self.tokens
    }
}

fn parse_placeholder(placeholder: &str, variables: &[&str]) -> Result<Token> {
    if let Some(name) = placeholder.strip_prefix("env:") {
        if !is_environment_name(name) {
            bail!("{}", i18n::t_args("config-template-env", &[("name", name)]));
        }
        return Ok(Token::Environment(name.to_owned()));
    }
    if !is_variable_name(placeholder) {
        bail!(
            "{}",
            i18n::t_args("config-template-name", &[("name", placeholder)])
        );
    }
    if !variables.contains(&placeholder) {
        bail!(
            "{}",
            i18n::t_args("config-template-variable", &[("name", placeholder)])
        );
    }
    Ok(Token::Variable(placeholder.to_owned()))
}

fn is_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
        })
}

fn is_environment_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_literals_variables_and_environment() {
        let template = Template::parse("x {name} $HOME={env:HOME} {{}}", &["name"]).expect("parse");
        assert_eq!(
            template.tokens(),
            &[
                Token::Literal("x ".into()),
                Token::Variable("name".into()),
                Token::Literal(" $HOME=".into()),
                Token::Environment("HOME".into()),
                Token::Literal(" {}".into()),
            ]
        );
    }

    #[test]
    fn parses_nested_braces() {
        let template = Template::parse("{{{name}}}", &["name"]).expect("parse");
        assert_eq!(
            template.tokens(),
            &[
                Token::Literal("{".into()),
                Token::Variable("name".into()),
                Token::Literal("}".into()),
            ]
        );
    }

    #[test]
    fn rejects_unmatched_braces() {
        assert!(Template::parse("{name", &["name"]).is_err());
        assert!(Template::parse("name}", &["name"]).is_err());
        assert!(Template::parse("{{}", &["name"]).is_err());
    }

    #[test]
    fn rejects_unknown_and_malformed_names() {
        assert!(Template::parse("{other}", &["name"]).is_err());
        assert!(Template::parse("{}", &[]).is_err());
        assert!(Template::parse("{Env:HOME}", &[]).is_err());
        assert!(Template::parse("{env:}", &[]).is_err());
    }
}
