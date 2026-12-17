//! Encode the input row into each shell's prompt syntax.

use anyhow::{Result, bail};

use crate::escape::{BEL, CSI, ESC};
use crate::shell::Shell;

use super::ansi;
use super::item::StyledSpan;

/// How a shell prompt string expresses colour and zero-width sequences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PromptSyntax {
    /// fish and pwsh read ANSI directly.
    Ansi,
    /// zsh prompt escapes: `%F{n}` / `%K{n}` / `%B`, with `%{…%}` for other sequences.
    Zsh,
    /// bash prompt escapes: `\[…\]` around every sequence that takes no columns.
    Bash,
}

impl PromptSyntax {
    pub(crate) fn for_shell(shell: Shell) -> Self {
        match shell {
            Shell::Zsh => Self::Zsh,
            Shell::Bash => Self::Bash,
            Shell::Fish | Shell::Pwsh => Self::Ansi,
        }
    }

    pub(crate) fn rewrite(self, text: &str) -> String {
        if self == Self::Ansi {
            return text.to_owned();
        }
        let mut out = String::with_capacity(text.len() + 16);
        let mut visible_from = 0;
        let mut i = 0;
        while i < text.len() {
            let byte = text.as_bytes()[i];
            if byte != ESC {
                i += text[i..].chars().next().map_or(1, char::len_utf8);
                continue;
            }
            push_text(&mut out, &text[visible_from..i], self);
            let end = escape_end(text, i);
            push_escape(&mut out, &text[i..end], self);
            i = end;
            visible_from = end;
        }
        push_text(&mut out, &text[visible_from..], self);
        out
    }
}

/// Encode the input row's styled spans into the prompt syntax of one shell.
pub(crate) fn encode_input(spans: &[StyledSpan], shell: Shell) -> Result<String> {
    for span in spans {
        if span.text.contains(['\n', '\r']) {
            bail!("the input row contains a line break; the ack is line oriented");
        }
    }
    let ansi = ansi::paint_spans(spans);
    Ok(PromptSyntax::for_shell(shell).rewrite(&ansi))
}

fn escape_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    match bytes.get(start + 1) {
        Some(b'[') => {
            let mut i = start + 2;
            while i < bytes.len() {
                if (0x40..=0x7e).contains(&bytes[i]) {
                    return i + 1;
                }
                i += 1;
            }
            bytes.len()
        }
        Some(b']') => {
            let mut i = start + 2;
            while i < bytes.len() {
                if bytes[i] == BEL {
                    return i + 1;
                }
                if bytes[i] == ESC && bytes.get(i + 1) == Some(&b'\\') {
                    return i + 2;
                }
                i += 1;
            }
            bytes.len()
        }
        Some(_) => (start + 2).min(bytes.len()),
        None => bytes.len(),
    }
}

fn push_text(out: &mut String, text: &str, syntax: PromptSyntax) {
    match syntax {
        PromptSyntax::Ansi => out.push_str(text),
        PromptSyntax::Zsh => out.push_str(&text.replace('%', "%%")),
        PromptSyntax::Bash => out.push_str(&text.replace('\\', "\\\\")),
    }
}

fn push_escape(out: &mut String, sequence: &str, syntax: PromptSyntax) {
    match syntax {
        PromptSyntax::Ansi => out.push_str(sequence),
        PromptSyntax::Zsh => match sgr_params(sequence) {
            Some(params) => out.push_str(&zsh_sgr(&params)),
            None => {
                out.push_str("%{");
                out.push_str(&sequence.replace('%', "%%"));
                out.push_str("%}");
            }
        },
        PromptSyntax::Bash => {
            out.push_str("\\[");
            out.push_str(sequence);
            out.push_str("\\]");
        }
    }
}

fn sgr_params(sequence: &str) -> Option<Vec<&str>> {
    let body = sequence.strip_prefix(CSI)?.strip_suffix('m')?;
    Some(body.split(';').collect())
}

fn zsh_sgr(params: &[&str]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < params.len() {
        match params[i] {
            "" | "0" => {
                out.push_str("%f%k%b");
                i += 1;
            }
            "1" => {
                out.push_str("%B");
                i += 1;
            }
            "38" | "48" => {
                i += zsh_colour(&params[i..], params[i] == "38", &mut out);
            }
            other => {
                out.push_str(&format!("%{{{CSI}{other}m%}}"));
                i += 1;
            }
        }
    }
    out
}

fn zsh_colour(params: &[&str], fg: bool, out: &mut String) -> usize {
    let slot = if fg { 'F' } else { 'K' };
    match (params.get(1), params.get(2)) {
        (Some(&"5"), Some(n)) => {
            out.push_str(&format!("%{slot}{{{n}}}"));
            3
        }
        (Some(&"2"), _) => {
            let hex = match (params.get(2), params.get(3), params.get(4)) {
                (Some(r), Some(g), Some(b)) => rgb_hex(r, g, b),
                _ => None,
            };
            if let Some(hex) = hex {
                out.push_str(&format!("%{slot}{{{hex}}}"));
                5
            } else {
                2
            }
        }
        _ => 2.min(params.len()),
    }
}

fn rgb_hex(r: &str, g: &str, b: &str) -> Option<String> {
    let (r, g, b): (u8, u8, u8) = (r.parse().ok()?, g.parse().ok()?, b.parse().ok()?);
    Some(format!("#{r:02x}{g:02x}{b:02x}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::raw::{BgColor, NoneColor};
    use crate::config::{Color, NamedColor};
    use crate::escape::RESET_SGR;
    use crate::render::presentation::ResolvedStyle;

    fn span(text: &str, fg: Color, bold: bool) -> StyledSpan {
        StyledSpan {
            text: text.to_owned(),
            style: ResolvedStyle {
                fg,
                bg: BgColor::None(NoneColor::None),
                bold,
            },
        }
    }

    #[test]
    fn zsh_uses_prompt_escapes_and_escapes_percent() {
        let spans = [span("50%", Color::Ansi(196), false)];
        assert_eq!(
            encode_input(&spans, Shell::Zsh).unwrap(),
            "%F{196}50%%%f%k%b"
        );
    }

    #[test]
    fn bash_marks_sequences_zero_width_and_escapes_backslash() {
        let spans = [span("a\\b", Color::Named(NamedColor::Green), true)];
        let green = format!("{CSI}38;5;2m");
        let bold = format!("{CSI}1m");
        let expected = format!("\\[{green}\\]\\[{bold}\\]a\\\\b\\[{RESET_SGR}\\]");
        assert_eq!(encode_input(&spans, Shell::Bash).unwrap(), expected);
    }

    #[test]
    fn fish_and_pwsh_keep_ansi() {
        let spans = [span("hi", Color::Rgb(1, 2, 3), false)];
        let expected = format!("{CSI}38;2;1;2;3mhi{RESET_SGR}");
        assert_eq!(encode_input(&spans, Shell::Fish).unwrap(), expected);
        assert_eq!(encode_input(&spans, Shell::Pwsh).unwrap(), expected);
    }

    #[test]
    fn line_breaks_are_rejected() {
        let spans = [span("a\nb", Color::Default, false)];
        assert!(encode_input(&spans, Shell::Fish).is_err());
    }
}
