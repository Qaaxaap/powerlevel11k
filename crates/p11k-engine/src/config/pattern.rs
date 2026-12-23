//! Validation and matching for the simple path glob used by dir classes and VCS workdirs.
//!
//! Matching is done by the maintained `glob` crate (rust-lang/glob, zero dependencies). A thin
//! translator maps the config grammar to `glob` syntax: `~` is expanded to the prompt-time home,
//! a backslash escape becomes an escaped literal, `^` negation becomes `!`, and classes are
//! emitted with the positional characters (`!`, `]`, `-`) in safe slots. Patterns are matched
//! component-wise against the absolute path (so relative patterns and trailing `**` also match
//! the base directory). No pattern matching logic is implemented here.

use std::collections::BTreeSet;

use anyhow::{Result, anyhow, bail};
use glob::{MatchOptions, Pattern};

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
    let invalid = || anyhow!("{}", invalid_pattern(pattern));
    let parts = components(pattern).map_err(|_| invalid())?;
    check_component_layout(&parts).map_err(|_| invalid())?;
    let translated = translate_parts(&parts, None).ok_or_else(invalid)?;
    Pattern::new(&translated).map_err(|_| invalid())?;
    Ok(())
}

fn invalid_pattern(pattern: &str) -> String {
    i18n::t_args("config-pattern-invalid", &[("pattern", pattern)])
}

/// Split a pattern on unescaped `/` outside character classes. A class is consumed with the
/// config grammar: an optional leading `!`/`^` negates, a leading `]` is literal, and a
/// backslash escapes the next member. This is the only scanner; validation and matching share it
/// so they agree on component and class boundaries.
fn components(pattern: &str) -> Result<Vec<String>> {
    let mut components = Vec::new();
    let mut current = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\\' => {
                let Some(next) = chars.next() else {
                    bail!("{}", invalid_pattern(pattern));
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
                        bail!("{}", invalid_pattern(pattern));
                    };
                    current.push(next);
                    match next {
                        '\\' => {
                            let Some(escaped) = chars.next() else {
                                bail!("{}", invalid_pattern(pattern));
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

fn check_component_layout(parts: &[String]) -> Result<()> {
    for (index, component) in parts.iter().enumerate() {
        if component.is_empty() && index != 0 {
            bail!("empty path component");
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Recursive,
    Glob(String),
}

fn join_parts(parts: &[Part]) -> String {
    parts
        .iter()
        .map(|part| match part {
            Part::Recursive => "**",
            Part::Glob(glob) => glob,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Translate parsed pattern components to `glob` syntax. `home` is expanded only in the leading
/// `~` component and only when it is known; `~user` stays literal.
fn translate_parts(parts: &[String], home: Option<&str>) -> Option<String> {
    let mut out = Vec::with_capacity(parts.len());
    for (index, part) in parts.iter().enumerate() {
        if index == 0
            && part == "~"
            && let Some(home) = home
        {
            for component in home.split('/').filter(|component| !component.is_empty()) {
                out.push(Part::Glob(Pattern::escape(component)));
            }
            continue;
        }
        if part == "**" {
            out.push(Part::Recursive);
        } else {
            out.push(Part::Glob(translate_component(part)?));
        }
    }
    Some(join_parts(&out))
}

/// Match an absolute path against a validated whole-path glob.
///
/// A leading `~` component expands to `home` when it is known; `**` matches zero or more path
/// components, `*` and `?` stay inside one component, and `[...]` classes and backslash escapes
/// follow [`validate`]. Matching is anchored on components: relative patterns align with absolute
/// paths, and a trailing `**` also matches its base directory.
pub fn matches(pattern: &str, path: &str, home: Option<&str>) -> bool {
    if pattern.is_empty() {
        return false;
    }
    if pattern == "/" {
        return path == "/";
    }
    let Ok(raw_parts) = components(pattern) else {
        return false;
    };
    if check_component_layout(&raw_parts).is_err() {
        return false;
    }
    let expand_home = pattern == "~" || pattern.starts_with("~/");
    let parts: Vec<String> = raw_parts
        .into_iter()
        .filter(|component| !component.is_empty())
        .collect();
    let mut out = Vec::with_capacity(parts.len());
    for (index, part) in parts.iter().enumerate() {
        if expand_home
            && index == 0
            && part == "~"
            && let Some(home) = home
        {
            for component in home.split('/').filter(|component| !component.is_empty()) {
                out.push(Part::Glob(Pattern::escape(component)));
            }
            continue;
        }
        if part == "**" {
            out.push(Part::Recursive);
        } else {
            let Some(translated) = translate_component(part) else {
                return false;
            };
            out.push(Part::Glob(translated));
        }
    }
    let path_parts: Vec<&str> = path
        .split('/')
        .filter(|component| !component.is_empty())
        .collect();
    if path_parts.is_empty() {
        return out.is_empty() || out.iter().all(|part| matches!(part, Part::Recursive));
    }
    let target = path_parts.join("/");
    let options = MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: false,
    };
    let mut query_parts = out.clone();
    loop {
        let query = join_parts(&query_parts);
        if let Ok(glob) = Pattern::new(&query)
            && glob.matches_with(&target, options)
        {
            return true;
        }
        if matches!(query_parts.last(), Some(Part::Recursive)) {
            query_parts.pop();
        } else {
            return false;
        }
    }
}

/// Translate one component (never `**`) to `glob` syntax.
fn translate_component(component: &str) -> Option<String> {
    let chars: Vec<char> = component.chars().collect();
    let mut out = String::with_capacity(component.len());
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '\\' => {
                let escaped = *chars.get(index + 1)?;
                index += 2;
                out.push_str(&escape_glob_literal(escaped));
            }
            '[' => {
                let (spec, next) = parse_class(&chars, index + 1)?;
                out.push_str(&translate_class(spec)?);
                index = next;
            }
            '*' | '?' => {
                out.push(chars[index]);
                index += 1;
            }
            other => {
                out.push(other);
                index += 1;
            }
        }
    }
    Some(out)
}

/// A literal character outside a character class. `glob` has no backslash escape, so its
/// metacharacters become one-character classes.
fn escape_glob_literal(character: char) -> String {
    match character {
        '?' => "[?]".to_owned(),
        '*' => "[*]".to_owned(),
        '[' => "[[]".to_owned(),
        ']' => "[]]".to_owned(),
        '\\' => "[\\]".to_owned(),
        '/' => "[/]".to_owned(),
        other => other.to_string(),
    }
}

#[derive(Debug)]
struct ClassSpec {
    negated: bool,
    /// `(start, end)` pairs; a literal is `(character, character)`.
    ranges: Vec<(char, char)>,
}

/// Parse the config class grammar starting after `[`.
fn parse_class(chars: &[char], mut index: usize) -> Option<(ClassSpec, usize)> {
    let negated = matches!(chars.get(index), Some('!' | '^'));
    if negated {
        index += 1;
    }
    let mut ranges = Vec::new();
    let mut first = true;
    while index < chars.len() {
        let character = chars[index];
        if character == ']' && !first {
            return Some((ClassSpec { negated, ranges }, index + 1));
        }
        first = false;
        let start = if character == '\\' {
            index += 1;
            *chars.get(index)?
        } else {
            character
        };
        index += 1;
        if chars.get(index) == Some(&'-') && chars.get(index + 1).is_some_and(|next| *next != ']') {
            index += 1;
            let end = if chars.get(index) == Some(&'\\') {
                index += 1;
                *chars.get(index)?
            } else {
                *chars.get(index)?
            };
            index += 1;
            if end < start {
                return None;
            }
            ranges.push((start, end));
        } else {
            ranges.push((start, start));
        }
    }
    None
}

/// Emit one config class in `glob` class syntax. Ranges are split around the positional
/// characters `!`, `]` and `-` into safe ranges plus literals; `]` is emitted first, `-` last,
/// and a literal `!` is kept out of the first position (or emitted outside the class when it is
/// the only member).
fn translate_class(spec: ClassSpec) -> Option<String> {
    let mut literals = BTreeSet::new();
    let mut ranges = Vec::new();
    for (start, end) in spec.ranges {
        split_range(start, end, &mut literals, &mut ranges);
    }
    ranges.sort_unstable();
    ranges.dedup();
    let mut body = String::new();
    if literals.remove(&']') {
        // A leading `]` is a literal class member in glob and in the config grammar.
        body.push(']');
    }
    for (start, end) in ranges {
        body.push(start);
        if start != end {
            body.push('-');
            body.push(end);
        }
    }
    let bang = literals.remove(&'!');
    let hyphen = literals.remove(&'-');
    let mut rest: Vec<char> = literals.into_iter().collect();
    rest.sort_unstable();
    if !rest.is_empty() {
        body.extend(rest);
    }
    if spec.negated {
        if body.is_empty() {
            // `glob` rejects an empty negated class and `[!!]`. Excluding `/` (never present in
            // a path component) alongside the remaining literals is equivalent on components.
            let mut members = String::new();
            if hyphen {
                members.push('-');
            }
            members.push('/');
            if bang {
                members.push('!');
            }
            return Some(format!("[!{members}]"));
        }
        if bang {
            body.push('!');
        }
        if hyphen {
            body.push('-');
        }
        return Some(format!("[!{body}]"));
    }
    if body.is_empty() {
        return match (bang, hyphen) {
            (true, true) => Some("[-!]".to_owned()),
            (true, false) => Some("!".to_owned()),
            (false, true) => Some("[-]".to_owned()),
            (false, false) => None,
        };
    }
    if bang {
        body.push('!');
    }
    if hyphen {
        body.push('-');
    }
    Some(format!("[{body}]"))
}

/// Split a range around the positional characters in `glob` classes. Extracted characters join
/// the literal set; the remaining ranges have safe endpoints.
fn split_range(
    start: char,
    end: char,
    literals: &mut BTreeSet<char>,
    ranges: &mut Vec<(char, char)>,
) {
    let mut segments = vec![(start as u32, end as u32)];
    for special in ['!' as u32, ']' as u32, '-' as u32] {
        let mut next = Vec::new();
        for (low, high) in segments {
            if special < low || special > high {
                next.push((low, high));
            } else {
                if low < special {
                    next.push((low, special - 1));
                }
                next.push((special, special));
                if special < high {
                    next.push((special + 1, high));
                }
            }
        }
        segments = next;
    }
    for (low, high) in segments {
        let low = char::from_u32(low).expect("class range scalar");
        let high = char::from_u32(high).expect("class range scalar");
        if low == high {
            literals.insert(low);
        } else {
            ranges.push((low, high));
        }
    }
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
        // Negated classes containing `!` and/or `-` must exclude both; `/` is never a component
        // character, so it is used as a filler member for glob's non-empty negated class.
        assert!(!matches("a/[!-!]/b", "a/-/b", home));
        assert!(!matches("a/[!-!]/b", "a/!/b", home));
        assert!(matches("a/[!-!]/b", "a/x/b", home));
        assert!(!matches("a/[!!-]/b", "a/!/b", home));
        assert!(!matches("a/[!!-]/b", "a/-/b", home));
        assert!(matches("a/[!!-]/b", "a/x/b", home));
        assert!(!matches("a/[!-]/b", "a/-/b", home));
        assert!(matches("a/[!-]/b", "a/!/b", home));
        // `~` expands only at the very start of the pattern, not after a leading slash.
        assert!(!matches("/~", "/home/u", home));
        assert!(matches("/~", "/~", home));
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
