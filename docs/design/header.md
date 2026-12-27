# Header rendering

The engine draws the header above the shell's input line. The shell still owns the input line, its line editor and its history. This document records why the engine draws the header, how the two layers cooperate, and which environments the old engine was tested against.

## Why the engine

The alternative is to let each shell draw the header in its prompt. That works for one shell, not for four.

- **Consistency.** zsh, bash, fish and pwsh have different prompt syntax, different line editors and different redraw rules. A header that lives in the engine looks the same in all four.
- **Instant header.** The header is visible before the shell has loaded its rc. At that point there is no shell prompt to draw it.
- **Input geometry.** The number of header rows decides where the input line starts and how many rows the shell must reserve. The engine owns that number.
- **Resize and transient.** The engine redraws on `SIGWINCH` and folds the prompt when a command is submitted. The shell-side support is uneven: zsh has `zle-line-finish` with `zle .reset-prompt`, fish 4.2 and later has `fish_transient_prompt`, pwsh needs a PSReadLine Enter handler, and bash needs ble.sh; plain bash has no transient mechanism. The folded line is a separate left-only transient prompt, not the input row; `prompt_char` will supply its content after the current placeholder.

The engine therefore draws the header for all four shells, and the shell only reserves rows and reports the prompt boundary.

## How it works

The shell template prints a fixed number of blank rows followed by a zero-width signal, then the input line. The engine reads the signal, moves the cursor back over the blank rows, paints the header and restores the cursor. The input line is never touched.

The engine forwards ordinary pty bytes and scans them for the prompt-ready signal, the plain-bash fallback command-start signal and cursor-position queries; the two signals are zero-width markers stripped before forwarding. At each prompt signal it sends a cursor-position query and follows the cursor through the editable prompt with a terminal model built on the ANSI parser from `vte`. The model tracks wrapping, scrollback, scroll regions, origin and autowrap modes, saved cursors and the alternate screen, and measures text by grapheme cluster with the renderer's width function so emoji clusters advance by their terminal cell width. The prompt row is recorded when the initial header paint ends. An in-place header refresh moves up by the header rows plus the tracked cursor offset, writes a carriage return before the prompt-start marker (Ghostty treats `133;A` as a semantic prompt start and moves a non-zero-column cursor down), paints the header from its top and restores the cursor, so wrapped input rows stay intact; a refresh waits while the cursor anchor is pending and is skipped when the cursor is above the prompt row, the header is above the screen, or the alternate screen is active. Shell and application cursor queries keep their replies; only the engine's own query reply is consumed. A terminal that does not answer the query loses in-place refreshes until a resize changes the layout and logs a warning once. A resize sends `SIGWINCH` to both sides: the engine repaints the header and cursor tracking restarts at the new prompt signal. The fish template's WINCH handler reports the resize generation and dimensions; when `fish_handle_reflow=0` it emits a prompt marker at the reflowed prompt row without repainting, except on Konsole where it pre-moves the cursor and repaints the active input row, and when `fish_handle_reflow=1` fish's native handler repaints. The template computes hard-newline segment rows from the current command line, including fish syntax indentation and pending wrap, and does not carry a scalar hard-break count between resizes. The engine waits for the cursor reply to a resize signal and deletes extra reflowed header rows only when the prompt generation, fish resize geometry, terminal size and old-header ownership are confirmed. It soft-clears rows with `CSI K` (not `CSI 2K`, which VTE pads to full width) and restores `DECAWM` when off; a header top already in scrollback only erases confirmed old-header cells without DL, and insufficient or unknown geometry preserves the screen until a fresh prompt. pwsh gets F12 immediately. Header rows are painted with `CSI K` for the same reflow reason. `vim`, `less` and other full-screen programs take the alternate screen, where the header is not visible; tracking stops when the command starts and the next prompt starts a new anchor.

Asynchronous segments compute on a per-behavior worker thread and render from an engine-owned cache. When a result arrives at a visible prompt, the engine re-renders and repaints the header in place without a new ack, using the tracked cursor offset so the input row and its buffer are untouched even when the input wraps. A TTL timer can trigger the same refresh while the prompt is idle; no timer computes while a command runs. The segment cache, cancellation and refresh rules are in [segments.md](segments.md#asynchronous-segments); the prompt-phase rules are in [protocol.md](protocol.md#refresh).

The resize repaint decisions, implementation notes and known limits are recorded in the [resize repaint note](notes/2026-12-18-resize-repaint.md).

The instant header is painted before the shell starts. The old implementation moved the cursor up a fixed number of rows and overwrote the area in place. That approach raced with the shell, so the interim version leaves the instant rows above the real header instead of erasing them. The double line at startup is that interim behaviour. `instant-prompt #false` disables it. A cleaner in-place redraw is tracked in issue #125.

## Compatibility survey

The matrix below was run against the old engine, with the instant prompt disabled unless noted. The new engine must keep these cases passing.

| Area | Cases | Result |
| --- | --- | --- |
| Multi-line prompt | zsh 5.9.2, bash 5.3.20, fish 4.9.3, pwsh 7.7.0 | Passed |
| Transient | zsh `zle-line-finish` + `reset-prompt` (old engine survey) | Passed for zsh |
| Transient | fish `fish_transient_prompt` + `--final-rendering`; pwsh PSReadLine Enter handler + `InvokePrompt`; bash + ble.sh `prompt_ps1_final` | Current templates, covered by `tests/transient.rs`; not part of the old survey |
| Transient | bash without ble.sh | No transient mechanism; keeps the full prompt |
| Shell integration | OSC 133 `A/B/C/D` for zsh, fish, pwsh and bash; OSC 633 `A/B/C/D/E/P` with `F/G`, `H/I`, `P;Prompt`/`P;ContinuationPrompt`/`P;IsWindows` and `EnvSingle*` when the terminal is VS Code/VSCodium | Current templates, covered by `tests/osc.rs` (including resize bursts while idle, running and in a multi-line continuation); command decorations checked in a headless VSCodium 1.143 window for zsh, fish, pwsh and plain bash; zsh real-injection path verified with nonce/environment reporting; the prompt-time `{env:VAR}` consumer is covered by `tests/environment.rs` for all four shells while VS Code's `EnvSingle*` consumer has no public UI assertion; plain bash falls back without `E` and reports `HasRichCommandDetection=False` when a user `DEBUG` trap or bash-preexec owns `DEBUG`, checked at every prompt and at init (with `functrace` enabled before `prompt.rc`), and covers subshell compounds, `HISTTIMEFORMAT` and full history lines while it owns the trap; a direct `p11k` profile was checked separately (trusted nonce, rich hover, decorations, command navigation, rerun, no environment reporting) and kept decorations/navigation after a burst of window resizes |
| Shell plugins | bash + ble.sh + fzf; zsh + zsh-autosuggestions + zsh-syntax-highlighting + fzf + zoxide; fish + fzf + zoxide; pwsh + PSReadLine | Passed for typing, Ctrl-R and resize |
| Multiplexers | tmux 3.8, zellij 0.46.0, screen 5.0.2 | Passed for start, typing and resize |
| Terminal | kitty 0.51.1 through Umbriel directed input | Passed for typing and column resize |
| Cursor tracking and wrapped refresh | zsh, bash, fish and pwsh in tmux; zsh wrapped refresh and resize in foot 1.29.0, kitty 0.51.1, Alacritty 0.17.0, Ghostty 1.4.0, Ptyxis 50.1 and GNOME Terminal 3.60.0; fish wrapped refresh in Ptyxis and GNOME Terminal; fish wrapped shrink resize in foot, kitty, Alacritty, Ghostty, Ptyxis and GNOME Terminal; pwsh resize in Alacritty and foot; fish narrow-first, repeated 69/92, 69/92/69/92/45 and 45/69/92 column resizes in tmux; fish 68/139/104/139/68/139 resize runs in foot, 49/102/76/102/49/102 in GNOME Terminal, 45/92/69/92/45/92 in Alacritty, 40/83/62/83/40/83 in Ghostty and 38/80/59/80/38/80 plus 38/30/59/80/38/80 in Konsole 26.12 | Passed for tmux, kitty, foot and the listed GUI runs; emoji grapheme widths covered by unit tests and a tmux probe. GNOME Terminal and Ghostty show the single current header and complete wrapped input. Konsole 26.12 reflows completed lines but not the active wrapped input row; the fish template repaints that input after a cursor pre-move and the listed runs keep the current header, history and input. Alacritty keeps the full history in scrollback and can expose the previous header's first row above the current header after the final grow; see the scrollback residue limit in `protocol.md`. `fish_handle_reflow=0`, the resize notification and cached prompt markers are covered by the tmux/Kitty/foot/GNOME/Alacritty/Ghostty/Konsole runs. |
| Alternate screen | vim, less | Header hidden, restored after exit |
| Job control | Ctrl-Z, `fg` | Header shows the stopped job and the exit status |
| Long input | Input wider than the terminal | Wraps correctly, header stays in place |

The old survey found that bash and pwsh had no native transient mechanism. The current templates add a PSReadLine Enter handler for pwsh and use ble.sh when bash loads it; plain bash keeps the full prompt.

The survey ran each shell in a tmux session at 100x30 with a clean rc and the instant prompt disabled. Each case typed a command, opened the shell's history search, and resized the window to 70x24; the pane was captured after each step. The zellij and screen cases nested the same shell setup. The kitty case used an Umbriel session with directed input and a column resize from 738 to 584 pixels.

Not covered by the survey:

- transient behaviour of the current shell templates; it is covered by `tests/transient.rs` rather than this survey;
- custom line editors other than ble.sh;
- Windows and ConPTY, which the project does not support.

## Known limits

- The interim instant prompt leaves two headers on screen at startup (#125, #113). It is a documented stopgap with an option, not a compatibility failure.
- Ctrl-C updates the previous prompt directory in the engine. zsh re-runs its prompt, so the next command folds consistently; fish does not re-run `fish_prompt` on Ctrl-C and keeps the old ack fold until the next prompt, and pwsh's Ctrl-C re-prompt is unverified. This is a shell-specific tradeoff; the next prompt uses the recorded directory.
- Plain bash has no native preexec hook. It installs a `DEBUG` trap that reports `E`/`C` and rich detection when no user `DEBUG` trap or bash-preexec owns `DEBUG`, reports a compound with subshells once through a per-prompt marker, hides `HISTTIMEFORMAT` from the history read, and checks ownership at each prompt; with a user trap, bash-preexec or a runtime `trap ... DEBUG` it falls back to `PS0`/`PROMPT_COMMAND`, emits `P;HasRichCommandDetection=False`, keeps no `E`, and a command excluded from history can miss `D`. Bash with ble.sh uses real `PREEXEC`/`POSTEXEC` hooks.
- OSC 633 uses `VSCODE_NONCE` when the terminal provides it and consumes it; without the variable, `E` and `EnvSingle*` carry an empty nonce field, `P;Cwd` omits it and VS Code treats those values as untrusted. The wire markers are covered by `tests/osc.rs`; decorations were checked in a headless VSCodium 1.143 window for all four shells, and the zsh real-injection path supplied a nonce that the terminal accepted (rerun did not ask for untrusted confirmation), but there is no automated VSCodium GUI assertion. A direct `p11k` terminal profile is not injected by VSCodium, but VSCodium still supplies `VSCODE_NONCE`; markers are trusted and decorations/rerun work, while environment reporting is inactive because `VSCODE_SHELL_ENV_REPORTING` is only set in the injection path.
- OSC 633 coverage follows what each shell can report: `F/G` and `P;ContinuationPrompt` come from zsh/bash `PS2` (pwsh also reports `ContinuationPrompt`); `H/I` cover zsh's right prompt and the fish right prompt; `P;PromptType`, `P;Task`, `SetMark` and `EnvJson` are not emitted. VS Code environment reporting activates only with `VSCODE_SHELL_ENV_REPORTING`. The prompt-time environment used by `{env:VAR}` and future segments is written separately to `P11K_ENV` before every prompt and does not depend on VS Code's reporting.
- pwsh reports `D;0` or `D;1` rather than the native exit code, following VS Code's own prompt integration and avoiding a stale `$LASTEXITCODE`; bash captures the status before user `PROMPT_COMMAND` hooks run.
- A header wider than the terminal wraps, which moves the input line down. Width calculation and truncation belong to the render work.
- Other prompt managers (powerlevel10k, oh-my-posh, starship) replace the same prompt and must not run at the same time.
- ble.sh passed the basic matrix. Other plugins that replace or wrap the bash line editor can change redraw timing and need their own tests.
- The old interactive survey covers Linux only; it was not repeated on macOS. The automated suite (`just verify` and `nix flake check`) runs on Linux and Intel macOS, verified on a macOS 14 Sonoma VM; Apple Silicon macOS runs the same suite in CI.

## References

- Issue #125, instant prompt refactoring.
- Issue #113, double line at startup.
- Issue #888 in powerlevel10k, the transient prompt mechanism used as the zsh reference.
- fish prompt documentation, `fish_transient_prompt`.
