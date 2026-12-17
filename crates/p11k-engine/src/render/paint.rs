//! Painting rendered header rows above the input line.

use std::io::Write;

use crate::escape::{CSI, ERASE_LINE, RESTORE_CURSOR, SAVE_CURSOR};

use super::ansi;
use super::row::StyledRow;

/// Paint the header above the cursor and restore the cursor to the input line.
///
/// The shell has printed one blank row per reserved header line followed by the prompt-ready
/// signal. The cursor is on the input row, so moving up `rows.len()` lines lands on the first
/// header row. Every row ends with `\r\n`; `\r` cancels a pending wrap when a row fills the
/// terminal width, so the next row starts on the next physical line.
pub(crate) fn paint_header(stdout: &mut impl Write, rows: &[StyledRow]) -> std::io::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    write!(stdout, "{SAVE_CURSOR}{CSI}{}A", rows.len())?;
    for row in rows {
        write!(stdout, "\r{ERASE_LINE}")?;
        ansi::write_spans(stdout, &row.spans)?;
        write!(stdout, "\r\n")?;
    }
    write!(stdout, "{RESTORE_CURSOR}")
}

/// Clear the rows that terminal reflow added above the header before a resize repaint. The
/// cursor is on the input row; move above both the header and the extra rows, erase the extra
/// rows from the top, and restore the cursor so `paint_header` can fill the reserved rows.
pub(crate) fn clear_reflowed_rows(
    stdout: &mut impl Write,
    header_rows: usize,
    extra_rows: usize,
) -> std::io::Result<()> {
    if header_rows == 0 || extra_rows == 0 {
        return Ok(());
    }
    write!(
        stdout,
        "{SAVE_CURSOR}{CSI}{}A",
        header_rows.max(1) + extra_rows
    )?;
    for index in 0..extra_rows {
        write!(stdout, "\r{ERASE_LINE}")?;
        if index + 1 < extra_rows {
            write!(stdout, "{CSI}1B")?;
        }
    }
    write!(stdout, "{RESTORE_CURSOR}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Color;
    use crate::config::raw::{BgColor, NoneColor};
    use crate::escape::RESET_SGR;
    use crate::render::item::StyledSpan;
    use crate::render::presentation::ResolvedStyle;

    fn span(text: &str, fg: Color) -> StyledSpan {
        StyledSpan {
            text: text.to_owned(),
            style: ResolvedStyle {
                fg,
                bg: BgColor::None(NoneColor::None),
                bold: false,
            },
        }
    }

    #[test]
    fn paints_rows_from_top_to_bottom_and_restores_the_cursor() {
        let rows = vec![
            StyledRow {
                spans: vec![span("first", Color::Ansi(1))],
            },
            StyledRow::default(),
            StyledRow {
                spans: vec![span("last", Color::Ansi(2))],
            },
        ];
        let mut out = Vec::new();
        paint_header(&mut out, &rows).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with(&format!("{SAVE_CURSOR}{CSI}3A")));
        assert!(text.contains(&format!("\r{ERASE_LINE}{CSI}38;5;1mfirst{RESET_SGR}\r\n")));
        assert!(text.contains(&format!("\r{ERASE_LINE}\r\n")));
        assert!(text.contains(&format!("\r{ERASE_LINE}{CSI}38;5;2mlast{RESET_SGR}\r\n")));
        assert!(text.ends_with(RESTORE_CURSOR));
    }

    #[test]
    fn an_empty_header_writes_nothing() {
        let mut out = Vec::new();
        paint_header(&mut out, &[]).unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn clears_only_the_extra_reflow_rows_above_the_header() {
        let mut out = Vec::new();
        clear_reflowed_rows(&mut out, 3, 2).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with(&format!("{SAVE_CURSOR}{CSI}5A")));
        assert!(text.contains(&format!("\r{ERASE_LINE}{CSI}1B\r{ERASE_LINE}")));
        assert!(text.ends_with(RESTORE_CURSOR));

        let mut out = Vec::new();
        clear_reflowed_rows(&mut out, 3, 0).unwrap();
        assert!(out.is_empty());
    }
}
