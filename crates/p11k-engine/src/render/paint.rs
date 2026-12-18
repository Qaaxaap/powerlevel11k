//! Painting rendered header rows above the input line.

use std::io::Write;

use crate::escape::{CSI, ERASE_LINE, OUTPUT_START, PROMPT_START, RESTORE_CURSOR, SAVE_CURSOR};

use super::ansi;
use super::row::StyledRow;

/// Paint the header above the cursor, mark its first row as the start of the shell prompt, and
/// restore the cursor to the input line.
///
/// The shell has printed one blank row per reserved header line followed by the prompt-ready
/// signal. The cursor is on the input row, so moving up `rows.len()` lines lands on the first
/// header row. Every row ends with `\r\n`; `\r` cancels a pending wrap when a row fills the
/// terminal width, so the next row starts on the next physical line. With no header rows the
/// input row itself is the prompt start, so the marker is written without moving.
///
/// The marker is written on every paint, not only on the first prompt request: a pwsh F12 redraw
/// leaves the prompt in place, Ctrl-L clears the screen, and a resize repaint draws a new layout.
/// Rewriting the marker at the top row keeps terminal prompt tracking pointed at the rows that
/// are actually drawn.
pub(crate) fn paint_header(stdout: &mut impl Write, rows: &[StyledRow]) -> std::io::Result<()> {
    if rows.is_empty() {
        return stdout.write_all(PROMPT_START.as_bytes());
    }
    write!(stdout, "{SAVE_CURSOR}{CSI}{}A", rows.len())?;
    stdout.write_all(PROMPT_START.as_bytes())?;
    for row in rows {
        write!(stdout, "\r{ERASE_LINE}")?;
        ansi::write_spans(stdout, &row.spans)?;
        write!(stdout, "\r\n")?;
    }
    write!(stdout, "{RESTORE_CURSOR}")
}

/// Mark the current row as the start of command output when a command is submitted at the prompt.
/// The row is the old input row; a terminal with shell integration then treats the prompt above as
/// history while the command runs, and its `cursor_at_prompt` answer is false.
pub(crate) fn write_output_start(stdout: &mut impl Write) -> std::io::Result<()> {
    stdout.write_all(OUTPUT_START.as_bytes())?;
    stdout.flush()
}

/// Remove the rows that terminal reflow added above the old header before a resize repaint.
///
/// The cursor is on the input row. Move above the new header and the extra rows, delete the extra
/// rows with DL (`CSI M`), and move back down to the input row. Unlike erasing them in place, DL
/// closes the gap: the new header and the input row move up, so no blank rows remain between the
/// history and the prompt. The caller then paints the new header over the surviving rows.
pub(crate) fn remove_reflowed_rows(
    stdout: &mut impl Write,
    header_rows: usize,
    extra_rows: usize,
) -> std::io::Result<()> {
    if extra_rows == 0 {
        return Ok(());
    }
    write!(
        stdout,
        "{CSI}{}A{CSI}{}M",
        header_rows + extra_rows,
        extra_rows
    )?;
    if header_rows > 0 {
        write!(stdout, "{CSI}{header_rows}B")?;
    }
    Ok(())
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
        assert!(text.starts_with(&format!("{SAVE_CURSOR}{CSI}3A{PROMPT_START}")));
        assert!(text.contains(&format!("\r{ERASE_LINE}{CSI}38;5;1mfirst{RESET_SGR}\r\n")));
        assert!(text.contains(&format!("\r{ERASE_LINE}\r\n")));
        assert!(text.contains(&format!("\r{ERASE_LINE}{CSI}38;5;2mlast{RESET_SGR}\r\n")));
        assert!(text.ends_with(RESTORE_CURSOR));
    }

    #[test]
    fn output_start_writes_the_osc_133_c_marker() {
        let mut out = Vec::new();
        write_output_start(&mut out).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "\x1b]133;C\x07");
    }

    #[test]
    fn an_empty_header_still_marks_the_prompt_start() {
        let mut out = Vec::new();
        paint_header(&mut out, &[]).unwrap();
        // Spell out the marker: the redraw=0 extension is what disables prompt clearing.
        assert_eq!(String::from_utf8(out).unwrap(), "\x1b]133;A;redraw=0\x07");
    }

    #[test]
    fn removes_only_the_extra_reflow_rows_above_the_header() {
        let mut out = Vec::new();
        remove_reflowed_rows(&mut out, 3, 2).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{CSI}5A{CSI}2M{CSI}3B")
        );

        let mut out = Vec::new();
        remove_reflowed_rows(&mut out, 0, 2).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), format!("{CSI}2A{CSI}2M"));

        let mut out = Vec::new();
        remove_reflowed_rows(&mut out, 3, 0).unwrap();
        assert!(out.is_empty());
    }
}
