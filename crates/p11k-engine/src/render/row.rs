//! Assemble visible segment blocks into one styled row.

use crate::config::Color;
use crate::config::raw::{BgColor, NoneColor, SeparatorFile, SeparatorSide};

use super::item::{Block, StyledSpan};
use super::presentation::ResolvedStyle;
use super::width::sanitize_text;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StyledRow {
    pub(crate) spans: Vec<StyledSpan>,
}

/// Assemble the visible blocks of one column with its separators and boundary spaces.
pub(crate) fn render_row(blocks: &[Block], side: Side, separators: &SeparatorFile) -> StyledRow {
    let visible: Vec<&Block> = blocks.iter().filter(|block| block.visible()).collect();
    if visible.is_empty() {
        return StyledRow::default();
    }

    let empty = SeparatorSide::default();
    let separator = match side {
        Side::Left => separators.left.as_ref().unwrap_or(&empty),
        Side::Right => separators.right.as_ref().unwrap_or(&empty),
    };
    let segment = separator.segment.as_deref().unwrap_or("");
    let sub = separator.sub.as_deref().unwrap_or("");
    let start = match side {
        Side::Left => separator.start.as_deref().unwrap_or(""),
        Side::Right => separator.start.as_deref().unwrap_or(segment),
    };
    let end = match side {
        Side::Left => separator.end.as_deref().unwrap_or(segment),
        Side::Right => separator.end.as_deref().unwrap_or(""),
    };
    let left_space = separator.left_space.as_deref().unwrap_or(" ");
    let right_space = separator.right_space.as_deref().unwrap_or(" ");

    let mut spans = Vec::new();
    if !start.is_empty() {
        push(&mut spans, start.to_owned(), edge_style(visible[0]));
    }
    for (index, block) in visible.iter().enumerate() {
        if index == 0 {
            push(&mut spans, left_space.to_owned(), block.base.clone());
        } else if !block.joined {
            let previous = visible[index - 1];
            if let (Some(previous_bg), Some(current_bg)) = (background(previous), background(block))
            {
                if previous_bg == current_bg {
                    if !sub.is_empty() {
                        let style = sub_style(block, separator.sub_fg.as_ref());
                        push(&mut spans, sub.to_owned(), style);
                    }
                } else if !segment.is_empty() {
                    let (fg, bg) = match side {
                        Side::Left => (previous_bg, current_bg),
                        Side::Right => (current_bg, previous_bg),
                    };
                    push(
                        &mut spans,
                        segment.to_owned(),
                        ResolvedStyle {
                            fg,
                            bg: BgColor::Color(bg),
                            bold: false,
                        },
                    );
                }
            }
            push(&mut spans, left_space.to_owned(), block.base.clone());
        }
        for span in &block.spans {
            push(&mut spans, span.text.clone(), span.style.clone());
        }
        push(&mut spans, right_space.to_owned(), block.base.clone());
    }
    if !end.is_empty() {
        push(
            &mut spans,
            end.to_owned(),
            edge_style(visible[visible.len() - 1]),
        );
    }
    StyledRow { spans }
}

fn push(spans: &mut Vec<StyledSpan>, text: String, style: ResolvedStyle) {
    let text = sanitize_text(&text);
    if !text.is_empty() {
        spans.push(StyledSpan { text, style });
    }
}

fn background(block: &Block) -> Option<Color> {
    match &block.base.bg {
        BgColor::Color(color) => Some(color.clone()),
        BgColor::None(_) => None,
    }
}

fn edge_style(block: &Block) -> ResolvedStyle {
    ResolvedStyle {
        fg: background(block).unwrap_or(Color::Default),
        bg: BgColor::None(NoneColor::None),
        bold: false,
    }
}

fn sub_style(block: &Block, sub_fg: Option<&Color>) -> ResolvedStyle {
    let mut style = block.base.clone();
    style.fg = sub_fg.cloned().unwrap_or(Color::Default);
    style
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::raw::SeparatorSide;

    fn block(text: &str, foreground: u8, background: u8) -> Block {
        Block {
            spans: vec![StyledSpan {
                text: text.to_owned(),
                style: ResolvedStyle {
                    fg: Color::Ansi(foreground),
                    bg: BgColor::Color(Color::Ansi(background)),
                    bold: false,
                },
            }],
            base: ResolvedStyle {
                fg: Color::Ansi(foreground),
                bg: BgColor::Color(Color::Ansi(background)),
                bold: false,
            },
            joined: false,
        }
    }

    fn separators() -> SeparatorFile {
        let side = SeparatorSide {
            segment: Some(">".to_owned()),
            sub: Some("|".to_owned()),
            start: Some("[".to_owned()),
            end: Some("]".to_owned()),
            left_space: Some("".to_owned()),
            right_space: Some("".to_owned()),
            sub_fg: Some(Color::Ansi(9)),
        };
        SeparatorFile {
            left: Some(side),
            ..SeparatorFile::default()
        }
    }

    fn default_separators() -> SeparatorFile {
        SeparatorFile {
            left: Some(SeparatorSide {
                segment: Some(">".to_owned()),
                sub: Some("|".to_owned()),
                ..SeparatorSide::default()
            }),
            right: Some(SeparatorSide {
                segment: Some("<".to_owned()),
                sub: Some("|".to_owned()),
                ..SeparatorSide::default()
            }),
            ..SeparatorFile::default()
        }
    }

    #[test]
    fn draws_segment_and_sub_separators() {
        let row = render_row(
            &[block("a", 1, 10), block("b", 2, 20), block("c", 3, 20)],
            Side::Left,
            &separators(),
        );
        let text: String = row.spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, "[a>b|c]");
    }

    #[test]
    fn joined_skips_separator_and_left_space() {
        let mut joined = block("b", 2, 20);
        joined.joined = true;
        let row = render_row(&[block("a", 1, 10), joined], Side::Left, &separators());
        let text: String = row.spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, "[ab]");
    }

    #[test]
    fn first_joined_block_keeps_boundary_space() {
        let mut first = block("a", 1, 10);
        first.joined = true;
        let row = render_row(&[first], Side::Left, &separators());
        let text: String = row.spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, "[a]");
    }

    #[test]
    fn transparent_backgrounds_skip_arrows() {
        let mut transparent = block("b", 2, 20);
        transparent.base.bg = BgColor::None(NoneColor::None);
        let row = render_row(&[block("a", 1, 10), transparent], Side::Left, &separators());
        let text: String = row.spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, "[ab]");
    }

    #[test]
    fn default_separators_supply_spaces_and_edge_arrows() {
        let row = render_row(
            &[block("a", 1, 10), block("b", 2, 20), block("c", 3, 20)],
            Side::Left,
            &default_separators(),
        );
        let text: String = row.spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, " a > b | c >");

        let right = render_row(
            &[block("a", 1, 10), block("b", 2, 20)],
            Side::Right,
            &default_separators(),
        );
        let right_text: String = right.spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(right_text, "< a < b ");
    }

    #[test]
    fn a_missing_separator_table_keeps_one_space_around_each_block() {
        let row = render_row(
            &[block("a", 1, 10), block("b", 2, 20)],
            Side::Left,
            &SeparatorFile::default(),
        );
        let text: String = row.spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, " a  b ");
    }

    #[test]
    fn right_arrows_use_the_current_then_previous_background() {
        let row = render_row(
            &[block("a", 1, 10), block("b", 2, 20)],
            Side::Right,
            &default_separators(),
        );
        let arrow = row
            .spans
            .iter()
            .rev()
            .find(|span| span.text == "<")
            .expect("arrow span");
        assert_eq!(arrow.style.fg, Color::Ansi(20));
        assert_eq!(arrow.style.bg, BgColor::Color(Color::Ansi(10)));
    }

    #[test]
    fn sub_foreground_defaults_to_the_terminal_default() {
        let row = render_row(
            &[block("a", 1, 10), block("b", 2, 10)],
            Side::Left,
            &default_separators(),
        );
        let sub = row
            .spans
            .iter()
            .find(|span| span.text == "|")
            .expect("sub span");
        assert_eq!(sub.style.fg, Color::Default);
    }

    #[test]
    fn transparent_first_block_uses_the_default_edge_color() {
        let mut first = block("a", 1, 10);
        first.base.bg = BgColor::None(NoneColor::None);
        let row = render_row(&[first], Side::Left, &separators());
        let start = row.spans.first().expect("start separator");
        assert_eq!(start.text, "[");
        assert_eq!(start.style.fg, Color::Default);
    }
}
