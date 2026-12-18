# Prompt protocol

The engine and the shell divide the prompt area into reserved header rows and the input row. The
shell owns the input row and its line editor; the engine owns the header and returns the shape the
shell needs. This document records the ack wire format and the order of the handshake.

## Prompt-ready signal

The shell prints `ESC ] 1337 ; p11k ; p ; <generation> BEL` after the reserved rows and before the
input row. The generation is the prompt request that produced the header. The terminal ignores the
unknown OSC; the engine removes it from the forwarded stream and paints the header only when its
generation matches the pending or most recently acked header.

## Shell-integration markers

Every header paint writes `ESC ] 133 ; A ; redraw=0 BEL` at the first header row: after moving
above the input row for the new prompt, for a resize repaint, for a pwsh F12 redraw, and for a
refresh after Ctrl-L or another prompt redraw. When there are no header rows, the marker goes on
the input row. Terminals that track shell integration use the marker for prompt navigation and
`cursor_at_prompt`. The `redraw=0` parameter is the shell-redraw protocol extension: it tells a
terminal that would otherwise clear the live prompt on resize and wait for the shell to redraw it
that this prompt must not be cleared. The terminal then reflows it like ordinary history. Terminals
that reflow the screen but do not implement the extension ignore the parameter and reflow the
prompt themselves. `redraw=0` only disables prompt clearing; it does not make a non-reflowing
terminal wrap old lines. This path therefore assumes the terminal reflows on width changes (see
the known limits). With that assumption the engine needs no terminal detection and no
terminal-specific repaint path. Writing the marker on every paint matters: a marker written once
before the ack would be left on the input row by a pwsh F12 redraw and would be erased by Ctrl-L,
so the marker would no longer identify the prompt.

When an Enter at the prompt submits a command, the engine writes `ESC ] 133 ; C BEL` before it
forwards the Enter to the shell. This marks the old input row as the start of command output.
Terminals that track shell integration treat the prompt above as history for the duration of the
command, and `cursor_at_prompt` reports false while the command runs. The engine does not write
`133;D`; it learns the command result with the next prompt request, not from the input stream. The
old prompt is not repainted while a command runs: the shell has no active input row then, and
moving a header over output or a full-screen program would corrupt it. The new prompt after the
command is marked with `133;A;redraw=0` when it is painted at the current width.

The command-start marker is inferred from input, not reported by the shell template. See the
typeahead and command-start limits below. Since the prompt uses `redraw=0`, a missing `133;C`
affects prompt navigation and `cursor_at_prompt`, but not the reflow itself.

## Ack

The engine writes the ack atomically to `P11K_ACK`. The format is line-oriented and has eight
lines:

```text
<header rows>
<fold flag>
<input-row present>
<input row left>
<input row right>
<right indent>
<generation>
<transient prompt>
```

- `header rows` is the number of rows the shell reserves above the input row. It includes blank
  rows and the ruler row.
- `fold flag` is `0` or `1`. It says whether the prompt currently being acknowledged folds when
  its command is submitted. It is decided by `layout.transient-prompt`: `always` folds every
  prompt, `same-dir` folds when the prompt's working directory equals the previous prompt's, and
  `off` never folds. The first prompt never folds under `same-dir`.
- `input-row present` is `1` when `layout.input` exists. When it is `0`, the shell keeps its
  existing prompt and ignores the empty input strings.
- `input row left` and `input row right` are the prompt strings encoded for the target shell by
  the engine encoder. They include shell metacharacter escapes and non-printing markers; the
  shell installs them as prompt text and does not re-escape them. They are empty when
  `layout.input` is absent. The left and right strings must not contain a line break; the engine
  rejects such a value instead of producing a truncated or shifted ack.
- `right indent` is the number of columns kept free to the right of the right column.
- `generation` echoes the generation from the announce request.
- `transient prompt` is the left-only single-line prompt the shell swaps in when the command is
  submitted and `fold flag` is `1`. It is not derived from the input row and has no right prompt.
  The current implementation sends the fixed placeholder `❯ `; the `prompt_char` segment will
  replace it. Plain bash ignores this field because it has no transient prompt. The value must
  not contain a line break.

The engine writes `ack.tmp` and renames it over `ack`. A failure leaves any previous ack file
untouched. The shell reads the ack after it announces the prompt state and removes it only when
the generation matches its current request. An ack from an older generation stays in place until
the engine overwrites it or the next prompt removes it before announcing. The ack lines themselves
are raw values; only the prompt strings carry shell syntax.

## Announce

The shell increments a per-session generation for each prompt and writes `h<TAB><generation>` to
the `P11K_ANNOUNCE` FIFO. The engine renders the prompt for that generation and writes an ack with
the same generation. The shell ignores an ack whose generation does not match its current request
and keeps waiting; it removes stale ack files before announcing. Unknown request lines are ignored
so a newer shell can add messages without breaking an older engine.

If the ack does not arrive, the shell prints its fallback prompt without the prompt-ready signal.
The engine then does not paint rows the shell did not reserve, even if a late ack arrives after the
timeout. If an ack from an older prompt arrives late, its generation does not match the next
request, and its header is never painted for the wrong prompt.

## Transient prompt

The fold decision is made when a prompt is acknowledged. `same-dir` compares the current
prompt's working directory with the working directory of the last prompt whose command line
finished, in the same way p10k records the directory at line finish. The engine records the
current prompt's directory when it receives the prompt request, and copies it to the previous
directory when Enter submits the command or Ctrl-C interrupts the line. The first prompt has no
previous directory and stays whole. The fold flag and the transient string travel in the same ack
as the prompt shape.

A prompt re-request before that finish, such as a pwsh F12/resize redraw or bash + ble.sh running
PROMPT_COMMAND a second time while starting, leaves the previous directory unchanged and computes
the same fold decision again. A refresh of the same generation does not change them either. If
the ack cannot be written, the shell still displays its fallback prompt; the engine records the
requested directory when Enter or Ctrl-C finishes that line, not when the ack fails, so a
re-request before the line finishes does not advance it.

On submission, the shell replaces the current prompt with the transient string and clears its
right prompt. zsh registers its `zle-line-finish` hook through `add-zle-hook-widget` when
available, so hooks that plugins such as zsh-autocomplete registered there still run; otherwise
it chains the previous widget directly. It then calls `zle .reset-prompt` with `PROMPT` set to
the transient string. fish prints it from `fish_prompt --final-rendering` and omits
`fish_right_prompt --final-rendering`; pwsh's PSReadLine Enter handler reruns the prompt through
`InvokePrompt` and the transient branch of the prompt function returns the string without
requesting an ack or painting a header; bash with ble.sh sets `bleopt prompt_ps1_final` and
`bleopt prompt_ps1_transient=always` for folding prompts. Plain bash has no transient prompt and
keeps the full prompt.

The transient prompt is currently the fixed placeholder `❯ `. It is intentionally independent of
`layout.input` and `prompt_char`; when `prompt_char` is implemented, its OK/ERROR rendering
replaces the placeholder without changing the shell hooks. The `133;C` marker is still written on
Enter and the transient line is not wrapped in `133;A/B`; accurate command-start markers remain
follow-up work.

## Order

```text
shell increments the generation and announces prompt state
→ engine renders header and input row for that generation
→ engine writes the ack with the same generation
→ shell accepts the matching ack and installs the prompt strings
→ shell prints the reserved rows, the prompt-ready signal with the generation and the input row
→ engine paints the header and its prompt-start marker when a matching signal reaches it
→ user submits a command: engine writes the command-start marker, then forwards the Enter
→ shell runs the command; its old prompt is history, not a live prompt
→ shell announces the next prompt, starting a new handshake
```

When `layout.input` is absent, the handshake still reserves the header rows; the ack carries
empty input strings and `frame.last` is ignored.

## Refresh

The engine tracks the prompt phase: `Running` while a command runs or a prompt request is being
prepared, `Prompt` while the input line is visible and empty, and `Typing` while the prompt is
visible and the user has typed. Terminal replies are not user input. A newline inside a bracketed
paste is pasted text, not Enter. A header refresh is allowed only in `Prompt` or `Typing`,
because moving up to the header rows during command output would corrupt the screen.

A matching pending signal paints the new header and resets the phase to `Prompt`, even if the
previous prompt was left in `Typing`. A signal matching the last header is only a refresh in
`Prompt` or `Typing`; in `Running` it is ignored, so a stale redraw or an OSC sequence printed by
a command that started after a prompt Enter cannot paint over its output. Other signals leave the
phase unchanged.

A control byte aborts a partial CSI or OSC sequence. CR or LF after an `Esc` counts as Enter, so
finding a vi-mode or fish submission leaves the prompt state. In an emacs keymap where `Esc`
followed by Enter is a no-op, this can leave the phase in `Running` until the next prompt signal.

A refresh re-renders the current prompt's header at the current terminal size. When the header
row count stays the same, the engine paints the new header in place and keeps the current
generation; this path serves Ctrl-L, `zle reset-prompt` and resize, and is shared by future
asynchronous results. A shrink can paint fewer rows than the shell reserved; the reserved count
stays with the current prompt, so growing back within it needs no new handshake. Growing past
the reserved count reports that a new handshake is required and paints nothing.

The initial implementation renders synchronously. Generation matching makes a late ack safe to
discard. On a resize the engine keeps the current prompt snapshot, resizes the pty immediately,
and records the header snapshot last painted on screen. The previous header's physical rows are
computed at paint time from that painted snapshot and the current width, not from an earlier
resize; a resize back to the old width therefore does not remove by a larger intermediate count.
A pending header rendered for an older terminal size is re-rendered before it is painted. A
repaint removes the rows of the previous header that the new header does not cover with DL
(`CSI M`), so the history, the new header and the input row close up instead of leaving blank
rows. The terminal reflows the old prompt first; `133;A;redraw=0` keeps prompt-clearing terminals
on that reflow path, so every reflowing terminal presents the same old-header geometry to the
engine. Removing before the paint absorbs the different cursor and scrollback behaviour of kitty,
tmux and other terminals: after DL the input row is back at the cursor and the paint fills the
header rows above it. A removal that reaches rows already in scrollback and one that stops at the top of
the screen both end with the new header complete.

bash and zsh reprint their old prompt and signal, which reaches the refresh path above. readline
clears its visible prompt lines and, for a multi-line prompt, redraws only the last line, so the
signal sits on that line. zsh resets and redraws the prompt when the window size changes. fish
does the same on a visible-prompt resize: it reprints the rows and generation from the previous
ack and emits that signal, and requests a new ack only for a new command prompt. pwsh has no
resize event, so its template binds F12 to PSReadLine's `InvokePrompt`; the engine writes the
standard F12 sequence while the prompt is active. The handler marks that prompt invocation as a
redraw, so the prompt function keeps the rows already on screen and prints only the rows a taller
terminal added; it requests a new ack for the new height, the engine recomputes the same fold decision because
the previous prompt's directory only changes when a command line finishes, and paints the new
header over the old header rows; `InvokePrompt` redraws the current input without submitting the
buffer.
The extra rows keep a taller header from covering the line above the prompt, which can be command
output. The handler passes `[Console]::CursorTop` as the Y argument: without it `InvokePrompt`
uses PSReadLine's cached initial row, which is stale after a resize reflowed lines above the
prompt, and writes the new prompt below the old header. This keeps repeated width changes from
stacking one header per resize. Resize is ignored while a command runs, because the header must
not move over its output. The resize repaint
decisions and the limits behind this order are recorded in the
[resize repaint note](notes/2026-12-18-resize-repaint.md).

Known limit: a prompt started in a short terminal reserves a clipped header height. Growing the
terminal later needs a new prompt request before the extra rows exist; bash and zsh do not
re-announce the header on resize, and fish reprints the previous ack on a visible-prompt resize,
so they show the clipped layout until the next prompt. pwsh requests a new ack on its F12
redraw.

Known limit: Ctrl-C records the current directory as the previous one, and zsh re-runs its prompt
so the next command folds consistently. fish does not re-run `fish_prompt` on Ctrl-C; its current
prompt keeps the fold from the old ack until the next prompt. pwsh's PSReadLine Ctrl-C re-prompt
has not been verified.

Known tradeoff: Ctrl-C records the current directory as the previous one, and zsh re-runs its
prompt so the next command folds consistently. fish does not re-run `fish_prompt` on Ctrl-C; its
current prompt keeps the fold from the old ack until the next prompt. pwsh's PSReadLine Ctrl-C
re-prompt has not been verified. The shell-specific line-finish behavior is the reason for the
difference; the next prompt always uses the recorded directory.

Known limit: rows that terminal reflow has already moved into scrollback cannot be removed.
Resizing narrower wraps the previous header before the engine can repaint it; the engine removes
the extra rows above the visible prompt with DL (`CSI M`), but earlier copies can remain in
scrollback. zsh shows one copy per distinct width when the width is stepped and each step settles
before the next. Terminals can also scroll reflowed history into scrollback to keep the cursor row;
Alacritty does this in the tested setup.

Known limit: a terminal that restores scrollback rows when its height grows (tmux) can bring
earlier clipped header rows back above the prompt. When a prompt was painted in a terminal
shorter than its header, growing the height while that prompt is visible can leave old rows above
the new header: bash and pwsh can keep an old ruler, and fish can keep an old ruler and a TOP
row. The new header, input row and buffer are correct, and command output above the prompt is
preserved. The old rows stay on screen until later output or scrolling moves them out of view; a
new prompt does not remove them. The earlier implementation also left a fragment in this case.

Known limit: a wrapped input buffer moves the cursor off the first input row. The row removal and
paint count rows from the input row, so an old ruler row can stay above the new prompt in that
case. The new header and typed buffer remain correct; only the old row is left behind. These
rows are also what ends up in scrollback when the terminal has already reflowed them.

The pwsh template binds F12 to `InvokePrompt`, so F12 is reserved while p11k runs; rebinding it
after startup disables the automatic resize redraw until the next prompt.

Known limit: the row-removal path requires the terminal to reflow content when its width
changes. `133;A;redraw=0` only stops a shell-redraw terminal from clearing the live prompt; it
does not make a non-reflowing terminal wrap old lines. On a terminal that keeps old rows in place, a
shell redraw leaves only `new_header_rows` above the cursor while the engine still counts
`old_header_rows + reflow_extra_rows`; DL (`CSI M`) then removes history rows above the prompt. The
old in-place clearing had the same assumption. Modern GUI terminals checked here reflow: kitty,
foot, Alacritty, Konsole, tmux and xterm.js/VSCodium were run; Ghostty, iTerm2, WezTerm and VTE
were checked from sources and reports only. Classic non-reflowing terminals such as xterm, st
without a reflow patch, and GNU screen are not supported; urxvt reflows only in some modes. A
terminal that clears the live prompt on resize without honouring `redraw=0` has the same failure
mode; kitty has supported `redraw=0` in every version that clears prompts, and Ghostty implements
the extension (not run). A terminal without DL would fail differently; DL is part of ANSI/VT and
present in the tested terminals.

Known limit: typeahead and command starts other than Enter. The current templates do not report
command start; `133;C` is inferred from an Enter read while the prompt phase is active. If the user
submits a command while another command is running, or a shell accepts a line through another key
or widget (for example zsh's Ctrl-O accept-line-and-down-history), the engine sends no `133;C`;
`cursor_at_prompt` can read true while the command runs and prompt navigation loses the command
boundary. A multi-line continuation emits `133;C` on its first Enter before the command actually
starts. When the marker is sent, it sits on the old input row rather than the first row after the
shell's newline, so terminal output-selection features may include the prompt and command line.
Shell-side preexec events are needed to close these gaps. A typeahead command can also print a
matching prompt OSC sequence while the phase says `Prompt`; a resize in that window can send the
pwsh redraw key before the queued command starts.
