//! Host terminal capability checks and the degraded-terminal warning.

use termini::{StringCapability, TermInfo};

use crate::i18n;

/// The engine paints the header with ANSI cursor addressing for every shell. A terminal without
/// a usable terminfo entry or cursor-addressing capability may paint the prompt in the wrong
/// place. The shell still starts; this is a warning, not a reason to exit.
pub(crate) fn warn_on_degraded_terminal() {
    let term = std::env::var("TERM").ok();
    let usable = term.as_deref().is_some_and(terminal_is_usable);
    if !usable {
        let name = sanitize_terminal_name(term.as_deref());
        eprintln!(
            "p11k: {}",
            i18n::t_args("engine-terminal-degraded", &[("term", &name)])
        );
    }
}

/// Strip ANSI sequences and keep only printable ASCII from the terminal name, so a hostile or
/// broken `TERM` cannot inject terminal state or distort the warning. Newlines are reduced to the
/// first line and long names are shortened.
fn sanitize_terminal_name(term: Option<&str>) -> String {
    const MAX_NAME: usize = 64;
    let name = term.filter(|value| !value.is_empty()).unwrap_or("unset");
    let stripped = strip_ansi_escapes::strip_str(name);
    let first = stripped.lines().next().unwrap_or("unset");
    let mut printable = first
        .chars()
        .filter(|character| character.is_ascii_graphic());
    let mut cleaned: String = printable.by_ref().take(MAX_NAME).collect();
    if printable.next().is_some() {
        cleaned.push('…');
    }
    if cleaned.is_empty() {
        "unset".to_owned()
    } else {
        cleaned
    }
}

fn terminal_is_usable(term: &str) -> bool {
    if term.is_empty() || term.eq_ignore_ascii_case("dumb") {
        return false;
    }
    TermInfo::from_name(term).is_ok_and(|info| {
        info.raw_string_cap(StringCapability::CursorAddress)
            .is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dumb_is_not_usable() {
        assert!(!terminal_is_usable("dumb"));
    }

    #[test]
    fn a_missing_entry_is_not_usable() {
        assert!(!terminal_is_usable("p11k-no-such-terminal"));
    }

    #[test]
    fn terminal_names_are_sanitized() {
        assert_eq!(sanitize_terminal_name(Some("xterm\n\nextra")), "xterm");
        assert_eq!(sanitize_terminal_name(Some("xterm\u{7}")), "xterm");
        use crate::escape::CSI;
        let styled = format!("{CSI}31mxterm");
        assert_eq!(sanitize_terminal_name(Some(styled.as_str())), "xterm");
        let styled = format!("{CSI}31m");
        assert_eq!(sanitize_terminal_name(Some(styled.as_str())), "unset");
        assert_eq!(sanitize_terminal_name(Some("xterm\u{202e}")), "xterm");
        assert_eq!(sanitize_terminal_name(Some("")), "unset");
        assert_eq!(sanitize_terminal_name(None), "unset");
        let long = "x".repeat(1000);
        let shortened = sanitize_terminal_name(Some(&long));
        assert_eq!(shortened.chars().count(), 65);
        assert!(shortened.ends_with('…'));
    }
}
