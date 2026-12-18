//! Prompt lifecycle and in-place header refresh.
//!
//! The engine may repaint the header only while the cursor is on the input line. A command
//! running in the foreground, terminal replies, and a prompt that is still being prepared all
//! leave the cursor elsewhere or move the rows under the header, so the refresh state tracks
//! those phases. When a refresh changes the header row count, the shell must reserve rows again
//! through a new ack before the header can be painted.

use std::path::{Path, PathBuf};

use crate::escape::{BEL, ESC};
use crate::render::RenderedPrompt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PromptState {
    /// A command is running or a prompt request is being prepared.
    Running,
    /// The prompt is visible and the input line is empty.
    Prompt,
    /// The prompt is visible and the user has typed something.
    Typing,
}

impl PromptState {
    fn at_prompt(self) -> bool {
        matches!(self, Self::Prompt | Self::Typing)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SignalAction {
    /// Paint the header that was acknowledged for this generation.
    Paint(RenderedPrompt),
    /// A redraw of the same generation, such as Ctrl-L or `zle reset-prompt`.
    Refresh,
    /// A stale or unknown generation; leave the screen alone.
    Ignore,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RefreshOutcome {
    /// The header was re-rendered with the same row count and may be painted in place.
    Painted(RenderedPrompt),
    /// The new layout reserves a different number of rows; wait for a new prompt ack.
    NeedsHandshake {
        current_rows: usize,
        rendered_rows: usize,
    },
    /// The prompt is not on screen or there is no current prompt to refresh.
    Skipped,
}

#[derive(Clone)]
struct CurrentPrompt {
    generation: u64,
    cwd: PathBuf,
    header_rows: usize,
}

pub(crate) struct PromptRefresh {
    state: PromptState,
    pending: Option<(u64, RenderedPrompt)>,
    last: Option<(u64, RenderedPrompt)>,
    current: Option<CurrentPrompt>,
    /// Working directory of the last prompt whose command line was submitted (Enter) or
    /// interrupted (Ctrl-C). `same-dir` compares the next prompt's directory with it, matching
    /// p10k's line-finish bookkeeping. A prompt re-request before that (pwsh F12/resize, bash +
    /// ble.sh startup re-prompt) leaves it unchanged.
    last_prompt_cwd: Option<PathBuf>,
    /// Working directory of the prompt currently being requested or displayed, including when
    /// its ack failed and the shell shows the fallback prompt. A command-submitted event or a
    /// fallback Enter/Ctrl-C copies it into `last_prompt_cwd`.
    current_prompt_cwd: Option<PathBuf>,
    /// Generation of the current prompt request, used to ignore stale command events.
    current_generation: Option<u64>,
    /// The shell reports real command submission (preexec/accept events). When true, Enter does
    /// not advance `last_prompt_cwd`; the `c` announce event does. Plain bash, which has no
    /// preexec hook, keeps the Enter fallback.
    shell_events: bool,
    /// The header currently painted on the screen. Reflow rows are computed from this snapshot
    /// and the current terminal width at paint time, so rapid resizes cannot clear by a stale
    /// row count.
    painted: Option<RenderedPrompt>,
    input: InputTracker,
}

impl PromptRefresh {
    pub(crate) fn new() -> Self {
        Self {
            state: PromptState::Running,
            pending: None,
            last: None,
            current: None,
            last_prompt_cwd: None,
            current_prompt_cwd: None,
            current_generation: None,
            shell_events: false,
            painted: None,
            input: InputTracker::new(),
        }
    }

    pub(crate) fn last_prompt_cwd(&self) -> Option<&Path> {
        self.last_prompt_cwd.as_deref()
    }

    pub(crate) fn at_prompt(&self) -> bool {
        self.state.at_prompt()
    }

    /// Clear the previous prompt before rendering a new request. A signal from the old prompt
    /// must not paint it after the shell has started replacing it. `cwd` is remembered as the
    /// current prompt's directory even if its ack fails and the shell prints a fallback prompt.
    pub(crate) fn begin_request(&mut self, generation: u64, cwd: &Path) {
        self.state = PromptState::Running;
        self.current_prompt_cwd = Some(cwd.to_path_buf());
        self.current_generation = Some(generation);
        self.pending = None;
        self.last = None;
        self.current = None;
        self.input = InputTracker::new();
    }

    pub(crate) fn set_shell_events(&mut self, enabled: bool) {
        self.shell_events = enabled;
    }

    /// The shell's preexec hook reported that this prompt's command started. Advance the
    /// `same-dir` comparison now; a prompt re-request before this event (pwsh F12, bash + ble.sh
    /// startup) leaves the previous directory alone. Stale generations are ignored.
    pub(crate) fn record_command_submitted(&mut self, generation: u64) {
        if self.current_generation != Some(generation) {
            return;
        }
        if let Some(cwd) = self.current_prompt_cwd.clone() {
            self.last_prompt_cwd = Some(cwd);
        }
    }

    /// Record a successful ack. The header stays pending until the shell prints the prompt signal
    /// that reserves its rows; the same header remains available for in-place redraws. The cwd
    /// used by `same-dir` advances when the command line finishes, not here, so a redraw or a
    /// bash + ble.sh startup re-request does not change the fold decision.
    pub(crate) fn record_ack(
        &mut self,
        generation: u64,
        cwd: &Path,
        rendered: Option<RenderedPrompt>,
    ) {
        self.state = PromptState::Running;
        let Some(rendered) = rendered else {
            self.pending = None;
            self.last = None;
            self.current = None;
            return;
        };
        let header_rows = rendered.header_rows;
        self.current = Some(CurrentPrompt {
            generation,
            cwd: cwd.to_path_buf(),
            header_rows,
        });
        self.last = Some((generation, rendered.clone()));
        self.pending = Some((generation, rendered));
    }

    /// Record a failed ack. The shell still displays its fallback prompt; its directory is
    /// recorded when Enter or Ctrl-C finishes that line, like a prompt with an ack. Recording it
    /// here would treat a redraw/re-request before the line finishes as the next prompt.
    pub(crate) fn ack_failed(&mut self) {
        self.state = PromptState::Running;
        self.pending = None;
        self.last = None;
        self.current = None;
        self.painted = None;
    }

    /// Record the header that was just painted. A later paint computes reflow from this snapshot.
    pub(crate) fn record_paint(&mut self, rendered: &RenderedPrompt) {
        self.painted = Some(rendered.clone());
    }

    /// Rows to remove above the new header before painting it. The previous header occupies
    /// physical rows at `columns` after reflow; the new header covers `new_header_rows` of them.
    /// Removing the rest keeps a height change from leaving rows above the header or erasing rows
    /// the new header does not cover.
    pub(crate) fn rows_to_clear(&self, columns: u16, new_header_rows: usize) -> usize {
        self.painted.as_ref().map_or(0, |painted| {
            (painted.header_rows + painted.reflow_extra_rows(columns))
                .saturating_sub(new_header_rows)
        })
    }

    /// Update the prompt phase from input sent to the shell. Terminal replies are not typing, and
    /// Enter leaves the input line. Newlines inside a bracketed paste are pasted text, not Enter.
    /// Enter and Ctrl-C record the current prompt's directory as the previous one for `same-dir`,
    /// matching p10k's line-finish bookkeeping. Returns true when an Enter submitted a command
    /// from the prompt, so the engine can mark the old input row as the start of command output.
    pub(crate) fn input(&mut self, bytes: &[u8]) -> bool {
        let mut command_started = false;
        for &byte in bytes {
            match self.input.feed(byte) {
                InputEffect::Enter => {
                    // Event-reporting shells advance the directory from their preexec `c` event;
                    // Enter is only the fallback for plain bash, which has no preexec hook.
                    if !self.shell_events
                        && let Some(cwd) = self.current_prompt_cwd.clone()
                    {
                        self.last_prompt_cwd = Some(cwd);
                    }
                    if self.state.at_prompt() {
                        command_started = true;
                    }
                    self.state = PromptState::Running;
                    // Old reflowed rows become history after submission; a later prompt must not
                    // clear rows above a header that is no longer being replaced.
                    self.painted = None;
                }
                InputEffect::Interrupt => {
                    if let Some(cwd) = self.current_prompt_cwd.clone() {
                        self.last_prompt_cwd = Some(cwd);
                    }
                    if self.state.at_prompt() {
                        self.state = PromptState::Typing;
                    }
                }
                InputEffect::Typing => {
                    if self.state.at_prompt() {
                        self.state = PromptState::Typing;
                    }
                }
                InputEffect::None => {}
            }
        }
        command_started
    }

    /// Consume the prompt-ready signal for `generation` and choose the paint path.
    pub(crate) fn signal(&mut self, generation: u64) -> SignalAction {
        if self
            .pending
            .as_ref()
            .is_some_and(|(pending, _)| *pending == generation)
        {
            // The new prompt is about to print an empty input line, even if the previous one was
            // left in the Typing phase.
            self.state = PromptState::Prompt;
            let (_, rendered) = self.pending.take().expect("pending generation matches");
            return SignalAction::Paint(rendered);
        }
        if self.state.at_prompt()
            && self
                .last
                .as_ref()
                .is_some_and(|(last, _)| *last == generation)
        {
            // A redraw while the user has typed a half-finished line must not make the next
            // refresh believe that the input line is empty.
            return SignalAction::Refresh;
        }
        SignalAction::Ignore
    }

    /// Re-render the current prompt's header and paint it in place when the row count is
    /// unchanged. The renderer is a closure so the lifecycle does not depend on config loading.
    pub(crate) fn refresh(
        &mut self,
        render: impl FnOnce(&Path) -> Option<RenderedPrompt>,
    ) -> RefreshOutcome {
        if !self.state.at_prompt() {
            return RefreshOutcome::Skipped;
        }
        let Some(current) = self.current.as_ref() else {
            return RefreshOutcome::Skipped;
        };
        let Some(rendered) = render(&current.cwd) else {
            return RefreshOutcome::Skipped;
        };
        // A shrink can hide rows the shell reserved, so painting fewer rows is safe. Growing
        // beyond the reserved count needs a new ack before the extra rows exist.
        if rendered.header_rows > current.header_rows {
            return RefreshOutcome::NeedsHandshake {
                current_rows: current.header_rows,
                rendered_rows: rendered.header_rows,
            };
        }
        self.last = Some((current.generation, rendered.clone()));
        RefreshOutcome::Painted(rendered)
    }
}

impl Default for PromptRefresh {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputEffect {
    None,
    Typing,
    Enter,
    Interrupt,
}

enum InputMode {
    Ground,
    Escape,
    Csi(Vec<u8>),
    Osc { escaped: bool },
    Paste { matched: u8 },
}

struct InputTracker {
    mode: InputMode,
}

impl InputTracker {
    fn new() -> Self {
        Self {
            mode: InputMode::Ground,
        }
    }

    /// Classify one input byte. The parser spans reads, so split replies and split bracketed
    /// paste markers are not mistaken for typing. Bracketed paste content stays inside the paste
    /// even when it contains a newline.
    fn feed(&mut self, byte: u8) -> InputEffect {
        match &mut self.mode {
            InputMode::Ground => {
                if byte == ESC {
                    self.mode = InputMode::Escape;
                    InputEffect::None
                } else if byte == b'\r' || byte == b'\n' {
                    InputEffect::Enter
                } else if byte == 0x03 {
                    InputEffect::Interrupt
                } else {
                    InputEffect::Typing
                }
            }
            InputMode::Escape => match byte {
                b'[' => {
                    self.mode = InputMode::Csi(Vec::new());
                    InputEffect::None
                }
                b']' => {
                    self.mode = InputMode::Osc { escaped: false };
                    InputEffect::None
                }
                ESC => InputEffect::Typing,
                b'\r' | b'\n' => {
                    self.mode = InputMode::Ground;
                    InputEffect::Enter
                }
                0x03 => {
                    self.mode = InputMode::Ground;
                    InputEffect::Interrupt
                }
                _ => {
                    self.mode = InputMode::Ground;
                    InputEffect::Typing
                }
            },
            InputMode::Csi(params) => {
                if byte == ESC || byte < 0x20 || byte == 0x7f {
                    self.mode = InputMode::Ground;
                    return if byte == 0x03 {
                        InputEffect::Interrupt
                    } else if byte == b'\r' || byte == b'\n' {
                        InputEffect::Enter
                    } else {
                        InputEffect::Typing
                    };
                }
                if (0x40..=0x7e).contains(&byte) {
                    let params = std::mem::take(params);
                    self.mode = InputMode::Ground;
                    if byte == b'~' && params == b"200" {
                        self.mode = InputMode::Paste { matched: 0 };
                        InputEffect::Typing
                    } else if (byte == b'~' && params == b"201") || csi_is_reply(&params, byte) {
                        InputEffect::None
                    } else {
                        InputEffect::Typing
                    }
                } else if params.len() < 32 {
                    params.push(byte);
                    InputEffect::None
                } else {
                    self.mode = InputMode::Ground;
                    InputEffect::Typing
                }
            }
            InputMode::Osc { escaped } => {
                let done = byte == BEL || (*escaped && byte == b'\\');
                if done {
                    self.mode = InputMode::Ground;
                    InputEffect::None
                } else if byte == b'\r' || byte == b'\n' {
                    self.mode = InputMode::Ground;
                    InputEffect::Enter
                } else if *escaped || byte < 0x20 || byte == 0x7f {
                    if byte == ESC {
                        *escaped = true;
                        InputEffect::None
                    } else {
                        self.mode = InputMode::Ground;
                        InputEffect::Typing
                    }
                } else {
                    *escaped = byte == ESC;
                    InputEffect::None
                }
            }
            InputMode::Paste { matched } => {
                if *matched == 0 {
                    if byte == ESC {
                        *matched = 1;
                        InputEffect::None
                    } else {
                        InputEffect::Typing
                    }
                } else if *matched == 1 {
                    if byte == b'[' {
                        *matched = 2;
                        InputEffect::None
                    } else {
                        *matched = if byte == ESC { 1 } else { 0 };
                        InputEffect::Typing
                    }
                } else {
                    let expected = b"201~"[usize::from(*matched - 2)];
                    if byte == expected {
                        *matched += 1;
                        if *matched == 6 {
                            self.mode = InputMode::Ground;
                        }
                        InputEffect::None
                    } else {
                        *matched = if byte == ESC { 1 } else { 0 };
                        InputEffect::Typing
                    }
                }
            }
        }
    }
}

fn csi_is_reply(params: &[u8], final_byte: u8) -> bool {
    match final_byte {
        b'R' => params
            .iter()
            .all(|byte| byte.is_ascii_digit() || *byte == b';'),
        b'c' => {
            let params = params
                .strip_prefix(b">")
                .or_else(|| params.strip_prefix(b"?"))
                .unwrap_or(params);
            params
                .iter()
                .all(|byte| byte.is_ascii_digit() || *byte == b';')
        }
        b'I' | b'O' => params.is_empty(),
        b'u' => {
            params.first() == Some(&b'?')
                && params[1..]
                    .iter()
                    .all(|byte| byte.is_ascii_digit() || *byte == b';' || *byte == b'?')
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::escape::CSI;

    fn csi(body: &str) -> Vec<u8> {
        format!("{CSI}{body}").into_bytes()
    }

    fn osc(body: &str) -> Vec<u8> {
        format!("{}]{body}{}", char::from(ESC), char::from(BEL)).into_bytes()
    }

    fn rendered(header_rows: usize) -> RenderedPrompt {
        RenderedPrompt {
            header_rows,
            right_indent: 0,
            header: Vec::new(),
            input: None,
            columns: 100,
            rows: 24,
        }
    }

    fn acknowledged(cwd: &Path, rows: usize) -> PromptRefresh {
        let mut refresh = PromptRefresh::new();
        refresh.begin_request(2, cwd);
        refresh.record_ack(2, cwd, Some(rendered(rows)));
        refresh
    }

    #[test]
    fn prompt_states_follow_requests_input_and_signals() {
        let mut refresh = PromptRefresh::new();
        assert_eq!(refresh.state, PromptState::Running);

        refresh.begin_request(2, Path::new("/tmp"));
        refresh.record_ack(2, Path::new("/tmp"), Some(rendered(2)));
        assert_eq!(refresh.state, PromptState::Running);

        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
        assert_eq!(refresh.state, PromptState::Prompt);

        refresh.input(b"a");
        assert_eq!(refresh.state, PromptState::Typing);

        refresh.input(&csi("24;1R"));
        assert_eq!(refresh.state, PromptState::Typing);

        assert_eq!(refresh.signal(2), SignalAction::Refresh);
        assert_eq!(refresh.state, PromptState::Typing);

        assert!(refresh.input(b"\r"));
        assert_eq!(refresh.state, PromptState::Running);
    }

    #[test]
    fn a_command_start_is_reported_only_from_the_prompt() {
        let mut refresh = acknowledged(Path::new("/tmp"), 2);
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));

        // A newline inside a bracketed paste is text; the prompt stays editable.
        assert!(!refresh.input(b"\x1b[200~x\ny\x1b[201~"));
        assert_ne!(refresh.state, PromptState::Running);
        assert!(refresh.input(b"b\r"));
        assert_eq!(refresh.state, PromptState::Running);
        // Enter sent to a running command is not a new command start.
        assert!(!refresh.input(b"\r"));

        refresh.begin_request(3, Path::new("/tmp"));
        refresh.record_ack(3, Path::new("/tmp"), Some(rendered(2)));
        assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
        assert!(refresh.input(b"\r"));
        assert_eq!(refresh.state, PromptState::Running);
    }

    #[test]
    fn signals_take_pending_headers_and_refresh_the_last_generation() {
        let mut refresh = acknowledged(Path::new("/tmp"), 2);
        assert_eq!(refresh.signal(1), SignalAction::Ignore);
        assert_eq!(refresh.state, PromptState::Running);
        assert_eq!(refresh.signal(3), SignalAction::Ignore);
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
        assert_eq!(refresh.state, PromptState::Prompt);
        assert_eq!(refresh.signal(2), SignalAction::Refresh);
    }

    #[test]
    fn signals_while_running_do_not_enable_refresh() {
        let cwd = Path::new("/tmp");
        let mut refresh = acknowledged(cwd, 2);
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));

        refresh.input(b"\r");
        assert_eq!(refresh.state, PromptState::Running);
        assert_eq!(refresh.signal(2), SignalAction::Ignore);
        assert_eq!(refresh.state, PromptState::Running);
        assert_eq!(
            refresh.refresh(|_| Some(rendered(2))),
            RefreshOutcome::Skipped
        );

        refresh.begin_request(3, cwd);
        refresh.record_ack(3, cwd, Some(rendered(2)));
        assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
        assert_eq!(refresh.state, PromptState::Prompt);
    }

    #[test]
    fn a_new_prompt_signal_clears_typing() {
        let mut refresh = acknowledged(Path::new("/tmp"), 2);
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
        refresh.input(b"a");
        assert_eq!(refresh.state, PromptState::Typing);

        refresh.begin_request(3, Path::new("/tmp"));
        refresh.record_ack(3, Path::new("/tmp"), Some(rendered(2)));
        assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
        assert_eq!(refresh.state, PromptState::Prompt);
    }

    #[test]
    fn refresh_repaints_only_at_the_prompt_with_the_same_row_count() {
        let cwd = Path::new("/tmp");
        let mut refresh = acknowledged(cwd, 2);
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));

        let outcome = refresh.refresh(|path| {
            assert_eq!(path, cwd);
            Some(rendered(2))
        });
        assert_eq!(outcome, RefreshOutcome::Painted(rendered(2)));

        let outcome = refresh.refresh(|_| Some(rendered(3)));
        assert_eq!(
            outcome,
            RefreshOutcome::NeedsHandshake {
                current_rows: 2,
                rendered_rows: 3,
            }
        );

        refresh.input(b"\r");
        assert_eq!(
            refresh.refresh(|_| Some(rendered(2))),
            RefreshOutcome::Skipped
        );
    }

    #[test]
    fn rows_to_clear_accounts_for_a_height_change() {
        let mut refresh = PromptRefresh::new();
        refresh.record_paint(&rendered(4));
        assert_eq!(refresh.rows_to_clear(100, 4), 0);
        // A shorter header covers one row less than the old one did; remove that row.
        assert_eq!(refresh.rows_to_clear(100, 3), 1);
        refresh.record_paint(&rendered(3));
        // A taller header covers more rows than the old one did; remove nothing.
        assert_eq!(refresh.rows_to_clear(100, 4), 0);
    }

    #[test]
    fn refresh_may_paint_fewer_rows_but_needs_a_handshake_to_grow() {
        let mut refresh = acknowledged(Path::new("/tmp"), 4);
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(4)));

        assert_eq!(
            refresh.refresh(|_| Some(rendered(3))),
            RefreshOutcome::Painted(rendered(3))
        );
        // The ack still reserved four rows; growing back within that reservation needs no new
        // handshake.
        assert_eq!(
            refresh.refresh(|_| Some(rendered(4))),
            RefreshOutcome::Painted(rendered(4))
        );
        assert_eq!(
            refresh.refresh(|_| Some(rendered(5))),
            RefreshOutcome::NeedsHandshake {
                current_rows: 4,
                rendered_rows: 5,
            }
        );
    }

    #[test]
    fn failed_acks_drop_cached_headers() {
        let mut refresh = acknowledged(Path::new("/tmp"), 2);
        refresh.ack_failed();
        assert_eq!(refresh.signal(2), SignalAction::Ignore);
        assert_eq!(
            refresh.refresh(|_| Some(rendered(2))),
            RefreshOutcome::Skipped
        );
    }

    #[test]
    fn terminal_replies_are_not_user_typing() {
        let mut refresh = acknowledged(Path::new("/tmp"), 2);
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));

        for reply in [
            csi("24;1R"),
            csi("1;1R"),
            csi("?1;2c"),
            csi(">0;2c"),
            csi("I"),
            csi("O"),
            csi("?1u"),
            osc("11;rgb:0000/0000/0000"),
        ] {
            refresh.input(&reply);
            assert_eq!(refresh.state, PromptState::Prompt, "reply {reply:?}");
        }

        let split = csi("24;1R");
        refresh.input(&split[..3]);
        refresh.input(&split[3..]);
        assert_eq!(refresh.state, PromptState::Prompt);

        let mut batch = csi("24;1R");
        batch.extend(csi("?1;2c"));
        refresh.input(&batch);
        assert_eq!(refresh.state, PromptState::Prompt);

        refresh.input(&csi("A"));
        assert_eq!(refresh.state, PromptState::Typing);
    }

    #[test]
    fn bracketed_paste_newlines_are_text_not_enter() {
        let mut refresh = acknowledged(Path::new("/tmp"), 2);
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));

        let start = csi("200~");
        refresh.input(&start[..2]);
        assert_eq!(refresh.state, PromptState::Prompt);
        refresh.input(&start[2..]);
        assert_eq!(refresh.state, PromptState::Typing);

        refresh.input(b"line1\nline2");
        assert_eq!(refresh.state, PromptState::Typing);

        let end = csi("201~");
        refresh.input(&end[..3]);
        assert_eq!(refresh.state, PromptState::Typing);
        refresh.input(&end[3..]);
        assert_eq!(refresh.state, PromptState::Typing);

        refresh.input(b"\r");
        assert_eq!(refresh.state, PromptState::Running);
    }

    #[test]
    fn the_previous_prompt_directory_advances_from_the_command_event() {
        let mut refresh = PromptRefresh::new();
        refresh.set_shell_events(true);
        assert_eq!(refresh.last_prompt_cwd(), None);
        refresh.begin_request(2, Path::new("/work"));
        refresh.record_ack(2, Path::new("/work"), Some(rendered(2)));
        assert_eq!(refresh.last_prompt_cwd(), None);

        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
        // Enter alone no longer advances the directory for event-reporting shells.
        assert!(refresh.input(b"\r"));
        assert_eq!(refresh.last_prompt_cwd(), None);
        refresh.record_command_submitted(2);
        assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/work")));
        // A stale command event must not advance the next prompt.
        refresh.record_command_submitted(2);
        refresh.begin_request(3, Path::new("/other"));
        refresh.record_ack(3, Path::new("/other"), Some(rendered(2)));
        assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/work")));
        refresh.record_command_submitted(2);
        assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/work")));
    }

    #[test]
    fn a_re_request_or_redraw_before_the_command_event_leaves_the_previous_directory_alone() {
        let mut refresh = PromptRefresh::new();
        refresh.set_shell_events(true);
        refresh.begin_request(2, Path::new("/work"));
        refresh.record_ack(2, Path::new("/work"), Some(rendered(2)));
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
        // bash + ble.sh re-requests its first prompt before any command; pwsh F12 does too.
        refresh.begin_request(3, Path::new("/work"));
        refresh.record_ack(3, Path::new("/work"), Some(rendered(2)));
        assert_eq!(refresh.last_prompt_cwd(), None);
        assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
        assert!(refresh.input(b"\r"));
        assert_eq!(refresh.last_prompt_cwd(), None);
        refresh.record_command_submitted(3);
        assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/work")));
    }

    #[test]
    fn ctrl_c_records_the_interrupted_prompt_directory() {
        let mut refresh = acknowledged(Path::new("/work"), 2);
        refresh.set_shell_events(true);
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
        refresh.input(b"abc");
        refresh.input(&[0x03]);
        assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/work")));
        assert_eq!(refresh.state, PromptState::Typing);
    }

    #[test]
    fn a_failed_ack_records_the_fallback_prompt_directory_on_line_finish() {
        let mut refresh = PromptRefresh::new();
        refresh.begin_request(2, Path::new("/fallback"));
        refresh.ack_failed();
        assert_eq!(refresh.last_prompt_cwd(), None);
        // A redraw/re-request before the fallback line finishes must not advance it.
        refresh.begin_request(3, Path::new("/fallback"));
        assert_eq!(refresh.last_prompt_cwd(), None);
        // Plain-bash fallback: Enter has no signal, so the phase is still Running.
        assert!(!refresh.input(b"\r"));
        assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/fallback")));

        // Event-reporting shells record the fallback directory from the command event instead.
        let mut refresh = PromptRefresh::new();
        refresh.set_shell_events(true);
        refresh.begin_request(2, Path::new("/fallback"));
        refresh.ack_failed();
        refresh.input(b"\r");
        assert_eq!(refresh.last_prompt_cwd(), None);
        refresh.record_command_submitted(2);
        assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/fallback")));
    }

    #[test]
    fn typeahead_enter_is_still_only_a_fallback_for_plain_bash() {
        let mut refresh = PromptRefresh::new();
        refresh.begin_request(2, Path::new("/typeahead"));
        refresh.record_ack(2, Path::new("/typeahead"), Some(rendered(2)));
        // Plain bash has no preexec event; Enter before the prompt signal records the directory.
        assert!(!refresh.input(b"\r"));
        assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/typeahead")));
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
        assert_eq!(refresh.state, PromptState::Prompt);
    }

    #[test]
    fn esc_then_ctrl_c_is_an_interrupt() {
        let mut refresh = acknowledged(Path::new("/work"), 2);
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
        refresh.input(&[ESC]);
        refresh.input(&[0x03]);
        assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/work")));
        assert_eq!(refresh.state, PromptState::Typing);
    }

    #[test]
    fn control_after_escape_aborts_to_enter() {
        let mut refresh = acknowledged(Path::new("/tmp"), 2);
        assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
        refresh.input(b"a");
        refresh.input(&[ESC]);
        assert_eq!(refresh.state, PromptState::Typing);
        refresh.input(b"\r");
        assert_eq!(refresh.state, PromptState::Running);

        refresh.begin_request(3, Path::new("/tmp"));
        refresh.record_ack(3, Path::new("/tmp"), Some(rendered(2)));
        assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
        refresh.input(&[ESC, b'[', b'1', b'\r']);
        assert_eq!(refresh.state, PromptState::Running);

        refresh.begin_request(4, Path::new("/tmp"));
        refresh.record_ack(4, Path::new("/tmp"), Some(rendered(2)));
        assert_eq!(refresh.signal(4), SignalAction::Paint(rendered(2)));
        refresh.input(&[ESC, b']', b'x', b'\r']);
        assert_eq!(refresh.state, PromptState::Running);
    }
}
