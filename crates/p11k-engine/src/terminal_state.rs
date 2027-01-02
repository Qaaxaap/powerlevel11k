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
//! pty unchanged. Only one prompt anchor query is outstanding at a time because replies carry no
//! query id. A prompt that starts while a query is pending or being discarded stays unanchored.
//! A query timeout loses in-place refreshes for that prompt; the next prompt tries again.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::time::{Duration, Instant};

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use vte::{Params, Parser, Perform};

const QUERY: &[u8] = b"\x1b[6n";
const QUERY_TIMEOUT: Duration = Duration::from_secs(1);
/// How long after an anchor timeout the engine still discards a late cursor-position reply.
const STALE_ANCHOR_GRACE: Duration = Duration::from_millis(500);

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
    next_generation: u64,
    pending: VecDeque<PendingQuery>,
    queries: QueryScanner,
    filter: ResponseFilter,
    stale_filter: ResponseFilter,
    stale_anchor_deadline: Option<Instant>,
    warned_timeout: bool,
    pending_paint_end: Option<usize>,
}

enum ScreenState {
    Unanchored,
    Waiting {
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
            next_generation: 0,
            pending: VecDeque::new(),
            queries: QueryScanner::default(),
            filter: ResponseFilter::default(),
            stale_filter: ResponseFilter::default(),
            stale_anchor_deadline: None,
            warned_timeout: false,
            pending_paint_end: None,
        }
    }

    /// Send a cursor-position query at the first input row and start collecting the prompt's
    /// output until the reply arrives. Call immediately after a prompt-ready signal, before the
    /// header paint and before forwarding the bytes that follow the signal.
    pub(crate) fn begin_prompt_anchor(&mut self) -> io::Result<()> {
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;
        self.anchor_bytes.clear();
        self.anchor_ready = false;
        self.pending_paint_end = None;
        let anchor_pending = self
            .pending
            .iter()
            .any(|query| matches!(query.owner, QueryOwner::Anchor(_)));
        if anchor_pending || self.stale_anchor_deadline.is_some() {
            self.screen = ScreenState::Unanchored;
            return Ok(());
        }
        self.screen = ScreenState::Waiting { generation };
        self.pending.push_back(PendingQuery {
            owner: QueryOwner::Anchor(generation),
            deadline: Instant::now() + QUERY_TIMEOUT,
        });
        self.output.write_all(QUERY)?;
        self.output.flush()
    }

    /// Stop tracking after the prompt leaves the editable phase.
    pub(crate) fn stop_tracking(&mut self) {
        self.screen = ScreenState::Unanchored;
        self.anchor_bytes.clear();
        self.anchor_ready = false;
        self.pending_paint_end = None;
    }

    /// Update the terminal size and drop any state that depended on the old layout.
    pub(crate) fn resize(&mut self, rows: u16, cols: u16) {
        self.rows = rows.max(1);
        self.cols = cols.max(1);
        self.stop_tracking();
        self.warned_timeout = false;
    }

    /// Record that a header paint finished. While the anchor is pending the paint ends at the
    /// prompt's first input row, so that cursor position becomes the anchor. While tracking, the
    /// painted cursor offset stays `below` rows below the new prompt row.
    pub(crate) fn note_paint(&mut self, below: usize) {
        match &mut self.screen {
            ScreenState::Waiting { .. } => {
                self.pending_paint_end = Some(self.anchor_bytes.len());
            }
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
                ScreenState::Waiting { .. } => RepaintBlock::PendingAnchor,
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
        let stale = self
            .stale_anchor_deadline
            .map(|deadline| deadline.saturating_duration_since(now));
        self.pending
            .iter()
            .map(|query| query.deadline.saturating_duration_since(now))
            .chain(stale)
            .min()
    }

    /// Drop pending query expectations whose reply never arrived and return any held input bytes
    /// that must still be forwarded to the pty.
    pub(crate) fn expire(&mut self) -> Vec<u8> {
        self.expire_at(Instant::now())
    }

    fn expire_at(&mut self, now: Instant) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(front) = self.pending.front() {
            if front.deadline > now {
                break;
            }
            let owner = front.owner;
            self.pending.pop_front();
            if matches!(owner, QueryOwner::Anchor(_)) {
                // Bytes held for the timed-out anchor are a partial cursor-position reply and
                // must not be forwarded to the pty as keyboard input. Keep the partial state so
                // a reply split across the timeout is still consumed and discarded.
                self.stale_filter = std::mem::take(&mut self.filter);
                if matches!(
                    self.screen,
                    ScreenState::Waiting { generation } if generation == match owner {
                        QueryOwner::Anchor(generation) => generation,
                        QueryOwner::Shell => unreachable!(),
                    }
                ) {
                    if !self.warned_timeout {
                        log::warn!(
                            "terminal did not answer the prompt cursor query; in-place header refreshes are disabled for this prompt"
                        );
                        self.warned_timeout = true;
                    }
                    self.stop_tracking();
                }
                self.pending
                    .retain(|query| matches!(query.owner, QueryOwner::Shell));
                self.stale_anchor_deadline = Some(now + STALE_ANCHOR_GRACE);
                break;
            }
            self.filter.cancel_into(&mut out);
        }
        self.expire_stale(now, &mut out);
        out
    }

    fn expire_stale(&mut self, now: Instant, out: &mut Vec<u8>) {
        if self
            .stale_anchor_deadline
            .is_none_or(|deadline| deadline > now)
        {
            return;
        }
        self.stale_anchor_deadline = None;
        let held = std::mem::take(&mut self.stale_filter.held);
        self.stale_filter.reset_ground();
        if held == [b'\x1b'] {
            self.route_input_byte(b'\x1b', out);
        }
    }

    /// Feed the pty's output through the query scanner and terminal model.
    pub(crate) fn write_shell(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.scan_shell_queries(bytes);
        self.write_all(bytes)
    }

    fn scan_shell_queries(&mut self, bytes: &[u8]) {
        let found = self.queries.feed(bytes);
        let now = Instant::now();
        for _ in 0..found {
            self.pending.push_back(PendingQuery {
                owner: QueryOwner::Shell,
                deadline: now + QUERY_TIMEOUT,
            });
        }
    }

    /// Route terminal input through the pending-query reply filter. Return the bytes that must be
    /// forwarded to the pty; replies to the engine's own anchor query are consumed.
    pub(crate) fn filter_input(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.filter_input_at(bytes, Instant::now())
    }

    fn filter_input_at(&mut self, bytes: &[u8], now: Instant) -> Vec<u8> {
        let mut forwarded = Vec::with_capacity(bytes.len());
        self.expire_stale(now, &mut forwarded);
        if self.stale_anchor_deadline.is_none() && self.pending.is_empty() {
            self.filter.reset();
            forwarded.extend_from_slice(bytes);
            return forwarded;
        }
        for &byte in bytes {
            if self.stale_anchor_deadline.is_some() {
                let mut passthrough = Vec::new();
                if self
                    .stale_filter
                    .push_anchor(byte, &mut passthrough)
                    .is_some()
                {
                    self.stale_anchor_deadline = None;
                    self.stale_filter.reset();
                } else {
                    for byte in passthrough {
                        self.route_input_byte(byte, &mut forwarded);
                    }
                }
                continue;
            }
            self.route_input_byte(byte, &mut forwarded);
        }
        forwarded
    }

    fn route_input_byte(&mut self, byte: u8, forwarded: &mut Vec<u8>) {
        let anchor_front = matches!(
            self.pending.front().map(|query| query.owner),
            Some(QueryOwner::Anchor(_))
        );
        if anchor_front {
            if let Some((row, col)) = self.filter.push_anchor(byte, forwarded) {
                let query = self.pending.pop_front().expect("front query exists");
                if let QueryOwner::Anchor(generation) = query.owner
                    && matches!(
                        self.screen,
                        ScreenState::Waiting { generation: waiting } if waiting == generation
                    )
                {
                    self.finish_anchor(generation, row, col);
                }
            }
        } else {
            forwarded.push(byte);
            if !self.pending.is_empty() && self.filter.push_shell(byte) {
                self.pending.pop_front();
            }
        }
    }

    fn finish_anchor(&mut self, generation: u64, row: u16, col: u16) {
        if !matches!(
            self.screen,
            ScreenState::Waiting { generation: waiting } if waiting == generation
        ) {
            return;
        }
        let rows = self.rows.max(1);
        let cols = self.cols.max(1);
        let row = row.saturating_sub(1).min(rows - 1);
        let col = col.saturating_sub(1).min(cols - 1);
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
        self.output.write_all(buf)?;
        match &mut self.screen {
            ScreenState::Waiting { .. } => self.anchor_bytes.extend_from_slice(buf),
            ScreenState::Tracking {
                processor, model, ..
            } => processor.advance(&mut **model, buf),
            ScreenState::Unanchored => {}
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
        reply_anchor_at(terminal, row, col, Instant::now());
    }

    fn reply_anchor_at(terminal: &mut TerminalState<Vec<u8>>, row: u16, col: u16, now: Instant) {
        let reply = format!("\x1b[{};{}R", row + 1, col + 1);
        assert!(terminal.filter_input_at(reply.as_bytes(), now).is_empty());
        assert!(terminal.take_anchor_ready());
    }

    fn anchor_query_count(terminal: &TerminalState<Vec<u8>>) -> usize {
        terminal
            .output
            .windows(QUERY.len())
            .filter(|window| *window == QUERY)
            .count()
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
        let remainder = 80 - 5 - 2 + 1;
        for text in ["👍🏽", "👨‍👩‍👧‍👦", "👩‍💻", "❤️", "中"] {
            let mut terminal = terminal(12, 80);
            terminal.begin_prompt_anchor().unwrap();
            reply_anchor(&mut terminal, 4, 0);
            write_tracked(&mut terminal, b" IN> ");
            write_tracked(&mut terminal, text.as_bytes());
            write_tracked(&mut terminal, &vec![b'Z'; remainder]);
            assert_eq!(terminal.repaint_offset(1), Ok(1), "text {text:?}");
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
        assert!(terminal.expire_at(Instant::now()).is_empty());
        let reply = b"\x1b[4;1R";
        assert!(terminal.filter_input(reply).is_empty());
        assert!(terminal.take_anchor_ready());
    }

    #[test]
    fn prompt_output_is_written_while_the_anchor_is_pending() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        write_tracked(&mut terminal, b"prompt");
        let mut expected = QUERY.to_vec();
        expected.extend_from_slice(b"prompt");
        assert_eq!(terminal.output, expected);
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::PendingAnchor));
        reply_anchor(&mut terminal, 4, 0);
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn expired_anchor_disables_only_the_current_prompt() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        write_tracked(&mut terminal, b"prompt");
        let base = Instant::now();
        let deadline = base + QUERY_TIMEOUT + Duration::from_millis(100);
        assert!(terminal.expire_at(deadline).is_empty());
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::Untracked));
        assert!(terminal.output.ends_with(b"prompt"));
        assert_eq!(anchor_query_count(&terminal), 1);
        assert!(terminal.next_timeout().is_some());

        let after = deadline + STALE_ANCHOR_GRACE + Duration::from_millis(1);
        assert!(terminal.expire_at(after).is_empty());
        assert!(terminal.next_timeout().is_none());
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 2);
        reply_anchor_at(&mut terminal, 4, 0, after);
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn late_anchor_reply_after_timeout_is_discarded() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        let base = Instant::now();
        let deadline = base + QUERY_TIMEOUT + Duration::from_millis(100);
        assert!(terminal.expire_at(deadline).is_empty());
        assert!(terminal.next_timeout().is_some());

        let now = deadline + Duration::from_millis(100);
        assert_eq!(terminal.filter_input_at(b"ab", now), b"ab");
        assert!(terminal.filter_input_at(b"\x1b[4;1R", now).is_empty());
        assert!(!terminal.take_anchor_ready());
        assert!(terminal.next_timeout().is_none());
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 2);
        reply_anchor_at(&mut terminal, 4, 0, now);
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn split_late_anchor_reply_is_discarded() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        let base = Instant::now();
        let deadline = base + QUERY_TIMEOUT + Duration::from_millis(100);
        assert!(terminal.expire_at(deadline).is_empty());
        assert!(terminal.next_timeout().is_some());

        let now = deadline + Duration::from_millis(100);
        assert!(terminal.filter_input_at(b"\x1b[4;", now).is_empty());
        assert!(terminal.filter_input_at(b"1R", now).is_empty());
        assert!(!terminal.take_anchor_ready());
        assert_eq!(terminal.filter_input_at(b"x", now), b"x");
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 2);
        reply_anchor_at(&mut terminal, 4, 0, now);
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn anchor_reply_split_across_the_timeout_is_discarded() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        let base = Instant::now();
        let deadline = base + QUERY_TIMEOUT + Duration::from_millis(100);
        assert!(
            terminal
                .filter_input_at(b"\x1b[4;", deadline - Duration::from_millis(50))
                .is_empty()
        );
        assert!(terminal.expire_at(deadline).is_empty());

        let now = deadline + Duration::from_millis(100);
        assert!(terminal.filter_input_at(b"1R", now).is_empty());
        assert!(!terminal.take_anchor_ready());
        assert!(terminal.next_timeout().is_none());
        assert_eq!(terminal.filter_input_at(b"x", now), b"x");
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 2);
        reply_anchor_at(&mut terminal, 4, 0, now);
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn stale_partial_anchor_reply_is_dropped_at_grace_expiry() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        let base = Instant::now();
        let deadline = base + QUERY_TIMEOUT + Duration::from_millis(100);
        assert!(terminal.expire_at(deadline).is_empty());

        let now = deadline + Duration::from_millis(100);
        assert!(terminal.filter_input_at(b"\x1b[4;1", now).is_empty());
        let after = deadline + STALE_ANCHOR_GRACE + Duration::from_millis(1);
        assert!(terminal.expire_at(after).is_empty());
        assert!(terminal.next_timeout().is_none());
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 2);
        assert_eq!(
            terminal.filter_input_at(b"x", after + Duration::from_millis(10)),
            b"x"
        );
        reply_anchor_at(&mut terminal, 4, 0, after + Duration::from_millis(10));
    }

    #[test]
    fn lone_escape_after_timeout_is_forwarded_at_grace_expiry() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        let base = Instant::now();
        let deadline = base + QUERY_TIMEOUT + Duration::from_millis(100);
        assert!(terminal.expire_at(deadline).is_empty());

        assert!(
            terminal
                .filter_input_at(b"\x1b", deadline + Duration::from_millis(100))
                .is_empty()
        );
        let after = deadline + STALE_ANCHOR_GRACE + Duration::from_millis(1);
        assert_eq!(terminal.expire_at(after), b"\x1b");
        assert!(terminal.next_timeout().is_none());
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 2);
        reply_anchor_at(&mut terminal, 4, 0, after);
    }

    #[test]
    fn escape_then_command_key_during_grace_is_forwarded() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        let base = Instant::now();
        let deadline = base + QUERY_TIMEOUT + Duration::from_millis(100);
        assert!(terminal.expire_at(deadline).is_empty());

        let now = deadline + Duration::from_millis(100);
        assert!(terminal.filter_input_at(b"\x1b", now).is_empty());
        assert_eq!(
            terminal.filter_input_at(b"k", now + Duration::from_millis(10)),
            b"\x1bk"
        );
        assert!(
            terminal
                .filter_input_at(b"\x1b[4;1R", now + Duration::from_millis(20))
                .is_empty()
        );
        assert!(!terminal.take_anchor_ready());
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 2);
        reply_anchor_at(&mut terminal, 4, 0, now + Duration::from_millis(20));
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn a_new_anchor_after_resize_waits_out_stale_state() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        let base = Instant::now();
        let deadline = base + QUERY_TIMEOUT + Duration::from_millis(100);
        assert!(
            terminal
                .filter_input_at(b"\x1b[4;", deadline - Duration::from_millis(50))
                .is_empty()
        );
        assert!(terminal.expire_at(deadline).is_empty());
        assert!(terminal.next_timeout().is_some());

        terminal.resize(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 1);
        let after = deadline + STALE_ANCHOR_GRACE + Duration::from_millis(1);
        assert!(terminal.expire_at(after).is_empty());
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 2);
        reply_anchor_at(&mut terminal, 4, 0, after);
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn new_prompt_while_an_anchor_is_pending_stays_unanchored_and_shows_output() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        write_tracked(&mut terminal, b"old");
        terminal.begin_prompt_anchor().unwrap();
        write_tracked(&mut terminal, b"new");
        assert_eq!(anchor_query_count(&terminal), 1);
        assert!(terminal.output.ends_with(b"oldnew"));
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::Untracked));

        let now = Instant::now() + Duration::from_millis(10);
        assert!(terminal.filter_input_at(b"\x1b[4;1R", now).is_empty());
        assert!(!terminal.take_anchor_ready());
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 2);
        reply_anchor_at(&mut terminal, 4, 0, now);
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn new_prompt_during_stale_grace_stays_unanchored_and_shows_output() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        let base = Instant::now();
        let deadline = base + QUERY_TIMEOUT + Duration::from_millis(100);
        assert!(terminal.expire_at(deadline).is_empty());
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 1);
        write_tracked(&mut terminal, b"prompt");
        assert!(terminal.output.ends_with(b"prompt"));
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::Untracked));

        let during = deadline + Duration::from_millis(100);
        assert!(terminal.filter_input_at(b"\x1b[4;1R", during).is_empty());
        assert!(!terminal.take_anchor_ready());
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 2);
        reply_anchor_at(&mut terminal, 4, 0, during);
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn old_anchor_timeout_while_untracked_does_not_disable_tracking() {
        let mut terminal = terminal(12, 80);
        let base = Instant::now();
        terminal.begin_prompt_anchor().unwrap();
        terminal.stop_tracking();
        let deadline = base + QUERY_TIMEOUT + Duration::from_millis(100);
        assert!(terminal.expire_at(deadline).is_empty());
        let after = deadline + STALE_ANCHOR_GRACE + Duration::from_millis(1);
        assert!(terminal.expire_at(after).is_empty());
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(anchor_query_count(&terminal), 2);
        reply_anchor_at(&mut terminal, 4, 0, after);
        assert_eq!(terminal.repaint_offset(1), Ok(0));
    }

    #[test]
    fn prompt_output_survives_a_second_timeout_on_a_later_prompt() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        let base = Instant::now();
        let deadline = base + QUERY_TIMEOUT + Duration::from_millis(100);
        assert!(terminal.expire_at(deadline).is_empty());
        assert!(terminal.output.ends_with(QUERY));
        terminal.begin_prompt_anchor().unwrap();
        write_tracked(&mut terminal, b"prompt");
        let next_base = Instant::now();
        let next_deadline = next_base + QUERY_TIMEOUT + Duration::from_millis(100);
        assert!(terminal.expire_at(next_deadline).is_empty());
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::Untracked));
        assert!(terminal.output.ends_with(b"prompt"));
        assert_eq!(
            terminal
                .output
                .windows(6)
                .filter(|window| *window == b"prompt")
                .count(),
            1
        );
    }

    #[test]
    fn shell_query_is_scanned_across_write_shell_chunks_after_tracking() {
        let mut terminal = terminal(12, 80);
        terminal.begin_prompt_anchor().unwrap();
        reply_anchor(&mut terminal, 4, 0);
        terminal.write_shell(b"\x1b[").unwrap();
        terminal.write_shell(b"6n").unwrap();
        assert!(
            terminal
                .output
                .windows(4)
                .any(|window| window == b"\x1b[6n")
        );
        assert_eq!(terminal.pending.len(), 1);
    }

    #[test]
    fn anchor_query_is_flushed_before_prompt_output() {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        struct FlushWriter {
            bytes: Rc<RefCell<Vec<u8>>>,
            visible: Rc<Cell<usize>>,
        }
        impl Write for FlushWriter {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.bytes.borrow_mut().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                self.visible.set(self.bytes.borrow().len());
                Ok(())
            }
        }

        let bytes = Rc::new(RefCell::new(Vec::new()));
        let visible = Rc::new(Cell::new(0));
        let mut terminal = TerminalState::new(
            FlushWriter {
                bytes: Rc::clone(&bytes),
                visible: Rc::clone(&visible),
            },
            12,
            80,
        );
        terminal.begin_prompt_anchor().unwrap();
        assert_eq!(visible.get(), QUERY.len());
        terminal.write_shell(b"prompt").unwrap();
        terminal.flush().unwrap();
        let output = bytes.borrow();
        assert_eq!(visible.get(), output.len());
        assert!(output.starts_with(QUERY));
        assert!(output.ends_with(b"prompt"));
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
        terminal.stop_tracking();
        assert_eq!(terminal.repaint_offset(1), Err(RepaintBlock::Untracked));
    }
}
