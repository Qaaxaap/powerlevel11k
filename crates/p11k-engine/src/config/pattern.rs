//! Validation and matching for the simple path glob used by dir classes and VCS workdirs.
//!
//! This deliberately is not `globset`/`glob`: the config grammar is part of p10k compatibility
//! (compile-time `validate` rejects malformed patterns before the shell starts), `~` expands to
//! the prompt-time home, `**` is only valid as a whole component, and `{`, `}`, `|` are literals
//! rather than brace alternation. A globset wrapper would need to keep this validator, escape
//! literal braces and translate classes, so the small DP matcher shares the validator's exact
//! grammar and is covered by the tests below. The scanner itself is read-only and never runs
//! user-supplied shell globs.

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

/// Split a pattern on unescaped `/` outside character classes. A class is consumed with the
/// same rules as `validate_class`: an optional leading `!`/`^` negates, a leading `]` is literal,
/// and a backslash escapes the next member. This is the single scanner shared by validation and
/// matching so both agree on where components and classes end.
fn components(pattern: &str) -> Result<Vec<String>> {
    let mut components = Vec::new();
    let mut current = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\\' => {
                let Some(next) = chars.next() else {
                    bail!("{}", invalid(pattern));
                };
                current.push('\\');
                current.push(next);
            }
            '[' => {
                current.push('[');
                if matches!(chars.peek(), Some('!' | '^')) {
                    current.push(chars.next().expect("peeked character"));
                }
                let mut body = 0usize;
                loop {
                    let Some(next) = chars.next() else {
                        bail!("{}", invalid(pattern));
                    };
                    current.push(next);
                    match next {
                        '\\' => {
                            let Some(escaped) = chars.next() else {
                                bail!("{}", invalid(pattern));
                            };
                            current.push(escaped);
                            body += 1;
                        }
                        ']' if body > 0 => break,
                        _ => body += 1,
                    }
                }
            }
            '/' => components.push(std::mem::take(&mut current)),
            other => current.push(other),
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

/// Match an absolute path against a validated whole-path glob.
///
/// A leading `~` component expands to `home` when it is known; `**` matches zero or
/// more path components, `*` and `?` stay inside one component, and `[...]` classes and
/// backslash escapes follow [`validate`]. Matching is anchored: the whole path must match.
/// Relative patterns are matched component-by-component against the absolute path, so `**`
/// still matches every path.
pub fn matches(pattern: &str, path: &str, home: Option<&str>) -> bool {
    if pattern == "/" {
        // `/` is the root itself.
        return path == "/";
    }
    let mut pattern_components: Vec<String> = Vec::new();
    let mut rest = pattern;
    let expanded_home = pattern == "~" || pattern.starts_with("~/");
    if expanded_home {
        let Some(home) = home else {
            // Without a home directory `~` is an ordinary literal path prefix.
            return match_components(pattern, path);
        };
        pattern_components.extend(path_components(home));
        rest = pattern.strip_prefix('~').unwrap_or("");
    }
    let Ok(rest_components) = components(rest) else {
        return false;
    };
    let rest_components: Vec<String> = rest_components
        .into_iter()
        .filter(|component| !component.is_empty())
        .collect();
    if rest_components.is_empty() && expanded_home && rest.is_empty() {
        return pattern_components == path_components(path);
    }
    pattern_components.extend(rest_components);
    match_components_with(&pattern_components, &path_components(path))
}

fn path_components(path: &str) -> Vec<String> {
    path.split('/')
        .filter(|component| !component.is_empty())
        .map(str::to_owned)
        .collect()
}

fn match_components(pattern: &str, path: &str) -> bool {
    let Ok(pattern_components) = components(pattern) else {
        return false;
    };
    let pattern_components: Vec<String> = pattern_components
        .into_iter()
        .filter(|component| !component.is_empty())
        .collect();
    match_components_with(&pattern_components, &path_components(path))
}

fn match_components_with(pattern: &[String], path: &[String]) -> bool {
    // Dynamic programming over components: `**` matches zero or more components.
    let (mut previous, mut current) = (vec![false; path.len() + 1], vec![false; path.len() + 1]);
    previous[0] = true;
    for component in pattern {
        current.fill(false);
        if component == "**" {
            let mut reachable = false;
            for index in 0..=path.len() {
                reachable |= previous[index];
                current[index] = reachable;
            }
        } else {
            for index in 1..=path.len() {
                if previous[index - 1] && match_component(component, &path[index - 1]) {
                    current[index] = true;
                }
            }
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[path.len()]
}

fn match_component(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let mut states = vec![false; text.len() + 1];
    states[0] = true;
    let mut index = 0;
    while index < pattern.len() {
        let character = pattern[index];
        let mut next = vec![false; text.len() + 1];
        match character {
            '*' => {
                let mut reachable = false;
                for position in 0..=text.len() {
                    reachable |= states[position];
                    next[position] = reachable;
                }
                index += 1;
            }
            '?' => {
                for position in 0..text.len() {
                    if states[position] {
                        next[position + 1] = true;
                    }
                }
                index += 1;
            }
            '[' => {
                let (class, end) = parse_class(&pattern, index + 1);
                for position in 0..text.len() {
                    if states[position] && class_matches(&class, text[position]) {
                        next[position + 1] = true;
                    }
                }
                index = end;
            }
            '\\' => {
                index += 1;
                let literal = pattern.get(index).copied().unwrap_or('\\');
                for position in 0..text.len() {
                    if states[position] && text[position] == literal {
                        next[position + 1] = true;
                    }
                }
                index += 1;
            }
            literal => {
                for position in 0..text.len() {
                    if states[position] && text[position] == literal {
                        next[position + 1] = true;
                    }
                }
                index += 1;
            }
        }
        states = next;
    }
    states[text.len()]
}

struct CharClass {
    negated: bool,
    ranges: Vec<(char, char)>,
}

fn parse_class(pattern: &[char], start: usize) -> (CharClass, usize) {
    let mut index = start;
    let negated = matches!(pattern.get(index), Some('!') | Some('^'));
    if negated {
        index += 1;
    }
    let mut ranges = Vec::new();
    // A leading `]` is a literal member of the class.
    let mut first = true;
    while let Some(&character) = pattern.get(index) {
        if character == ']' && !first {
            return (CharClass { negated, ranges }, index + 1);
        }
        first = false;
        let start_char = if character == '\\' {
            index += 1;
            pattern.get(index).copied().unwrap_or('\\')
        } else {
            character
        };
        index += 1;
        if pattern.get(index) == Some(&'-')
            && pattern.get(index + 1).is_some_and(|next| *next != ']')
        {
            index += 1;
            let end_char = if pattern[index] == '\\' {
                index += 1;
                pattern.get(index).copied().unwrap_or('\\')
            } else {
                pattern[index]
            };
            index += 1;
            ranges.push((start_char, end_char));
        } else {
            ranges.push((start_char, start_char));
        }
    }
    (CharClass { negated, ranges }, pattern.len())
}

fn class_matches(class: &CharClass, character: char) -> bool {
    let inside = class
        .ranges
        .iter()
        .any(|(start, end)| *start <= character && character <= *end);
    inside != class.negated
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
    #[test]
    fn matches_whole_paths_with_stars_and_classes() {
        let home = Some("/home/u");
        assert!(matches("~/work/**", "/home/u/work", home));
        assert!(matches("~/work/**", "/home/u/work/project/src", home));
        assert!(!matches("~/work/**", "/home/u/work2/project", home));
        assert!(matches("~", "/home/u", home));
        assert!(!matches("~", "/home/u/work", home));
        assert!(matches("**", "/any/where", home));
        assert!(matches("/", "/", home));
        assert!(!matches("/", "/tmp", home));
        assert!(matches("/etc/**", "/etc", home));
        assert!(matches("/etc/**", "/etc/hosts", home));
        assert!(!matches("/etc/**", "/etcetera", home));
        assert!(matches("a/**/b", "a/b", home));
        assert!(matches("a/**/b", "a/x/y/b", home));
        assert!(!matches("a/**/b", "a/x/y/c", home));
        assert!(matches("a/*/b", "a/x/b", home));
        assert!(!matches("a/*/b", "a/x/y/b", home));
        assert!(matches("a/?/b", "a/x/b", home));
        assert!(!matches("a/?/b", "a/xy/b", home));
        assert!(matches("a/[!x]/b", "a/y/b", home));
        assert!(!matches("a/[!x]/b", "a/x/b", home));
        assert!(matches("a/[a-z]/b", "a/m/b", home));
        assert!(!matches("a/[a-z]/b", "a/M/b", home));
        assert!(matches("a/\\*/b", "a/*/b", home));
        assert!(!matches("a/\\*/b", "a/x/b", home));
        // Braces, parentheses and pipes stay literal.
        assert!(matches("a/{b,c}", "a/{b,c}", home));
        assert!(!matches("a/{b,c}", "a/b", home));
        assert!(matches("a|b", "a|b", home));
        assert!(matches("literal~", "literal~", home));
        // A missing home leaves `~` literal.
        assert!(!matches("~/x", "/home/u/x", None));
        assert!(matches("~/x", "~/x", None));
    }
    #[test]
    fn class_and_escape_scanners_agree_with_the_documented_grammar() {
        let home = Some("/home/u");
        // A character class is one component even when it contains `/`, and `[]/]` matches `]`.
        assert!(matches("[!/]", "a", home));
        assert!(matches("[]/]", "]", home));
        assert!(matches("a/[!/]/b", "a/x/b", home));
        assert!(matches("a/[]/]/b", "a/]/b", home));
        assert!(!matches("a/[/]/b", "a/x/b", home));
        // A backslash-escaped slash stays in the component and cannot match a path separator.
        assert!(!matches("a\\/b", "/a\\/b", home));
        assert!(!matches("a\\/b", "a/b", home));
        // A literal `[` in a class and a component starting with a negated class.
        assert!(matches("a/[[]/b", "a/[/b", home));
        assert!(matches("a/[!]/a]/b", "a/x/b", home));
        // The old scanner rejected these valid classes or accepted an empty path component.
        assert!(validate("[[]/**").is_ok());
        assert!(validate("[!]/a]").is_ok());
        assert!(validate("*[]/\\./[]//{?").is_err());
        // Leading `]` and `!`/`^` class body rules.
        assert!(matches("a/[]a]/b", "a/]/b", home));
        assert!(matches("a/[!]]/b", "a/q/b", home));
        assert!(!matches("a/[!]]/b", "a/]/b", home));
    }

    #[test]
    fn star_components_and_home_expansion_keep_their_boundaries() {
        let home = Some("/home/u");
        assert!(matches("a/**", "a", home));
        assert!(matches("a/**/b", "a/b", home));
        assert!(matches("a/**/b", "a/x/y/b", home));
        assert!(!matches("a/**/b", "a/x/y/c", home));
        // `**` is only valid as a whole component; `~` only expands as the first component.
        assert!(validate("a**b").is_err());
        assert!(matches("~", "/home/u", home));
        assert!(matches("~user/x", "~user/x", home));
        assert!(!matches("~user/x", "/home/user/x", home));
        assert!(matches("a\\{b", "a{b", home));
        assert!(matches("a/{b,c}", "a/{b,c}", home));
        assert!(!matches("a/{b,c}", "a/b", home));
        // A slash-containing class never matches a path separator.
        assert!(!matches("a/[!/]/b", "a//b", home));
    }
}
