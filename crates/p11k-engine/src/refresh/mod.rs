//! Prompt lifecycle and in-place header refresh.
//!
//! The engine may repaint the header only while the cursor is on the input line. A command
//! running in the foreground, terminal replies, and a prompt that is still being prepared all
//! leave the cursor elsewhere or move the rows under the header, so the refresh state tracks
//! those phases. When a refresh changes the header row count, the shell must reserve rows again
//! through a new ack before the header can be painted.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::render::RenderedPrompt;

mod input;
#[cfg(test)]
mod tests;

use input::{InputEffect, InputTracker};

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
    /// An in-place refresh rendered the same header as the one already on screen at the same
    /// geometry; no terminal write is needed.
    Unchanged,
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
    /// A prompt re-request while the current prompt is visible (bash + ble.sh startup redraw,
    /// pwsh F12). If the new ack reserves no more rows than the painted header, the prompt stays
    /// visible and in-place refreshes remain safe even without a new prompt signal. Only shells
    /// that report command submission can use this path; the fallback shell keeps waiting.
    re_request: Option<(PromptState, usize)>,
    /// Enter arrived while the prompt request was still pending (typeahead). The prompt signal
    /// still paints the reserved header, but the command is already submitted, so the phase
    /// stays `Running` instead of becoming editable.
    enter_before_prompt: bool,
    /// The shell reported command submission for this generation before its prompt signal. The
    /// signal still paints the header, but the phase stays `Running`.
    submitted_generation: Option<u64>,
    /// Command-start signals that arrived before their prompt request (the fallback PS0 marker
    /// can overtake the announce event). Consumed by the matching `begin_request`.
    early_command_starts: BTreeSet<u64>,
    /// Ctrl-C moved the cursor off the old prompt geometry; in-place header refreshes are
    /// suppressed until a new prompt is painted.
    interrupted: bool,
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
            re_request: None,
            enter_before_prompt: false,
            submitted_generation: None,
            early_command_starts: BTreeSet::new(),
            interrupted: false,
            input: InputTracker::new(),
        }
    }

    pub(crate) fn last_prompt_cwd(&self) -> Option<&Path> {
        self.last_prompt_cwd.as_deref()
    }

    pub(crate) fn at_prompt(&self) -> bool {
        self.state.at_prompt()
    }

    pub(crate) fn current_prompt_cwd(&self) -> Option<&Path> {
        self.current_prompt_cwd.as_deref()
    }

    /// Clear the previous prompt before rendering a new request. A signal from the old prompt
    /// must not paint it after the shell has started replacing it. `cwd` is remembered as the
    /// current prompt's directory even if its ack fails and the shell prints a fallback prompt.
    pub(crate) fn begin_request(&mut self, generation: u64, cwd: &Path) {
        self.re_request = self
            .painted
            .as_ref()
            .filter(|_| self.shell_events && self.state.at_prompt())
            .map(|painted| (self.state, painted.header_rows));
        self.enter_before_prompt = false;
        self.submitted_generation = None;
        self.interrupted = false;
        self.early_command_starts
            .retain(|pending| *pending >= generation);
        let early_submission = self.early_command_starts.remove(&generation);
        if early_submission {
            self.submitted_generation = Some(generation);
        }
        self.state = PromptState::Running;
        self.current_prompt_cwd = Some(cwd.to_path_buf());
        if early_submission {
            // The command-start marker overtook the prompt request; its `same-dir` directory is
            // this prompt's directory, which the next prompt compares against.
            self.last_prompt_cwd = Some(cwd.to_path_buf());
        }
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
        // The shell started a command, including Ctrl-O/custom accept paths that never send an
        // Enter byte. Painting or clearing the header now would corrupt command output.
        self.state = PromptState::Running;
        self.painted = None;
        self.re_request = None;
        self.enter_before_prompt = false;
        self.submitted_generation = Some(generation);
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
            self.re_request = None;
            self.enter_before_prompt = false;
            self.submitted_generation = None;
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
        if let Some((state, painted_rows)) = self.re_request.take()
            && header_rows <= painted_rows
        {
            // The shell re-requested the prompt it is already showing (ble.sh redraw or pwsh F12)
            // and the ack does not need more rows. No prompt signal is guaranteed for that redraw;
            // keep the current phase so in-place header refreshes stay possible.
            self.state = state;
        }
    }

    /// Record a failed ack. The shell still displays its fallback prompt; its directory is
    /// recorded when Enter or Ctrl-C finishes that line, like a prompt with an ack. Recording it
    /// here would treat a redraw/re-request before the line finishes as the next prompt.
    pub(crate) fn ack_failed(&mut self) {
        self.re_request = None;
        self.enter_before_prompt = false;
        self.state = PromptState::Running;
        self.pending = None;
        self.last = None;
        self.current = None;
        self.painted = None;
    }

    /// The plain-bash PS0 fallback reported that a command for `generation` started. A matching
    /// current generation is submitted now; a future generation can arrive before its announce
    /// event and is remembered until `begin_request`; an older generation is stale.
    pub(crate) fn record_command_started(&mut self, generation: u64) {
        match self.current_generation {
            Some(current) if generation == current => self.record_command_submitted(generation),
            Some(current) if generation > current => {
                self.early_command_starts.insert(generation);
            }
            None => {
                self.early_command_starts.insert(generation);
            }
            _ => {}
        }
    }

    /// Record the header that was just painted. A later paint computes reflow from this snapshot.
    pub(crate) fn record_paint(&mut self, rendered: &RenderedPrompt) {
        self.painted = Some(rendered.clone());
        self.interrupted = false;
    }

    /// Physical rows occupied by the painted header at `columns` after terminal reflow. The
    /// count is an estimate used only to bound deletion; the screen row of the repaint signal
    /// decides how much of it is visible and may be removed.
    pub(crate) fn painted_header_total_rows(&self, columns: u16) -> Option<usize> {
        self.painted
            .as_ref()
            .map(|painted| painted.header_rows + painted.reflow_extra_rows(columns))
    }

    /// Rows to remove above the new header before painting it. The previous header occupies
    /// physical rows at `columns` after reflow; the new header covers `new_header_rows` of them.
    /// Removing the rest keeps a height change from leaving rows above the header or erasing rows
    /// the new header does not cover.
    pub(crate) fn rows_to_clear(&self, columns: u16, new_header_rows: usize) -> usize {
        self.painted_header_total_rows(columns)
            .map_or(0, |rows| rows.saturating_sub(new_header_rows))
    }

    /// Update the prompt phase from input sent to the shell. Terminal replies are not typing, and
    /// Enter leaves the input line. Newlines inside a bracketed paste are pasted text, not Enter.
    /// Enter and Ctrl-C record the current prompt's directory as the previous one for `same-dir`,
    /// matching p10k's line-finish bookkeeping.
    pub(crate) fn input(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            match self.input.feed(byte) {
                InputEffect::Enter => {
                    self.re_request = None;
                    // Enter while the prompt request is still pending is typeahead: the shell has
                    // not reserved or painted the rows yet, but the line is already submitted.
                    self.enter_before_prompt = self.pending.is_some();
                    self.interrupted = false;
                    // Event-reporting shells advance the directory from their preexec `c` event;
                    // Enter is only the fallback for plain bash, which has no preexec hook.
                    if !self.shell_events
                        && let Some(cwd) = self.current_prompt_cwd.clone()
                    {
                        self.last_prompt_cwd = Some(cwd);
                    }
                    self.state = PromptState::Running;
                    // Old reflowed rows become history after submission; a later prompt must not
                    // clear rows above a header that is no longer being replaced.
                    self.painted = None;
                }
                InputEffect::Interrupt => {
                    self.enter_before_prompt = false;
                    if let Some(cwd) = self.current_prompt_cwd.clone() {
                        self.last_prompt_cwd = Some(cwd);
                    }
                    if self.state.at_prompt() {
                        self.state = PromptState::Typing;
                    }
                    // Ctrl-C usually prints ^C and a newline. The old header geometry no longer
                    // describes where the cursor is, so block in-place refreshes until the next
                    // prompt is painted.
                    self.painted = None;
                    self.interrupted = true;
                }
                InputEffect::Typing => {
                    if self.state.at_prompt() {
                        self.state = PromptState::Typing;
                    }
                }
                InputEffect::None => {}
            }
        }
    }

    /// Consume the prompt-ready signal for `generation` and choose the paint path.
    pub(crate) fn signal(&mut self, generation: u64) -> SignalAction {
        if self
            .pending
            .as_ref()
            .is_some_and(|(pending, _)| *pending == generation)
        {
            // The new prompt is about to print an empty input line, even if the previous one was
            // left in the Typing phase. A command already submitted by typeahead or a pre-signal
            // `c` event keeps the phase Running so results and timers cannot paint over it.
            let submitted =
                self.enter_before_prompt || self.submitted_generation == Some(generation);
            self.enter_before_prompt = false;
            self.submitted_generation = None;
            self.interrupted = false;
            self.state = if submitted {
                PromptState::Running
            } else {
                PromptState::Prompt
            };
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
    /// Shell redraws (Ctrl-L, `zle reset-prompt`) clear or reprint the rows, so they use this
    /// unconditional path.
    pub(crate) fn refresh(
        &mut self,
        render: impl FnOnce(&Path) -> Option<RenderedPrompt>,
    ) -> RefreshOutcome {
        self.refresh_inner(render, false)
    }

    /// Re-render for an asynchronous result or a timer. Only the header is painted in place;
    /// when it is identical to the header already on screen at the same geometry, skip the
    /// terminal write. The prompt's input row remains a prompt-time snapshot either way.
    pub(crate) fn refresh_if_changed(
        &mut self,
        render: impl FnOnce(&Path) -> Option<RenderedPrompt>,
    ) -> RefreshOutcome {
        self.refresh_inner(render, true)
    }

    fn refresh_inner(
        &mut self,
        render: impl FnOnce(&Path) -> Option<RenderedPrompt>,
        dedupe: bool,
    ) -> RefreshOutcome {
        if !self.state.at_prompt() || self.interrupted {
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
        let unchanged = dedupe
            && self.painted.as_ref().is_some_and(|painted| {
                painted.header_rows == rendered.header_rows
                    && painted.header == rendered.header
                    && painted.columns == rendered.columns
                    && painted.rows == rendered.rows
            });
        self.last = Some((current.generation, rendered.clone()));
        if unchanged {
            return RefreshOutcome::Unchanged;
        }
        RefreshOutcome::Painted(rendered)
    }
}

impl Default for PromptRefresh {
    fn default() -> Self {
        Self::new()
    }
}
