//! Prompt-time cursor tracking for in-place header repaints.
//!
//! The engine repaints the header by moving up from the cursor. When the cursor is below the
//! first input row, the paint must move up by the header rows plus that offset so it starts at the
//! header top and restores the cursor afterwards. The shell line editors do not expose that
//! offset, so this module tracks the terminal output: every prompt-ready signal sends a
//! cursor-position query at the first input row, then a small terminal model follows the cursor
//! while the prompt is editable.
//!
//! The model follows cursor movement, wrapping, scrolling and the terminal modes that the prompt
//! phase uses. Text is measured by grapheme cluster with the renderer's width function, so emoji
//! modifiers and joined emoji advance by their terminal cell width. Cursor-position queries from
//! shells and applications share the same reply channel. The module records every query emitted
//! by the shell and only consumes the reply to its own query; other replies are forwarded to the
//! pty unchanged. A terminal that does not answer the query loses in-place refreshes until the
//! layout changes.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::time::{Duration, Instant};

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use vte::{Params, Parser, Perform};

const QUERY: &[u8] = b"\x1b[6n";
const QUERY_TIMEOUT: Duration = Duration::from_secs(1);

/// Why an in-place header repaint cannot use the current cursor position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RepaintBlock {
    /// No prompt-ready signal has started a cursor anchor for this prompt.
    Untracked,
    /// The cursor-position reply for the current prompt has not arrived yet.
    PendingAnchor,
    /// The cursor is above the prompt's first input row.
    CursorAboveFirstRow,
    /// The prompt's first input row scrolled above the visible screen.
    HeaderAboveViewport,
    /// A full-screen application has switched to the alternate screen.
    AlternateScreen,
}

impl RepaintBlock {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Untracked => "prompt cursor is not tracked",
            Self::PendingAnchor => "waiting for the prompt cursor position",
            Self::CursorAboveFirstRow => "cursor is above the first input row",
            Self::HeaderAboveViewport => "the prompt header is above the screen",
            Self::AlternateScreen => "the terminal is on the alternate screen",
        }
    }
}

/// Output writer plus the cursor tracker and terminal-query router used by the event loop.
pub(crate) struct TerminalState<W: Write> {
    output: W,
    rows: u16,
    cols: u16,
    screen: ScreenState,
    anchor_bytes: Vec<u8>,
    anchor_ready: bool,
    refresh_reply: Option<(u16, u16)>,
    refresh_failed: bool,
    next_generation: u64,
    pending: VecDeque<PendingQuery>,
    queries: QueryScanner,
    filter: ResponseFilter,
    warned_timeout: bool,
    anchor_disabled: bool,
    pending_paint_end: Option<usize>,
    last_auto_wrap: bool,
}

enum ScreenState {
    Unanchored,
    Waiting {
        generation: u64,
    },
    /// A resize repaint signal: hold output until the cursor query reply confirms the signal's
    /// row so the header boundary can be checked before removing rows.
    WaitingRefresh {
        generation: u64,
    },
    Tracking {
        processor: Box<Parser>,
        model: Box<CursorModel>,
        /// Absolute row of the first input line after the prompt's initial paint.
        prompt_abs: i64,
    },
}

struct PendingQuery {
    owner: QueryOwner,
    deadline: Instant,
}

#[derive(Clone, Copy)]
enum QueryOwner {
    Shell,
    Anchor(u64),
}

impl<W: Write> TerminalState<W> {
    pub(crate) fn new(output: W, rows: u16, cols: u16) -> Self {
        Self {
            output,
            rows: rows.max(1),
            cols: cols.max(1),
            screen: ScreenState::Unanchored,
            anchor_bytes: Vec::new(),
            anchor_ready: false,
            refresh_reply: None,
            refresh_failed: false,
            next_generation: 0,
            pending: VecDeque::new(),
            queries: QueryScanner::default(),
            filter: ResponseFilter::default(),
            warned_timeout: false,
            anchor_disabled: false,
            pending_paint_end: None,
            last_auto_wrap: true,
        }
    }

    /// Send a cursor-position query at the first input row and start collecting the prompt's
    /// output until the reply arrives. Call immediately after a prompt-ready signal, before the
    /// header paint and before forwarding the bytes that follow the signal.
    pub(crate) fn begin_prompt_anchor(&mut self) -> io::Result<()> {
        if matches!(self.screen, ScreenState::WaitingRefresh { .. }) {
            let held = std::mem::take(&mut self.anchor_bytes);
            self.output.write_all(&held)?;
        }
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;
        self.anchor_bytes.clear();
        self.anchor_ready = false;
        self.refresh_reply = None;
        self.refresh_failed = false;
        self.pending_paint_end = None;
        if self.anchor_disabled {
            self.screen = ScreenState::Unanchored;
            return Ok(());
        }
        self.screen = ScreenState::Waiting { generation };
        self.pending.push_back(PendingQuery {
            owner: QueryOwner::Anchor(generation),
            deadline: Instant::now() + QUERY_TIMEOUT,
        });
        self.write_all(QUERY)
    }

    /// Start a resize repaint anchor. Unlike a first prompt paint, no output after the signal is
    /// forwarded until the caller finishes the bound-checked removal and header paint. Returns
    /// false when the terminal already failed to answer a cursor query; the caller then paints
    /// without geometry tracking, as before.
    pub(crate) fn begin_refresh_anchor(&mut self) -> io::Result<bool> {
        if let ScreenState::Tracking { model, .. } = &self.screen {
            self.last_auto_wrap = model.auto_wrap;
        }
        if matches!(self.screen, ScreenState::WaitingRefresh { .. }) {
            let held = std::mem::take(&mut self.anchor_bytes);
            self.output.write_all(&held)?;
        }
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;
        self.anchor_bytes.clear();
        self.anchor_ready = false;
        self.refresh_reply = None;
        self.refresh_failed = false;
        self.pending_paint_end = None;
        if self.anchor_disabled {
            self.screen = ScreenState::Unanchored;
            return Ok(false);
        }
        self.screen = ScreenState::WaitingRefresh { generation };
        self.pending.push_back(PendingQuery {
            owner: QueryOwner::Anchor(generation),
            deadline: Instant::now() + QUERY_TIMEOUT,
        });
        self.output.write_all(QUERY)?;
        Ok(true)
    }

    /// Write engine-generated terminal control bytes without feeding them to the cursor model.
    pub(crate) fn write_direct(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.output.write_all(bytes)
    }

    pub(crate) fn flush_direct(&mut self) -> io::Result<()> {
        self.output.flush()
    }

    /// Return the cursor row and column from the refresh anchor reply, once received.
    pub(crate) fn take_refresh_reply(&mut self) -> Option<(u16, u16)> {
        self.refresh_reply.take()
    }

    /// Whether a pending refresh anchor timed out without a cursor reply.
    pub(crate) fn take_refresh_failed(&mut self) -> bool {
        std::mem::take(&mut self.refresh_failed)
    }

    /// Write any bytes held after a refresh signal without painting, and stop tracking until a
    /// fresh prompt anchor is available.
    pub(crate) fn abandon_refresh(&mut self) -> io::Result<()> {
        let held = std::mem::take(&mut self.anchor_bytes);
        self.output.write_all(&held)?;
        self.screen = ScreenState::Unanchored;
        self.anchor_bytes.clear();
        self.anchor_ready = false;
        self.refresh_reply = None;
        self.refresh_failed = false;
        self.pending_paint_end = None;
        Ok(())
    }

    /// Finish a deferred refresh after the header has been painted at `prompt_row`. Forward the
    /// held bytes after the signal and resume tracking from the new prompt first input row.
    #[cfg(test)]
    pub(crate) fn complete_refresh(&mut self, prompt_row: usize) -> io::Result<()> {
        self.complete_refresh_at(prompt_row, 0, true, false)
    }

    /// Finish a deferred refresh with the cursor column from the refresh reply. `auto_wrap` is the
    /// terminal mode in effect when the reply was taken; `pending_wrap` keeps a pending wrap
    /// reported by the fish handler when the prompt marker was emitted without moving the cursor.
    pub(crate) fn complete_refresh_at(
        &mut self,
        prompt_row: usize,
        prompt_col: usize,
        auto_wrap: bool,
        pending_wrap: bool,
    ) -> io::Result<()> {
        let rows = self.rows.max(1);
        let cols = self.cols.max(1);
        let held = std::mem::take(&mut self.anchor_bytes);
        self.output.write_all(&held)?;
        let row = prompt_row.min(usize::from(rows) - 1);
        let col = prompt_col.min(usize::from(cols) - 1);
        let mut model = CursorModel::new(rows, cols, row, col);
        model.auto_wrap = auto_wrap;
        model.wrap_pending = pending_wrap && col + 1 == usize::from(cols);
        self.last_auto_wrap = auto_wrap;
        let mut processor = Parser::new();
        processor.advance(&mut model, &held);
        self.screen = ScreenState::Tracking {
            processor: Box::new(processor),
            model: Box::new(model),
            prompt_abs: row as i64,
        };
        self.anchor_ready = true;
        self.refresh_reply = None;
        self.refresh_failed = false;
        self.warned_timeout = false;
        Ok(())
    }

    /// The terminal's current auto-wrap mode, or the last tracked value after a resize.
    pub(crate) fn auto_wrap(&self) -> bool {
        match &self.screen {
            ScreenState::Tracking { model, .. } => model.auto_wrap,
            _ => self.last_auto_wrap,
        }
    }

    /// Current cursor column while cursor tracking is active.
    pub(crate) fn cursor_col(&self) -> usize {
        match &self.screen {
            ScreenState::Tracking { model, .. } => model.effective_cursor().col,
            _ => 0,
        }
    }

    /// Visible screen row of the first input row while cursor tracking is active.
    pub(crate) fn prompt_screen_row(&self) -> Option<usize> {
        let ScreenState::Tracking {
            model, prompt_abs, ..
        } = &self.screen
        else {
            return None;
        };
        let scrollback = model.effective_cursor().scrollback;
        usize::try_from(*prompt_abs - scrollback).ok()
    }

    /// Stop tracking after the prompt leaves the editable phase.
    pub(crate) fn stop_tracking(&mut self) -> io::Result<()> {
        if let ScreenState::Tracking { model, .. } = &self.screen {
            self.last_auto_wrap = model.auto_wrap;
        }
        if matches!(self.screen, ScreenState::WaitingRefresh { .. }) {
            let held = std::mem::take(&mut self.anchor_bytes);
            self.output.write_all(&held)?;
        }
        self.screen = ScreenState::Unanchored;
        self.anchor_bytes.clear();
        self.anchor_ready = false;
        self.refresh_reply = None;
        self.refresh_failed = false;
        self.pending_paint_end = None;
        Ok(())
    }

    /// Update the terminal size and drop any state that depended on the old layout.
    pub(crate) fn resize(&mut self, rows: u16, cols: u16) -> io::Result<()> {
        self.rows = rows.max(1);
        self.cols = cols.max(1);
        self.stop_tracking()?;
        // A terminal that missed the query may answer after the layout change.
        self.anchor_disabled = false;
        Ok(())
    }

    /// Record that a header paint finished. While the anchor is pending the paint ends at the
    /// prompt's first input row, so that cursor position becomes the anchor. While tracking, the
    /// painted cursor offset stays `below` rows below the new prompt row.
    pub(crate) fn note_paint(&mut self, below: usize) {
        match &mut self.screen {
            ScreenState::Waiting { .. } => {
                self.pending_paint_end = Some(self.anchor_bytes.len());
            }
            ScreenState::WaitingRefresh { .. } => {}
            ScreenState::Tracking {
                model, prompt_abs, ..
            } => {
                let cursor = model.effective_cursor();
                *prompt_abs = cursor.scrollback + cursor.row as i64 - below as i64;
            }
            ScreenState::Unanchored => {}
        }
    }

    /// Return how many rows the cursor is below the prompt's first input row when an in-place
    /// header repaint can reach the header top. The caller moves up `header_rows + below` rows,
    /// paints the header, and restores the cursor.
    pub(crate) fn repaint_offset(&self, header_rows: usize) -> Result<usize, RepaintBlock> {
        let ScreenState::Tracking {
            model, prompt_abs, ..
        } = &self.screen
        else {
            return Err(match self.screen {
                ScreenState::Unanchored => RepaintBlock::Untracked,
                ScreenState::Waiting { .. } | ScreenState::WaitingRefresh { .. } => {
                    RepaintBlock::PendingAnchor
                }
                ScreenState::Tracking { .. } => unreachable!(),
            });
        };
        if model.alt_screen {
            return Err(RepaintBlock::AlternateScreen);
        }
        let cursor = model.effective_cursor();
        let prompt_screen = *prompt_abs - cursor.scrollback;
        if prompt_screen < header_rows as i64 {
            return Err(RepaintBlock::HeaderAboveViewport);
        }
        let below = cursor.scrollback + cursor.row as i64 - *prompt_abs;
        if below < 0 {
            return Err(RepaintBlock::CursorAboveFirstRow);
        }
        usize::try_from(below).map_err(|_| RepaintBlock::CursorAboveFirstRow)
    }

    /// Whether the cursor-position reply for the current prompt just arrived.
    pub(crate) fn take_anchor_ready(&mut self) -> bool {
        std::mem::take(&mut self.anchor_ready)
    }

    /// Time until the next pending terminal-query reply is considered lost.
    pub(crate) fn next_timeout(&self) -> Option<Duration> {
        let now = Instant::now();
        self.pending
            .iter()
            .map(|query| query.deadline.saturating_duration_since(now))
            .min()
    }

    /// Drop pending query expectations whose reply never arrived and return any held input bytes
    /// that must still be forwarded to the pty.
    pub(crate) fn expire(&mut self) -> io::Result<Vec<u8>> {
        self.expire_at(Instant::now())
    }

    fn expire_at(&mut self, now: Instant) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        while let Some(front) = self.pending.front() {
            if front.deadline > now {
                break;
            }
            let owner = front.owner;
            self.pending.pop_front();
            self.filter.cancel_into(&mut out);
            if matches!(owner, QueryOwner::Anchor(_)) {
                if !self.warned_timeout {
                    log::warn!(
                        "terminal did not answer the prompt cursor query; in-place header refreshes are disabled until the layout changes"
                    );
                    self.warned_timeout = true;
                }
                self.anchor_disabled = true;
                self.pending
                    .retain(|query| matches!(query.owner, QueryOwner::Shell));
                let refresh_timed_out = matches!(self.screen, ScreenState::WaitingRefresh { .. });
                if refresh_timed_out {
                    let held = std::mem::take(&mut self.anchor_bytes);
                    self.output.write_all(&held)?;
                }
                if matches!(
                    self.screen,
                    ScreenState::Waiting { .. } | ScreenState::WaitingRefresh { .. }
                ) {
                    self.stop_tracking()?;
                }
                if refresh_timed_out {
                    self.refresh_failed = true;
                }
                self.filter.cancel_into(&mut out);
                break;
            }
        }
        Ok(out)
    }

    /// Feed the pty's output through the query scanner and terminal model.
    pub(crate) fn write_shell(&mut self, bytes: &[u8]) -> io::Result<()> {
        let found = self.queries.feed(bytes);
        let now = Instant::now();
        for _ in 0..found {
            self.pending.push_back(PendingQuery {
                owner: QueryOwner::Shell,
                deadline: now + QUERY_TIMEOUT,
            });
        }
        self.write_all(bytes)
    }

    /// Route terminal input through the pending-query reply filter. Return the bytes that must be
    /// forwarded to the pty; replies to the engine's own anchor query are consumed.
    pub(crate) fn filter_input(&mut self, bytes: &[u8]) -> Vec<u8> {
        if self.pending.is_empty() {
            self.filter.reset();
            return bytes.to_vec();
        }
        let mut forwarded = Vec::with_capacity(bytes.len());
        for &byte in bytes {
            let anchor_front = matches!(
                self.pending.front().map(|query| query.owner),
                Some(QueryOwner::Anchor(_))
            );
            if anchor_front {
                if let Some((row, col)) = self.filter.push_anchor(byte, &mut forwarded) {
                    let query = self.pending.pop_front().expect("front query exists");
                    if let QueryOwner::Anchor(generation) = query.owner {
                        self.finish_anchor(generation, row, col);
                    }
                }
            } else {
                forwarded.push(byte);
                if self.filter.push_shell(byte) {
                    self.pending.pop_front();
                }
            }
        }
        forwarded
    }

    fn finish_anchor(&mut self, generation: u64, row: u16, col: u16) {
        let rows = self.rows.max(1);
        let cols = self.cols.max(1);
        let row = row.saturating_sub(1).min(rows - 1);
        let col = col.saturating_sub(1).min(cols - 1);
        match self.screen {
            ScreenState::WaitingRefresh {
                generation: waiting,
            } if waiting == generation => {
                self.refresh_reply = Some((row, col));
                return;
            }
            ScreenState::Waiting {
                generation: waiting,
            } if waiting == generation => {}
            _ => return,
        }
        let mut model = CursorModel::new(rows, cols, row as usize, col as usize);
        let mut processor = Parser::new();
        let bytes = std::mem::take(&mut self.anchor_bytes);
        let paint_end = self.pending_paint_end.take();
        let prompt_abs = if let Some(mark) = paint_end {
            let mark = mark.min(bytes.len());
            processor.advance(&mut model, &bytes[..mark]);
            let cursor = model.effective_cursor();
            let prompt_abs = cursor.scrollback + cursor.row as i64;
            processor.advance(&mut model, &bytes[mark..]);
            prompt_abs
        } else {
            processor.advance(&mut model, &bytes);
            i64::from(row)
        };
        self.screen = ScreenState::Tracking {
            processor: Box::new(processor),
            model: Box::new(model),
            prompt_abs,
        };
        self.anchor_ready = true;
        self.warned_timeout = false;
    }
}

impl<W: Write> Write for TerminalState<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match &mut self.screen {
            ScreenState::WaitingRefresh { .. } => self.anchor_bytes.extend_from_slice(buf),
            ScreenState::Waiting { .. } => {
                self.output.write_all(buf)?;
                self.anchor_bytes.extend_from_slice(buf);
            }
            ScreenState::Tracking {
                processor, model, ..
            } => {
                self.output.write_all(buf)?;
                processor.advance(&mut **model, buf);
            }
            ScreenState::Unanchored => self.output.write_all(buf)?,
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

#[derive(Default)]
struct QueryScanner {
    processor: Parser,
}

struct ScanPerformer {
    queries: usize,
}

impl Perform for ScanPerformer {
    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        if ignore || action != 'n' || !intermediates.is_empty() {
            return;
        }
        if params
            .iter()
            .next()
            .and_then(|param| param.first().copied())
            == Some(6)
        {
            self.queries += 1;
        }
    }
}

impl QueryScanner {
    /// Count cursor-position queries in terminal output. The ANSI parser handles split escape
    /// sequences and non-canonical parameter forms such as `CSI 06 n` and `CSI 6;1 n`.
    fn feed(&mut self, bytes: &[u8]) -> usize {
        let mut performer = ScanPerformer { queries: 0 };
        self.processor.advance(&mut performer, bytes);
        performer.queries
    }
}

#[derive(Clone, Copy, Debug)]
struct SavedCursor {
    row: usize,
    col: usize,
    wrap_pending: bool,
}

/// Cursor state used for both the applied screen state and the provisional state that includes
/// the last grapheme cluster when it is still held for segmentation.
#[derive(Clone, Copy, Debug)]
struct CursorPosition {
    row: usize,
    col: usize,
    wrap_pending: bool,
    scrollback: i64,
}

/// Cursor-only terminal model for the editable prompt phase.
///
/// The model follows cursor movement, line wrapping and scrolling. Text is measured by grapheme
/// cluster with `UnicodeWidthStr`, the same measure the renderer uses, so emoji modifiers and
/// joined emoji advance the cursor by the terminal cell width instead of the sum of their code
/// points.
struct CursorModel {
    rows: usize,
    cols: usize,
    row: usize,
    col: usize,
    wrap_pending: bool,
    scrollback: i64,
    scroll_top: usize,
    scroll_bottom: usize,
    auto_wrap: bool,
    origin: bool,
    line_feed_newline: bool,
    saved: Option<SavedCursor>,
    main_cursor: Option<SavedCursor>,
    alt_screen: bool,
    pending_text: String,
}

impl CursorModel {
    fn new(rows: u16, cols: u16, row: usize, col: usize) -> Self {
        let rows = rows.max(1) as usize;
        let cols = cols.max(1) as usize;
        Self {
            rows,
            cols,
            row: row.min(rows - 1),
            col: col.min(cols - 1),
            wrap_pending: false,
            scrollback: 0,
            scroll_top: 0,
            scroll_bottom: rows - 1,
            auto_wrap: true,
            origin: false,
            line_feed_newline: false,
            saved: None,
            main_cursor: None,
            alt_screen: false,
            pending_text: String::new(),
        }
    }

    fn position(&self) -> CursorPosition {
        CursorPosition {
            row: self.row,
            col: self.col,
            wrap_pending: self.wrap_pending,
            scrollback: self.scrollback,
        }
    }

    fn effective_cursor(&self) -> CursorPosition {
        let mut cursor = self.position();
        if !self.pending_text.is_empty() {
            let width = UnicodeWidthStr::width(self.pending_text.as_str()).min(2);
            self.advance_width(&mut cursor, width);
        }
        cursor
    }

    fn push_char(&mut self, character: char) {
        let mut combined = std::mem::take(&mut self.pending_text);
        combined.push(character);
        let mut previous: Option<(usize, usize)> = None;
        for (start, grapheme) in combined.grapheme_indices(true) {
            let end = start + grapheme.len();
            if let Some((old_start, old_end)) = previous.replace((start, end)) {
                self.apply_grapheme(&combined[old_start..old_end]);
            }
        }
        if let Some((start, end)) = previous {
            self.pending_text = combined[start..end].to_owned();
        }
    }

    fn apply_grapheme(&mut self, grapheme: &str) {
        let width = UnicodeWidthStr::width(grapheme).min(2);
        if width == 0 {
            return;
        }
        let mut cursor = self.position();
        self.advance_width(&mut cursor, width);
        self.row = cursor.row;
        self.col = cursor.col;
        self.wrap_pending = cursor.wrap_pending;
        self.scrollback = cursor.scrollback;
    }

    fn flush_text(&mut self) {
        if self.pending_text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.pending_text);
        self.apply_grapheme(&text);
    }

    fn advance_width(&self, cursor: &mut CursorPosition, width: usize) {
        if width == 0 {
            return;
        }
        if cursor.row >= self.rows {
            cursor.row = self.rows - 1;
        }
        if cursor.col >= self.cols {
            cursor.col = self.cols - 1;
        }
        let width = width.min(self.cols);
        if cursor.wrap_pending {
            if self.auto_wrap {
                self.wrap_line(cursor);
            } else {
                cursor.wrap_pending = false;
            }
        }
        if cursor.col + width > self.cols {
            if self.auto_wrap {
                self.wrap_line(cursor);
            } else {
                cursor.col = self.cols.saturating_sub(width);
            }
        }
        let end = cursor.col + width;
        if end >= self.cols {
            cursor.col = self.cols - 1;
            cursor.wrap_pending = self.auto_wrap;
        } else {
            cursor.col = end;
            cursor.wrap_pending = false;
        }
    }

    fn wrap_line(&self, cursor: &mut CursorPosition) {
        self.line_down(cursor);
        cursor.col = 0;
        cursor.wrap_pending = false;
    }

    fn line_down(&self, cursor: &mut CursorPosition) {
        if cursor.row == self.scroll_bottom {
            if self.scroll_top == 0 && self.scroll_bottom == self.rows - 1 && !self.alt_screen {
                cursor.scrollback += 1;
            }
        } else if cursor.row + 1 < self.rows {
            cursor.row += 1;
        }
    }

    fn clamp_position(&self, row: usize, col: usize) -> (usize, usize) {
        (row.min(self.rows - 1), col.min(self.cols - 1))
    }

    fn move_to(&mut self, row: usize, col: usize) {
        let (row, col) = self.clamp_position(row, col);
        self.row = row;
        self.col = col;
        self.wrap_pending = false;
    }

    fn goto_row(&self, line: i32) -> usize {
        let mut row = line.max(0) as usize;
        if self.origin {
            row = row.saturating_add(self.scroll_top);
        }
        row.min(self.rows - 1)
    }

    fn cursor_up(&mut self, rows: usize) {
        self.wrap_pending = false;
        let floor = if self.row >= self.scroll_top {
            self.scroll_top
        } else {
            0
        };
        self.row = self.row.saturating_sub(rows).max(floor);
    }

    fn cursor_down(&mut self, rows: usize) {
        self.wrap_pending = false;
        let ceiling = if self.row <= self.scroll_bottom {
            self.scroll_bottom
        } else {
            self.rows - 1
        };
        self.row = (self.row + rows).min(ceiling);
    }

    fn tab_forward(&mut self, count: u16) {
        if self.wrap_pending {
            self.flush_text();
            let mut cursor = self.position();
            self.wrap_line(&mut cursor);
            self.row = cursor.row;
            self.col = cursor.col;
            self.wrap_pending = false;
            self.scrollback = cursor.scrollback;
            return;
        }
        self.flush_text();
        self.wrap_pending = false;
        let mut remaining = count;
        while remaining > 0 && self.col + 1 < self.cols {
            remaining -= 1;
            loop {
                self.col += 1;
                if self.col.is_multiple_of(8) || self.col + 1 == self.cols {
                    break;
                }
            }
        }
    }

    fn tab_backward(&mut self, count: u16) {
        self.flush_text();
        self.wrap_pending = false;
        for _ in 0..count {
            if self.col == 0 {
                break;
            }
            self.col -= 1;
            while self.col > 0 && !self.col.is_multiple_of(8) {
                self.col -= 1;
            }
        }
    }
}

impl CursorModel {
    fn goto(&mut self, line: i32, col: usize) {
        self.flush_text();
        let row = self.goto_row(line);
        self.move_to(row, col);
    }

    fn goto_col(&mut self, col: usize) {
        self.flush_text();
        self.move_to(self.row, col);
    }

    fn move_up(&mut self, rows: usize) {
        self.flush_text();
        self.cursor_up(rows);
    }

    fn move_down(&mut self, rows: usize) {
        self.flush_text();
        self.cursor_down(rows);
    }

    fn move_forward(&mut self, cols: usize) {
        self.flush_text();
        self.wrap_pending = false;
        self.col = (self.col + cols).min(self.cols - 1);
    }

    fn move_backward(&mut self, cols: usize) {
        self.flush_text();
        self.wrap_pending = false;
        self.col = self.col.saturating_sub(cols);
    }

    fn move_down_and_cr(&mut self, rows: usize) {
        self.flush_text();
        self.cursor_down(rows);
        self.col = 0;
    }

    fn move_up_and_cr(&mut self, rows: usize) {
        self.flush_text();
        self.cursor_up(rows);
        self.col = 0;
    }

    fn put_tab(&mut self, count: u16) {
        self.tab_forward(count);
    }

    fn backspace(&mut self) {
        self.flush_text();
        if self.wrap_pending {
            self.wrap_pending = false;
        } else if self.col > 0 {
            self.col -= 1;
        }
    }

    fn carriage_return(&mut self) {
        self.flush_text();
        self.col = 0;
        self.wrap_pending = false;
    }

    fn linefeed(&mut self) {
        self.flush_text();
        if self.line_feed_newline {
            self.col = 0;
        }
        self.wrap_pending = false;
        let mut cursor = self.position();
        self.line_down(&mut cursor);
        self.row = cursor.row;
        self.scrollback = cursor.scrollback;
    }

    fn bell(&mut self) {
        self.flush_text();
    }

    fn reverse_index(&mut self) {
        self.flush_text();
        self.wrap_pending = false;
        if self.row == self.scroll_top {
            // Reverse index at the top margin scrolls down; no line enters scrollback.
        } else if self.row > 0 {
            self.row -= 1;
        }
    }

    fn scroll_up(&mut self, lines: usize) {
        self.flush_text();
        if self.scroll_top == 0 && self.scroll_bottom == self.rows - 1 && !self.alt_screen {
            self.scrollback += lines as i64;
        }
    }

    fn scroll_down(&mut self, _lines: usize) {
        self.flush_text();
    }

    fn insert_blank_lines(&mut self, _lines: usize) {
        self.flush_text();
    }

    fn delete_lines(&mut self, _lines: usize) {
        self.flush_text();
    }

    fn save_cursor_position(&mut self) {
        self.flush_text();
        self.saved = Some(SavedCursor {
            row: self.row,
            col: self.col,
            wrap_pending: self.wrap_pending,
        });
    }

    fn restore_cursor_position(&mut self) {
        self.flush_text();
        if let Some(saved) = self.saved {
            let (row, col) = self.clamp_position(saved.row, saved.col);
            self.row = row;
            self.col = col;
            self.wrap_pending = saved.wrap_pending && col == self.cols - 1;
        }
    }

    fn reset_state(&mut self) {
        self.flush_text();
        self.row = 0;
        self.col = 0;
        self.wrap_pending = false;
        self.scrollback = 0;
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.auto_wrap = true;
        self.origin = false;
        self.line_feed_newline = false;
        self.saved = None;
        self.main_cursor = None;
        self.alt_screen = false;
    }

    fn set_scrolling_region(&mut self, top: usize, bottom: Option<usize>) {
        self.flush_text();
        let top = top.saturating_sub(1);
        let bottom = bottom.unwrap_or(self.rows).saturating_sub(1);
        let bottom = bottom.min(self.rows - 1);
        if top >= bottom {
            return;
        }
        self.scroll_top = top;
        self.scroll_bottom = bottom;
        self.move_to(0, 0);
    }

    fn set_private_mode_raw(&mut self, mode: u16) {
        match mode {
            6 => {
                self.flush_text();
                self.origin = true;
                self.move_to(self.scroll_top, 0);
            }
            7 => self.auto_wrap = true,
            47 | 1047 | 1049 => {
                self.flush_text();
                if !self.alt_screen {
                    self.main_cursor = Some(SavedCursor {
                        row: self.row,
                        col: self.col,
                        wrap_pending: self.wrap_pending,
                    });
                    self.alt_screen = true;
                    self.move_to(0, 0);
                }
            }
            1048 => self.save_cursor_position(),
            _ => {}
        }
    }

    fn unset_private_mode_raw(&mut self, mode: u16) {
        match mode {
            6 => self.origin = false,
            7 => self.auto_wrap = false,
            47 | 1047 | 1049 => {
                self.flush_text();
                if self.alt_screen {
                    self.alt_screen = false;
                    if let Some(saved) = self.main_cursor.take() {
                        let (row, col) = self.clamp_position(saved.row, saved.col);
                        self.row = row;
                        self.col = col;
                        self.wrap_pending = saved.wrap_pending && col == self.cols - 1;
                    }
                }
            }
            1048 => self.restore_cursor_position(),
            _ => {}
        }
    }

    fn set_mode_raw(&mut self, mode: u16) {
        if mode == 20 {
            self.line_feed_newline = true;
        }
    }

    fn unset_mode_raw(&mut self, mode: u16) {
        if mode == 20 {
            self.line_feed_newline = false;
        }
    }
}

fn param(params: &Params, index: usize, default: u16) -> u16 {
    params
        .iter()
        .nth(index)
        .and_then(|param| param.first().copied())
        .filter(|&value| value != 0)
        .unwrap_or(default)
}

fn param_or_none(params: &Params, index: usize) -> Option<u16> {
    params
        .iter()
        .nth(index)
        .and_then(|param| param.first().copied())
        .filter(|&value| value != 0)
}

impl Perform for CursorModel {
    fn print(&mut self, character: char) {
        self.push_char(character);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            0x07 => self.bell(),
            0x08 => self.backspace(),
            0x09 => self.put_tab(1),
            0x0A..=0x0C => self.linefeed(),
            0x0D => self.carriage_return(),
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        if ignore {
            return;
        }
        if intermediates == b"?" {
            match action {
                'h' => {
                    for param in params.iter() {
                        if let Some(&mode) = param.first() {
                            self.set_private_mode_raw(mode);
                        }
                    }
                }
                'l' => {
                    for param in params.iter() {
                        if let Some(&mode) = param.first() {
                            self.unset_private_mode_raw(mode);
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if !intermediates.is_empty() {
            return;
        }
        let count = param(params, 0, 1) as usize;
        match action {
            'A' => self.move_up(count),
            'B' => self.move_down(count),
            'C' | 'a' => self.move_forward(count),
            'D' => self.move_backward(count),
            'E' => self.move_down_and_cr(count),
            'F' => self.move_up_and_cr(count),
            'G' | '`' => self.goto_col(count - 1),
            'H' | 'f' => {
                let line = param(params, 0, 1) as i32 - 1;
                let col = param(params, 1, 1) as usize - 1;
                self.goto(line, col);
            }
            'I' => self.tab_forward(param(params, 0, 1)),
            'Z' => self.tab_backward(param(params, 0, 1)),
            'J' | 'K' => self.flush_text(),
            'L' => {
                self.flush_text();
                self.insert_blank_lines(count);
            }
            'M' => {
                self.flush_text();
                self.delete_lines(count);
            }
            '@' | 'P' | 'X' => self.flush_text(),
            'S' => self.scroll_up(count),
            'T' => self.scroll_down(count),
            'd' => {
                let line = param(params, 0, 1) as i32 - 1;
                self.cursor_to_row(line);
            }
            'h' => {
                for param in params.iter() {
                    if let Some(&mode) = param.first() {
                        self.set_mode_raw(mode);
                    }
                }
            }
            'l' => {
                for param in params.iter() {
                    if let Some(&mode) = param.first() {
                        self.unset_mode_raw(mode);
                    }
                }
            }
            'r' => {
                let top = param(params, 0, 1);
                let bottom = param_or_none(params, 1);
                self.set_scrolling_region(top as usize, bottom.map(|value| value as usize));
            }
            's' => self.save_cursor_position(),
            'u' => self.restore_cursor_position(),
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8) {
        if ignore || !intermediates.is_empty() {
            return;
        }
        match byte {
            b'7' => self.save_cursor_position(),
            b'8' => self.restore_cursor_position(),
            b'D' => {
                self.flush_text();
                self.wrap_pending = false;
                let mut cursor = self.position();
                self.line_down(&mut cursor);
                self.row = cursor.row;
                self.scrollback = cursor.scrollback;
            }
            b'E' => {
                self.flush_text();
                self.wrap_pending = false;
                let mut cursor = self.position();
                self.line_down(&mut cursor);
                self.row = cursor.row;
                self.scrollback = cursor.scrollback;
                self.col = 0;
            }
            b'M' => self.reverse_index(),
            b'c' => self.reset_state(),
            _ => {}
        }
    }
}

impl CursorModel {
    fn cursor_to_row(&mut self, line: i32) {
        self.flush_text();
        let row = self.goto_row(line);
        self.move_to(row, self.col);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CprState {
    Ground,
    Esc,
    Bracket,
    RowDigits,
    Semicolon,
    ColumnDigits,
}

impl CprState {
    fn ground() -> Self {
        Self::Ground
    }
}

enum Step {
    Continue(CprState),
    RestartEsc,
    Invalid,
    Complete,
}

fn step(state: CprState, byte: u8) -> Step {
    if byte == b'\x1b' {
        return match state {
            CprState::Ground => Step::Continue(CprState::Esc),
            _ => Step::RestartEsc,
        };
    }
    match state {
        CprState::Ground => Step::Continue(CprState::Ground),
        CprState::Esc => {
            if byte == b'[' {
                Step::Continue(CprState::Bracket)
            } else {
                Step::Invalid
            }
        }
        CprState::Bracket => {
            if byte.is_ascii_digit() {
                Step::Continue(CprState::RowDigits)
            } else {
                Step::Invalid
            }
        }
        CprState::RowDigits => {
            if byte.is_ascii_digit() {
                Step::Continue(CprState::RowDigits)
            } else if byte == b';' {
                Step::Continue(CprState::Semicolon)
            } else {
                Step::Invalid
            }
        }
        CprState::Semicolon => {
            if byte.is_ascii_digit() {
                Step::Continue(CprState::ColumnDigits)
            } else {
                Step::Invalid
            }
        }
        CprState::ColumnDigits => {
            if byte.is_ascii_digit() {
                Step::Continue(CprState::ColumnDigits)
            } else if byte == b'R' {
                Step::Complete
            } else {
                Step::Invalid
            }
        }
    }
}

#[derive(Default)]
struct ResponseFilter {
    state: Option<CprState>,
    held: Vec<u8>,
}

impl ResponseFilter {
    fn state(&self) -> CprState {
        self.state.unwrap_or_else(CprState::ground)
    }

    fn set_state(&mut self, state: CprState) {
        self.state = Some(state);
    }

    fn reset(&mut self) {
        self.held.clear();
        self.state = None;
    }

    fn reset_ground(&mut self) {
        self.held.clear();
        self.set_state(CprState::Ground);
    }

    fn cancel_into(&mut self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.held);
        self.reset_ground();
    }

    /// Feed one byte while the next expected reply belongs to the engine. Bytes that can no
    /// longer be part of a cursor-position reply are moved to `out`. Returns the row and column
    /// when a complete reply is recognized.
    fn push_anchor(&mut self, byte: u8, out: &mut Vec<u8>) -> Option<(u16, u16)> {
        if self.state() == CprState::Ground && byte != b'\x1b' {
            out.push(byte);
            return None;
        }
        self.held.push(byte);
        let current = *self.held.last().expect("just pushed");
        match step(self.state(), current) {
            Step::Continue(next) => {
                self.set_state(next);
                None
            }
            Step::RestartEsc => {
                let last = self.held.pop().expect("just pushed");
                out.extend_from_slice(&self.held);
                self.held.clear();
                self.held.push(last);
                self.set_state(CprState::Esc);
                None
            }
            Step::Invalid => {
                out.extend_from_slice(&self.held);
                self.reset_ground();
                None
            }
            Step::Complete => {
                let parsed = parse_reply(&self.held);
                self.reset_ground();
                Some(parsed)
            }
        }
    }

    /// Feed one byte while the next expected reply belongs to a shell or application query. The
    /// byte is already forwarded to the pty; this only tracks the reply boundary.
    fn push_shell(&mut self, byte: u8) -> bool {
        match step(self.state(), byte) {
            Step::Continue(next) => {
                self.set_state(next);
                false
            }
            Step::RestartEsc => {
                self.set_state(CprState::Esc);
                false
            }
            Step::Invalid => {
                self.set_state(CprState::Ground);
                false
            }
            Step::Complete => {
                self.reset_ground();
                true
            }
        }
    }
}

fn parse_reply(bytes: &[u8]) -> (u16, u16) {
    let text = std::str::from_utf8(bytes).expect("digits and ASCII punctuation");
    let body = text
        .strip_prefix("\x1b[")
        .and_then(|body| body.strip_suffix('R'))
        .expect("reply shape checked by the state machine");
    let mut parts = body.split(';');
    let row = parts
        .next()
        .and_then(|part| part.parse::<u32>().ok())
        .unwrap_or(0);
    let col = parts
        .next()
        .and_then(|part| part.parse::<u32>().ok())
        .unwrap_or(0);
    (
        row.min(u32::from(u16::MAX)) as u16,
        col.min(u32::from(u16::MAX)) as u16,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal(rows: u16, cols: u16) -> TerminalState<Vec<u8>> {
        TerminalState::new(Vec::new(), rows, cols)
    }

    fn reply_anchor(terminal: &mut TerminalState<Vec<u8>>, row: u16, col: u16) {
        let reply = format!("\x1b[{};{}R", row + 1, col + 1);
        assert!(terminal.filter_input(reply.as_bytes()).is_empty());
        assert!(terminal.take_anchor_ready());
    }

    fn write_tracked(terminal: &mut TerminalState<Vec<u8>>, bytes: &[u8]) {
        terminal.write_all(bytes).expect("write");
    }

    #[test]
    fn scanner_finds_split_and_repeated_queries() {
        let mut scanner = QueryScanner::default();
        assert_eq!(scanner.feed(b"abc\x1b["), 0);
        assert_eq!(scanner.feed(b"6nxyz"), 1);
        assert_eq!(scanner.feed(b"\x1b[6n\x1b[6n"), 2);
        assert_eq!(scanner.feed(b"\x1b[?6n"), 0);
    }

    #[test]
    fn scanner_accepts_canonical_parameters_and_ignores_strings() {
        let mut scanner = QueryScanner::default();
        assert_eq!(scanner.feed(b"\x1b[06n"), 1);
        assert_eq!(scanner.feed(b"\x1b[6;1n"), 1);
        assert_eq!(scanner.feed(b"\x1b[6;n"), 1);
        assert_eq!(scanner.feed(b"\x1b]2;title without a query\x07"), 0);
    }

    #[test]
    fn shell_query_replies_are_forwarded_and_anchor_replies_are_consumed() {
        let mut terminal = terminal(12, 80);
        terminal.write_shell(b"\x1b[6n").unwrap();
        terminal.begin_prompt_anchor().unwrap();
        let forwarded = terminal.filter_input(b"\x1b[3;7R");
        assert_eq!(forwarded, b"\x1b[3;7R");
        assert!(!terminal.take_anchor_ready());
        assert!(terminal.filter_input(b"\x1b[4;5R").is_empty());
        assert!(terminal.take_anchor_ready());
    }

    #[test]
    fn anchor_query_waits_for_the_reply_and_replays_buffered_output() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        write_tracked(&mut terminal, b"hello\nworld");
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::PendingAnchor));
        reply_anchor(&mut terminal, 4, 0);
        assert_eq!(terminal.repaint_offset(1), Ok(1));
    }

    #[test]
    fn cursor_on_the_first_input_row_is_safe() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        reply_anchor(&mut terminal, 4, 0);
        write_tracked(&mut terminal, b" IN> ");
        assert_eq!(terminal.repaint_offset(1), Ok(0));
        assert_eq!(terminal.repaint_offset(2), Ok(0));
    }

    #[test]
    fn cursor_below_the_first_input_row_reports_the_row_offset() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        reply_anchor(&mut terminal, 4, 0);
        write_tracked(&mut terminal, b" IN> ");
        write_tracked(&mut terminal, &[b'Z'; 100]);
        assert_eq!(terminal.repaint_offset(1), Ok(1));
        assert_eq!(terminal.repaint_offset(2), Ok(1));
    }

    #[test]
    fn emoji_clusters_advance_by_terminal_cell_width() {
        for (text, expected_below) in [("👍🏽", 0), ("👨‍👩‍👧‍👦", 0), ("👩‍💻", 0), ("❤️", 0), ("中", 0)]
        {
            let mut terminal = terminal(12, 80);
            terminal.begin_prompt_anchor().unwrap();
            reply_anchor(&mut terminal, 4, 0);
            write_tracked(&mut terminal, b" IN> ");
            write_tracked(&mut terminal, text.as_bytes());
            let remainder = 80 - 5 - 2;
            write_tracked(&mut terminal, &vec![b'Z'; remainder]);
            assert_eq!(
                terminal.repaint_offset(1),
                Ok(expected_below),
                "text {text:?}"
            );
        }
    }

    #[test]
    fn split_grapheme_clusters_keep_the_cursor_row() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        reply_anchor(&mut terminal, 4, 0);
        write_tracked(&mut terminal, b" IN> ");
        write_tracked(&mut terminal, &[b'Z'; 72]);
        write_tracked(&mut terminal, "👨".as_bytes());
        write_tracked(&mut terminal, "\u{200d}👩‍👧‍👦".as_bytes());
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn scrolled_prompt_reports_the_header_out_of_view() {
        let mut terminal = terminal(4, 20);
        terminal.begin_prompt_anchor().unwrap();
        reply_anchor(&mut terminal, 2, 0);
        write_tracked(&mut terminal, b"line\nline\nline\nline\nline\nline");
        assert_eq!(
            terminal.repaint_offset(1),
            Err(RepaintBlock::HeaderAboveViewport)
        );
    }

    #[test]
    fn alternate_screen_blocks_repaints() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        reply_anchor(&mut terminal, 4, 0);
        write_tracked(&mut terminal, b"\x1b[?1049h");
        assert_eq!(
            terminal.repaint_offset(1),
            Err(RepaintBlock::AlternateScreen)
        );
        write_tracked(&mut terminal, b"\x1b[?1049l");
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn header_rows_removed_above_the_prompt_keep_the_anchor_in_step() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        write_tracked(&mut terminal, b"\x1b[3A\x1b[1M\x1b[2B");
        terminal.note_paint(0);
        reply_anchor(&mut terminal, 4, 0);
        write_tracked(&mut terminal, b" IN> ");
        write_tracked(&mut terminal, &[b'Z'; 100]);
        assert_eq!(terminal.repaint_offset(1), Ok(1));
    }

    #[test]
    fn expired_older_shell_query_keeps_the_anchor() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        terminal.pending.push_front(PendingQuery {
            owner: QueryOwner::Shell,
            deadline: Instant::now(),
        });
        assert!(terminal.expire_at(Instant::now()).unwrap().is_empty());
        let reply = b"\x1b[4;1R";
        assert!(terminal.filter_input(reply).is_empty());
        assert!(terminal.take_anchor_ready());
    }

    #[test]
    fn expired_anchor_disables_tracking_until_resize() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        let deadline = Instant::now() + QUERY_TIMEOUT + Duration::from_millis(1);
        assert!(terminal.expire_at(deadline).unwrap().is_empty());
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::Untracked));
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::Untracked));
        terminal.resize(12, 80).unwrap();
        terminal.begin_prompt_anchor().unwrap();
        reply_anchor(&mut terminal, 4, 0);
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn user_bytes_around_an_anchor_reply_are_forwarded() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        terminal.write_shell(b"\x1b[6n").unwrap();
        let forwarded = terminal.filter_input(b"ab\x1b[A\x1b[4;1Rcd");
        assert_eq!(forwarded, b"ab\x1b[Acd");
        assert!(terminal.take_anchor_ready());
        let forwarded = terminal.filter_input(b"\x1b[4;5R");
        assert_eq!(forwarded, b"\x1b[4;5R");
    }

    #[test]
    fn stopping_tracking_invalidates_the_anchor() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        reply_anchor(&mut terminal, 4, 0);
        terminal.stop_tracking().unwrap();
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::Untracked));
    }

    #[test]
    fn refresh_anchor_holds_signal_bytes_until_the_reply_arrives() {
        let mut terminal = terminal(12, 80);
        assert!(terminal.begin_refresh_anchor().unwrap());
        let query_end = terminal.output.len();
        terminal.write_all(b" body").unwrap();
        assert_eq!(terminal.output.len(), query_end);
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::PendingAnchor));

        let reply = b"\x1b[5;1R";
        assert!(terminal.filter_input(reply).is_empty());
        assert_eq!(terminal.take_refresh_reply(), Some((4, 0)));
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::PendingAnchor));

        terminal.write_direct(b"\x1b[1X").unwrap();
        terminal.complete_refresh(3).unwrap();
        assert_eq!(&terminal.output[query_end..], b"\x1b[1X body");
        assert!(terminal.take_anchor_ready());
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn refresh_anchor_timeout_forwards_held_bytes_and_disables_repaints() {
        let mut terminal = terminal(12, 80);
        terminal.begin_refresh_anchor().unwrap();
        let query_end = terminal.output.len();
        terminal.write_all(b" body").unwrap();
        let deadline = Instant::now() + QUERY_TIMEOUT + Duration::from_millis(1);
        assert!(terminal.expire_at(deadline).unwrap().is_empty());
        assert!(terminal.take_refresh_failed());
        assert_eq!(&terminal.output[query_end..], b" body");
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::Untracked));
        assert_eq!(terminal.take_refresh_reply(), None);
    }

    #[test]
    fn stopping_or_resizing_a_refresh_anchor_forwards_its_held_bytes() {
        let mut terminal = terminal(12, 80);
        terminal.begin_refresh_anchor().unwrap();
        let query_end = terminal.output.len();
        terminal.write_all(b" body").unwrap();
        terminal.stop_tracking().unwrap();
        assert_eq!(&terminal.output[query_end..], b" body");
        assert_eq!(terminal.take_refresh_reply(), None);

        terminal.begin_refresh_anchor().unwrap();
        let query_end = terminal.output.len();
        terminal.write_all(b" more").unwrap();
        terminal.resize(12, 60).unwrap();
        assert_eq!(&terminal.output[query_end..], b" more");
        assert_eq!(terminal.take_refresh_reply(), None);
    }

    #[test]
    fn a_new_prompt_anchor_flushes_unfinished_refresh_bytes() {
        let mut terminal = terminal(12, 80);
        terminal.begin_refresh_anchor().unwrap();
        let query_end = terminal.output.len();
        terminal.write_all(b" body").unwrap();
        terminal.begin_prompt_anchor().unwrap();
        assert!(terminal.output[query_end..].starts_with(b" body"));
        // The abandoned refresh query and the new prompt query are answered in order.
        assert!(terminal.filter_input(b"\x1b[3;1R").is_empty());
        assert!(!terminal.take_anchor_ready());
        assert!(terminal.filter_input(b"\x1b[4;1R").is_empty());
        assert!(terminal.take_anchor_ready());
    }

    #[test]
    fn refresh_at_keeps_the_reported_column_auto_wrap_and_cursor_offset() {
        let mut terminal = terminal(12, 80);
        assert!(terminal.begin_refresh_anchor().unwrap());
        terminal.write_all(b"\x1b[1B").unwrap();
        assert!(terminal.filter_input(b"\x1b[4;6R").is_empty());
        assert_eq!(terminal.take_refresh_reply(), Some((3, 5)));
        terminal.complete_refresh_at(2, 5, false, true).unwrap();
        assert!(!terminal.auto_wrap());
        assert_eq!(terminal.prompt_screen_row(), Some(2));
        // The held down move is one row below the prompt row, at the reported cursor column.
        assert_eq!(terminal.repaint_offset(1), Ok(1));
        assert_eq!(terminal.cursor_col(), 5);
    }

    #[test]
    fn auto_wrap_follows_the_tracked_terminal_mode_across_refresh() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        reply_anchor(&mut terminal, 4, 0);
        terminal.write_shell(b"\x1b[?7l").unwrap();
        assert!(!terminal.auto_wrap());
        terminal.resize(12, 60).unwrap();
        assert!(!terminal.auto_wrap());
        assert!(terminal.begin_refresh_anchor().unwrap());
        assert!(terminal.filter_input(b"\x1b[4;1R").is_empty());
        terminal.complete_refresh_at(3, 0, false, false).unwrap();
        assert!(!terminal.auto_wrap());
    }
}
