//! Validation for the simple path glob used by dir classes.

use anyhow::{Result, bail};

use crate::i18n;

/// Validate a whole-path glob.
///
/// `*` and `?` stay inside one component, `**` must be a complete component, and `[...]`
/// supports ranges, a leading `!`/`^` negation and backslash escapes. Other characters,
/// including `~`, `{`, `(`, `)` and `|`, are literals. Expansion belongs to matching.
pub fn validate(pattern: &str) -> Result<()> {
    if pattern.is_empty() {
        bail!("{}", i18n::t("config-pattern-empty"));
    }
    if pattern == "/" {
        return Ok(());
    }

    for (index, component) in components(pattern)?.iter().enumerate() {
        if component.is_empty() {
            if index != 0 {
                bail!("{}", invalid(pattern));
            }
            continue;
        }
        validate_component(component).map_err(|_| anyhow::anyhow!(invalid(pattern)))?;
    }
    Ok(())
}

fn components(pattern: &str) -> Result<Vec<String>> {
    let mut components = Vec::new();
    let mut current = String::new();
    let mut chars = pattern.chars().peekable();
    let mut in_class = false;
    let mut class_content = false;
    while let Some(character) = chars.next() {
        match character {
            '\\' => {
                let Some(next) = chars.next() else {
                    bail!("{}", invalid(pattern));
                };
                current.push('\\');
                current.push(next);
                if in_class {
                    class_content = true;
                }
            }
            '[' => {
                in_class = true;
                class_content = false;
                current.push(character);
            }
            ']' if in_class && !class_content => {
                class_content = true;
                current.push(character);
            }
            ']' if in_class => {
                in_class = false;
                current.push(character);
            }
            '/' if !in_class => components.push(std::mem::take(&mut current)),
            other => {
                if in_class {
                    class_content = true;
                }
                current.push(other);
            }
        }
    }
    components.push(current);
    Ok(components)
}

fn validate_component(component: &str) -> Result<()> {
    if component == "**" {
        return Ok(());
    }

    let mut chars = component.chars().peekable();
    let mut stars = 0;
    while let Some(character) = chars.next() {
        match character {
            '*' => {
                stars += 1;
                if stars > 1 {
                    bail!("two stars must form a whole component");
                }
            }
            '?' => stars = 0,
            '\\' => {
                stars = 0;
                if chars.next().is_none() {
                    bail!("invalid escape");
                }
            }
            '[' => {
                stars = 0;
                validate_class(&mut chars)?;
            }
            other => {
                stars = 0;
                // Other characters are literals in this glob.
                let _ = other;
            }
        }
    }
    Ok(())
}

fn validate_class(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<()> {
    let mut body: Vec<(char, bool)> = Vec::new();
    let mut first = true;
    let mut negated = false;
    let mut closed = false;
    while let Some(character) = chars.next() {
        if first && (character == '!' || character == '^') {
            negated = true;
            first = false;
            continue;
        }
        first = false;
        if character == ']' && !body.is_empty() {
            closed = true;
            break;
        }
        if character == '\\' {
            let Some(escaped) = chars.next() else {
                bail!("invalid escape");
            };
            body.push((escaped, true));
        } else {
            body.push((character, false));
        }
    }
    if !closed || (body.is_empty() && !negated) || (negated && body.is_empty()) {
        bail!("invalid class");
    }
    validate_ranges(&body)?;
    Ok(())
}

fn validate_ranges(body: &[(char, bool)]) -> Result<()> {
    let mut index = 0;
    while index + 2 < body.len() {
        if body[index + 1] == ('-', false) {
            if body[index + 2].0 < body[index].0 {
                bail!("reversed range");
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    Ok(())
}

fn invalid(pattern: &str) -> String {
    i18n::t_args("config-pattern-invalid", &[("pattern", pattern)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_documented_forms() {
        for pattern in [
            "~/work/**",
            "a/**/b",
            "a/*/b",
            "a/?/b",
            "a/[!x]/b",
            "a/[^x]/b",
            "a/[a-z]/b",
            "**",
            "/",
            "/etc/**",
            "a[/]b",
            "[]a]",
            "a\\{b",
            "a\\(b\\)",
            "a\\|b",
            "a\\**b",
            "{a,b}",
            "a|b",
            "[z\\-a]",
            "[]/]",
        ] {
            validate(pattern).unwrap_or_else(|error| panic!("{pattern}: {error}"));
        }
    }

    #[test]
    fn rejects_malformed_double_stars_and_paths() {
        for pattern in [
            "a**b", "***", "**a", "a**", "a/**b", "a/b**/c", "a/**/", "a//b", "a/", "//",
        ] {
            assert!(validate(pattern).is_err(), "{pattern} must be rejected");
        }
    }

    #[test]
    fn rejects_bad_classes_and_escapes() {
        for pattern in ["[", "[]", "[!]", "[z-a]", "[я-а]", "a\\"] {
            assert!(validate(pattern).is_err(), "{pattern} must be rejected");
        }
    }
}
