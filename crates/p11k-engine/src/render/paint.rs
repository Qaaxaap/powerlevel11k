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

/// Delete `extra_rows` reflowed header rows immediately above the prompt row.
///
/// The caller may only invoke this after confirming that those rows belong to the current p11k
/// header. The cursor is at the input cursor `below` rows under the first input row. Each deleted
/// row is filled and soft-wrapped before `DL`, so the deleted row carries no content and no hard
/// line break; terminals that move deleted rows into scrollback therefore reflow a blank
/// continuation instead of resurrecting old header text on a later grow. When auto-wrap is off,
/// the primitive enables it for the soft-wrap trigger and restores it afterwards.
pub(crate) fn delete_reflowed_rows(
    stdout: &mut impl Write,
    columns: u16,
    extra_rows: usize,
    below: usize,
    caret_col: usize,
    auto_wrap: bool,
) -> std::io::Result<()> {
    if extra_rows == 0 {
        return Ok(());
    }
    let columns = usize::from(columns).max(1);
    if !auto_wrap {
        write!(stdout, "{CSI}?7h")?;
    }
    let ascent = extra_rows + below;
    write!(stdout, "{CSI}{ascent}A\r")?;
    let spaces = vec![b' '; columns];
    for _ in 0..extra_rows {
        stdout.write_all(&spaces)?;
        stdout.write_all(b" \x1b[1A\r")?;
        stdout.write_all(ERASE_LINE.as_bytes())?;
        write!(stdout, "{CSI}1B")?;
    }
    stdout.write_all(b"\x1b[1X")?;
    write!(stdout, "{CSI}{extra_rows}A{CSI}{extra_rows}M")?;
    if below > 0 {
        write!(stdout, "{CSI}{below}B{CSI}{}G", caret_col + 1)?;
    }
    if !auto_wrap {
        write!(stdout, "{CSI}?7l")?;
    }
    Ok(())
}

/// Delete `extra_rows` reflowed header rows for a repaint whose prompt signal row is not
/// confirmed to be the reflowed prompt row (a shell redraw that reuses its cached initial row,
/// such as a pwsh F12 prompt invocation after a resize).
///
/// The cursor is on the input row `below` rows under the first input row. Moving up by the new
/// header rows, extra rows and `below` clamps at the top of the screen, where the extra rows are
/// deleted one at a time. This matches the pre-reflow-ownership behaviour for ack-driven
/// repaints; the caller then paints the complete new header from the top. Each deleted row is
/// soft-cleared before DL so terminals that move deleted rows into scrollback keep no old header
/// text. `below` rows are restored before returning.
pub(crate) fn delete_reflowed_rows_from_top(
    stdout: &mut impl Write,
    columns: u16,
    header_rows: usize,
    extra_rows: usize,
    below: usize,
    auto_wrap: bool,
) -> std::io::Result<()> {
    if extra_rows == 0 {
        return Ok(());
    }
    let columns = usize::from(columns).max(1);
    if !auto_wrap {
        write!(stdout, "{CSI}?7h")?;
    }
    let ascent = header_rows + extra_rows + below;
    write!(stdout, "{CSI}{ascent}A\r")?;
    let spaces = vec![b' '; columns];
    for _ in 0..extra_rows {
        stdout.write_all(&spaces)?;
        stdout.write_all(b" \x1b[1A\r")?;
        stdout.write_all(ERASE_LINE.as_bytes())?;
        stdout.write_all(b"\x1b[1B\r\x1b[1X\x1b[1A\r")?;
        write!(stdout, "{CSI}1M")?;
    }
    let down = header_rows + below;
    if down > 0 {
        write!(stdout, "{CSI}{down}B")?;
    }
    if !auto_wrap {
        write!(stdout, "{CSI}?7l")?;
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
    fn deletes_only_extra_reflow_rows_and_soft_clears_each_one() {
        let mut out = Vec::new();
        delete_reflowed_rows(&mut out, 4, 2, 0, 0, true).unwrap();
        let clear_row = format!("     \x1b[1A\r{ERASE_LINE}{CSI}1B");
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{CSI}2A\r{clear_row}{clear_row}\x1b[1X{CSI}2A{CSI}2M")
        );

        let mut out = Vec::new();
        delete_reflowed_rows(&mut out, 4, 0, 0, 0, true).unwrap();
        assert!(out.is_empty());

        let mut out = Vec::new();
        delete_reflowed_rows(&mut out, 4, 1, 1, 2, true).unwrap();
        let clear_row = format!("     \x1b[1A\r{ERASE_LINE}{CSI}1B");
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{CSI}2A\r{clear_row}\x1b[1X{CSI}1A{CSI}1M{CSI}1B{CSI}3G")
        );
    }

    #[test]
    fn deletion_enables_auto_wrap_for_the_soft_wrap_trigger_and_restores_it() {
        let mut out = Vec::new();
        delete_reflowed_rows(&mut out, 4, 1, 0, 0, false).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with(&format!("{CSI}?7h{CSI}1A\r")));
        assert!(text.ends_with(&format!("{CSI}1A{CSI}1M{CSI}?7l")));
    }

    #[test]
    fn an_ack_repaint_deletes_extra_rows_from_the_top_and_restores_the_input_row() {
        let mut out = Vec::new();
        delete_reflowed_rows_from_top(&mut out, 10, 2, 1, 0, true).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with(&format!("{CSI}3A\r")));
        assert!(text.contains(&" ".repeat(10)));
        assert!(text.contains(ERASE_LINE));
        assert!(text.contains(&format!("{CSI}1M")));
        assert!(text.ends_with(&format!("{CSI}2B")));
    }
}
