# Prompt protocol

The engine and the shell divide the prompt area into reserved header rows and the input row. The
shell owns the input row and its line editor; the engine owns the header and returns the shape the
shell needs. This document records the ack wire format and the order of the handshake.

## Prompt-ready signal

The shell prints `ESC ] 1337 ; p11k ; p ; <generation> BEL` after the reserved rows and before the
input row. The generation is the prompt request that produced the header. The terminal ignores the
unknown OSC; the engine removes it from the forwarded stream and paints the header only when its
generation matches the pending or most recently acked header.

## Ack

The engine writes the ack atomically to `P11K_ACK`. The format is line-oriented and has seven
lines:

```text
<header rows>
<fold flag>
<input-row present>
<input row left>
<input row right>
<right indent>
<generation>
```

- `header rows` is the number of rows the shell reserves above the input row. It includes blank
  rows and the ruler row.
- `fold flag` is `0` or `1`. It is reserved for transient prompts and is currently always `0`.
- `input-row present` is `1` when `layout.input` exists. When it is `0`, the shell keeps its
  existing prompt and ignores the empty input strings.
- `input row left` and `input row right` are the prompt strings encoded for the target shell by
  the engine encoder. They include shell metacharacter escapes and non-printing markers; the
  shell installs them as prompt text and does not re-escape them. They are empty when
  `layout.input` is absent. The left and right strings must not contain a line break; the engine
  rejects such a value instead of producing a truncated or shifted ack.
- `right indent` is the number of columns kept free to the right of the right column.
- `generation` echoes the generation from the announce request.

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

## Order

```text
shell increments the generation and announces prompt state
→ engine renders header and input row for that generation
→ engine writes the ack with the same generation
→ shell accepts the matching ack and installs the prompt strings
→ shell prints the reserved rows, the prompt-ready signal with the generation and the input row
→ engine paints the header when a matching signal reaches it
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
discard. On a resize the engine keeps the current prompt snapshot, resizes the pty and records
the header snapshot last painted on screen. Reflow rows are computed at paint time from that
painted snapshot and the current width, not from an earlier resize; a resize back to the old
width therefore does not clear rows by a larger intermediate count. A pending header rendered
for an older terminal size is re-rendered before it is painted. Resize signals are coalesced
for 60ms before the pty is resized, so a burst of intermediate sizes does not redraw the prompt
once per step. Reflow cleanup is delayed further: a paint that needs to remove old reflow rows
schedules the clear for one second later. A later resize, user input or new prompt request
cancels that cleanup, because the rows may belong to output that the next layout still needs.

bash and zsh reprint their old prompt and signal, which reaches the refresh path above. fish
does the same on a visible-prompt resize: it reprints the rows and generation from the previous
ack and emits that signal, and requests a new ack only for a new command prompt. pwsh has no
resize event, so its template binds F12 to PSReadLine's `InvokePrompt`; the engine writes the
standard F12 sequence while the prompt is active. The handler marks that prompt invocation as a
redraw, so the prompt function requests a new ack without printing its leading blank rows; the
engine paints the new header over the old header row and `InvokePrompt` redraws the current
input without submitting the buffer. The handler passes `[Console]::CursorTop` as the Y argument:
without it `InvokePrompt` uses PSReadLine's cached initial row, which is stale after a resize
reflowed lines above the prompt, and writes the new prompt below the old header. This keeps
repeated width changes from stacking one header per resize. When the delayed cleanup runs, it
erases the extra reflow rows above the visible header. Resize is ignored while a command runs,
because the header must not move over its output. Transient folding is still follow-up work.

Known limit: a prompt started in a short terminal reserves a clipped header height. Growing the
terminal later needs a new prompt request before the extra rows exist; bash and zsh do not
re-announce the header on resize, and fish reprints the previous ack on a visible-prompt resize,
so they show the clipped layout until the next prompt. pwsh requests a new ack on its F12
redraw.

Known limit: rows that terminal reflow has already moved into scrollback cannot be erased.
Resizing narrower wraps the previous header before the engine can repaint it; the engine clears
the extra rows above the visible prompt, but earlier copies can remain in scrollback. zsh shows
one copy per distinct width when the width is stepped and each step settles before the next;
once the delayed cleanup runs, the current prompt has one header in the visible pane.

Known limit: cleanup is not always safe. It is cancelled when user input, background output
that starts a new prompt, or another resize arrives before it runs, so old reflow rows can stay
visible above the new prompt until the next prompt or scroll. A wrapped input buffer moves the
cursor off the first input row; the cleanup counts rows from the input row and can miss old
ruler rows in that case. The new prompt and typed buffer remain correct; only the old reflow
rows are left behind. These rows are also what ends up in scrollback when the terminal has
already reflowed them.

The pwsh template binds F12 to `InvokePrompt`, so F12 is reserved while p11k runs; rebinding it
after startup disables the automatic resize redraw until the next prompt.

Known limit: typeahead. The current templates do not report command start. If the user submits a
command while another command is running, the next prompt signal still resets the phase to
`Prompt`; a command that immediately consumes the queued line can then print a matching prompt
OSC sequence while the phase says `Prompt`. Shell command-start events are needed to close this
gap. A resize in that window can also send the pwsh redraw key before the queued command starts.
