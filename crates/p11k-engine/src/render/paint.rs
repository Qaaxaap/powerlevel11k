//! Painting rendered header rows above the input line.

use std::io::Write;

use crate::escape::{CSI, ERASE_LINE, MarkerProtocol, RESTORE_CURSOR, SAVE_CURSOR};

use super::ansi;
use super::row::StyledRow;

/// Paint the header above the cursor, mark its first row as the start of the shell prompt, and
/// restore the cursor to the input line.
///
/// The shell has printed one blank row per reserved header line followed by the prompt-ready
/// signal. When the cursor is on the first input row, moving up `rows.len()` lines lands on the
/// first header row; `below` adds the rows the cursor moved down along a wrapped input line, so
/// the paint still starts at the header top and restores the cursor to its original position.
/// Every row ends with `\r\n`; `\r` cancels a pending wrap when a row fills the terminal width,
/// so the next row starts on the next physical line. With no header rows the first input row
/// itself is the prompt start; the marker is written there without moving when `below` is zero.
///
/// The marker is written on every paint, not only on the first prompt request: a pwsh F12 redraw
/// leaves the prompt in place, Ctrl-L clears the screen, and a resize repaint draws a new layout.
/// Rewriting the marker at the top row keeps terminal prompt tracking pointed at the rows that
/// are actually drawn. A carriage return precedes the marker because terminals that treat
/// `133;A` as a semantic prompt start (Ghostty) move the cursor down when it arrives in a
/// non-zero column.
pub(crate) fn paint_header(
    stdout: &mut impl Write,
    rows: &[StyledRow],
    protocol: MarkerProtocol,
    below: usize,
) -> std::io::Result<()> {
    let prompt_start = protocol.prompt_start();
    if rows.is_empty() {
        if below == 0 {
            return write!(stdout, "\r{}", prompt_start);
        }
        write!(stdout, "{SAVE_CURSOR}{CSI}{below}A")?;
        write!(stdout, "\r{}", prompt_start)?;
        return write!(stdout, "{RESTORE_CURSOR}");
    }
    write!(stdout, "{SAVE_CURSOR}{CSI}{}A", rows.len() + below)?;
    // Terminals that treat OSC 133;A as a semantic prompt start (Ghostty) move the cursor to
    // the next line when the marker arrives at a non-zero column.
    write!(stdout, "\r{}", prompt_start)?;
    for row in rows {
        write!(stdout, "\r{ERASE_LINE}")?;
        ansi::write_spans(stdout, &row.spans)?;
        write!(stdout, "\r\n")?;
    }
    write!(stdout, "{RESTORE_CURSOR}")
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
    below: usize,
) -> std::io::Result<()> {
    if extra_rows == 0 {
        return Ok(());
    }
    write!(
        stdout,
        "{CSI}{}A{CSI}{}M",
        header_rows + extra_rows + below,
        extra_rows
    )?;
    let down = header_rows + below;
    if down > 0 {
        write!(stdout, "{CSI}{down}B")?;
    }
    Ok(())
}

/// Remove reflowed rows from the bottom of the old header during a resize refresh.
///
/// The cursor is at the first input row. Before deleting the extra rows, each is filled, soft
/// wrapped, and erased, so the deleted row carries no content and no hard line break. Terminals
/// whose line deletion moves the row into scrollback then reflow a blank continuation instead of
/// resurrecting old header text on a later grow.
pub(crate) fn remove_reflowed_rows_for_refresh(
    stdout: &mut impl Write,
    columns: u16,
    extra_rows: usize,
) -> std::io::Result<()> {
    if extra_rows == 0 {
        return Ok(());
    }
    let columns = usize::from(columns);
    let spaces = vec![b' '; columns];
    write!(stdout, "{CSI}{extra_rows}A\r")?;
    for _ in 0..extra_rows {
        stdout.write_all(&spaces)?;
        stdout.write_all(b" \x1b[1A\r")?;
        stdout.write_all(ERASE_LINE.as_bytes())?;
        stdout.write_all(format!("{CSI}1B").as_bytes())?;
    }
    // The soft-wrap trigger leaves one space on the prompt row; remove it.
    stdout.write_all(b"\x1b[1X")?;
    write!(stdout, "{CSI}{extra_rows}A{CSI}{extra_rows}M")?;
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
        paint_header(&mut out, &rows, MarkerProtocol::FinalTerm, 0).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with(&format!(
            "{SAVE_CURSOR}{CSI}3A\r{}",
            MarkerProtocol::FinalTerm.prompt_start()
        )));
        assert!(text.contains(&format!("\r{ERASE_LINE}{CSI}38;5;1mfirst{RESET_SGR}\r\n")));
        assert!(text.contains(&format!("\r{ERASE_LINE}\r\n")));
        assert!(text.contains(&format!("\r{ERASE_LINE}{CSI}38;5;2mlast{RESET_SGR}\r\n")));
        assert!(text.ends_with(RESTORE_CURSOR));
    }

    #[test]
    fn an_empty_header_still_marks_the_prompt_start() {
        let mut out = Vec::new();
        paint_header(&mut out, &[], MarkerProtocol::FinalTerm, 0).unwrap();
        // Spell out the marker: the redraw=0 extension is what disables prompt clearing.
        assert_eq!(String::from_utf8(out).unwrap(), "\r\x1b]133;A;redraw=0\x07");
    }

    #[test]
    fn vscode_paints_its_own_prompt_start_marker() {
        let mut out = Vec::new();
        paint_header(&mut out, &[], MarkerProtocol::VsCode, 0).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "\r\x1b]633;A\x07");
    }

    #[test]
    fn paints_from_the_header_top_when_the_cursor_is_below_the_first_row() {
        let rows = vec![
            StyledRow {
                spans: vec![span("first", Color::Ansi(1))],
            },
            StyledRow::default(),
        ];
        let mut out = Vec::new();
        paint_header(&mut out, &rows, MarkerProtocol::FinalTerm, 3).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with(&format!("{SAVE_CURSOR}{CSI}5A\r")));
        assert!(text.ends_with(RESTORE_CURSOR));

        let mut out = Vec::new();
        paint_header(&mut out, &[], MarkerProtocol::VsCode, 2).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{SAVE_CURSOR}{CSI}2A\r\x1b]633;A\x07{RESTORE_CURSOR}")
        );
    }

    #[test]
    fn removes_only_the_extra_reflow_rows_above_the_header() {
        let mut out = Vec::new();
        remove_reflowed_rows(&mut out, 3, 2, 0).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{CSI}5A{CSI}2M{CSI}3B")
        );

        let mut out = Vec::new();
        remove_reflowed_rows(&mut out, 0, 2, 0).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), format!("{CSI}2A{CSI}2M"));

        let mut out = Vec::new();
        remove_reflowed_rows(&mut out, 3, 0, 0).unwrap();
        assert!(out.is_empty());

        let mut out = Vec::new();
        remove_reflowed_rows(&mut out, 3, 2, 1).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{CSI}6A{CSI}2M{CSI}4B")
        );
    }
    #[test]
    fn refresh_removal_soft_clears_each_extra_row_before_deleting_it() {
        let mut out = Vec::new();
        remove_reflowed_rows_for_refresh(&mut out, 4, 2).unwrap();
        let clear_row = format!("     \x1b[1A\r{ERASE_LINE}{CSI}1B");
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{CSI}2A\r{clear_row}{clear_row}\x1b[1X{CSI}2A{CSI}2M")
        );

        let mut out = Vec::new();
        remove_reflowed_rows_for_refresh(&mut out, 4, 0).unwrap();
        assert!(out.is_empty());
    }
}
