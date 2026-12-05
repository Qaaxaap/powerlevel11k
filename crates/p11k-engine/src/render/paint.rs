//! Painting one rendered row above the cursor.

use std::io::Write;

use unicode_width::UnicodeWidthChar;

/// Paint one row above the cursor, then restore the cursor to the prompt.
pub fn paint(stdout: &mut impl Write, text: &str, cols: u16) -> std::io::Result<()> {
    let text = sanitize(text);
    let text = truncate(&text, cols.saturating_sub(1) as usize);
    write!(stdout, "\x1b7\x1b[1A\x1b[2K{text}\x1b8")
}

fn sanitize(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() {
                '?'
            } else {
                character
            }
        })
        .collect()
}

fn truncate(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut width = 0;
    for ch in text.chars() {
        let cell = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + cell > max {
            break;
        }
        out.push(ch);
        width += cell;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_to_the_terminal_width() {
        assert_eq!(truncate("abcdef", 3), "abc");
        assert_eq!(truncate("a界b", 3), "a界");
        assert_eq!(truncate("abc", 0), "");
    }

    #[test]
    fn replaces_all_control_characters() {
        assert_eq!(sanitize("a\nb\r\tc\x07d\x1b"), "a?b??c?d?");
    }
}
