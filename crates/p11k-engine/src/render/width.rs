//! Display widths shared by layout and painting.
//!
//! The renderer measures text with `UnicodeWidthStr` so the whole text is considered when a
//! combining mark or a joined emoji spans several code points. Truncation uses the same measure
//! and only cuts at a grapheme-cluster boundary.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(crate) fn display_width(text: &str) -> usize {
    text.width()
}

/// Replace control characters before feeding text into widths, paints or prompt strings.
///
/// A newline in a directory name or frame piece would otherwise move the cursor, change the
/// reserved row count, or shift the line-oriented ack fields.
pub(crate) fn sanitize_text(text: &str) -> String {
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

pub(crate) fn truncate(text: &str, max_columns: usize) -> String {
    if max_columns == 0 {
        return String::new();
    }
    if display_width(text) <= max_columns {
        return text.to_owned();
    }
    if text.is_ascii() && text.bytes().all(|byte| (0x20..0x7f).contains(&byte)) {
        return text[..max_columns.min(text.len())].to_owned();
    }

    let mut end = 0;
    for (start, grapheme) in text.grapheme_indices(true) {
        let next = start + grapheme.len();
        if display_width(&text[..next]) > max_columns {
            break;
        }
        end = next;
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::escape::ESC;

    #[test]
    fn measures_wide_and_combining_text() {
        assert_eq!(display_width("a界b"), 4);
        assert_eq!(display_width("e\u{301}"), 1);
        assert_eq!(display_width("👩‍💻"), 2);
    }

    #[test]
    fn truncates_without_splitting_a_code_point() {
        assert_eq!(truncate("abcdef", 3), "abc");
        assert_eq!(truncate("a界b", 3), "a界");
        assert_eq!(truncate("a界b", 2), "a");
        assert_eq!(truncate("abc", 0), "");
    }

    #[test]
    fn truncates_at_grapheme_boundaries() {
        let flag = "🇵🇸";
        assert_eq!(truncate(flag, 1), "");
        assert_eq!(truncate(flag, 2), flag);

        let family = "👨‍👩‍👧‍👦";
        assert_eq!(truncate(family, 1), "");
        assert_eq!(truncate(family, 2), family);
        assert_eq!(truncate(&format!("a{family}b"), 2), "a");

        let mixed = "🇵🇸\u{200D}🕊\u{FE0F}\u{200D}🇮🇱";
        assert_eq!(truncate(mixed, 1), "");
        assert_eq!(truncate(mixed, 2), mixed);
    }

    #[test]
    fn control_characters_become_question_marks() {
        assert_eq!(
            sanitize_text(&format!("a\nb\tc{}d", char::from(ESC))),
            "a?b?c?d"
        );
    }
}
