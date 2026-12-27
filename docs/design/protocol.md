# Prompt protocol

The engine and the shell divide the prompt area into reserved header rows and the input row. The
shell owns the input row and its line editor; the engine owns the header and returns the shape the
shell needs. This document records the ack wire format and the order of the handshake.

## Prompt-ready signal

The shell prints `ESC ] 1337 ; p11k ; p ; <generation> BEL` after the reserved rows and before the
input row. The generation is the prompt request that produced the header. The terminal ignores the
unknown OSC; the engine removes it from the forwarded stream and paints the header only when its
generation matches the pending or most recently acked header.

Fish also prints a resize notification from its WINCH handler:
`ESC ] 1337 ; p11k ; r ; <resize generation> ; <prompt generation> ; <columns> ; <rows> ;
<cursor offset> ; <reflow> ; <pending wrap> ; <geometry known> BEL`. The fields are decimal
numbers; `reflow` is 1 when `fish_handle_reflow=1`, `pending wrap` reports a cursor pending at the
last column, and `geometry known` is 0 when the handler could not read the terminal size or
command line. The engine removes the marker and associates the notification with its prompt
generation and the current terminal size. When `fish_handle_reflow=0` the handler emits the
notification and a prompt marker at the prompt row without repainting the prompt or input; when
`fish_handle_reflow=1` the native fish handler still runs `commandline -f repaint` and emits the
prompt marker. A prompt marker that fish reprints from its cached prompt string on a later
keypress is matched against the most recent resize notification for the same prompt generation.
A notification whose prompt generation, size or geometry does not match the prompt signal cannot
authorise row deletion.

## Shell-integration markers

The engine and the shell templates emit terminal shell-integration markers for every prompt and
command. Two protocols share the command lifecycle:

- FinalTerm's **OSC 133** (`A` prompt start, `B` prompt end, `C` command executed, `D` execution
  finished with an exit code) is the default for terminals such as kitty, foot, WezTerm and
  Zellij.
- VS Code/VSCodium's **OSC 633** adds `E` (command line), `P` (properties), `F/G` (continuation
  prompt), `H/I` (right prompt) and environment reporting to the same `A/B/C/D` lifecycle. It
  is selected when `TERM_PROGRAM` is `vscode` or `vscodium`, or when `TERM_PROGRAM` is absent and
  a `VSCODE_*` terminal variable is present. An explicit non-VS Code `TERM_PROGRAM` (for example
  `kitty` inherited from a nested terminal) selects 133 even when VS Code variables leaked in.
  `P11K_OSC=133` or `P11K_OSC=633` overrides detection. The engine passes the selection to the
  shell as `P11K_OSC`; each template reads and unsets it, so user commands and nested p11k
  sessions do not inherit the outer protocol choice.

VS Code/VSCodium normally injects its own shell integration scripts. p11k takes over the shell
prompt, so its templates emit 633 themselves. Under the zsh injection (`VSCODE_INJECTION=1`) the
engine loads the user's real `.zshrc` from `USER_ZDOTDIR` instead of VSCodium's wrapper, which
would install a second integration. `VSCODE_NONCE`, when present, is consumed by the template and
attached to `E`, `P;Cwd` and `EnvSingle*`; it is not inherited by user commands.

The markers are emitted where their information is known:

- `A` is written by the engine at the first header row on every paint (`133;A;redraw=0` or
  `633;A`). With no header rows it goes on the input row. When p11k has no theme to draw, a
  marker-only prompt still writes `A` on the input row after the prompt-ready signal, so the
  shell's `B/C/D` remain paired with `A`. `redraw=0` is the shell-redraw extension described
  below. Writing `A` on every paint keeps terminal prompt tracking on the rows actually drawn
  after a resize, pwsh F12 redraw, Ctrl-L or another prompt redraw.
- `B` is part of the shell prompt string after the prompt's left text and before user input. It is
  written only after a valid ack, the same condition under which the shell prints the prompt-ready
  signal that makes the engine write `A`. On a failed ack the shell shows its fallback prompt with
  no markers. The transient prompt carries `A` and `B` around its single line.
- `C` and (on 633) `E` are written by the shell's preexec/accept hook before the command runs. `E`
  carries the command line, escaped as `\\`, `\x3b` and `\xHH` for backslash, semicolon and
  control bytes. The engine no longer writes `C` on Enter. Plain bash has no native preexec hook:
  when no user `DEBUG` trap visible at template init and bash-preexec (`bash_preexec_imported`) is
  absent, the template installs a `DEBUG` trap, turns on `functrace` (`set -T`) so subshells such
  as `(echo x)` run it too, and reports `E`/`C`/the command-submitted event before the command
  runs. The trap reads `history 1` with its entry number and uses the history text only when the
  entry is newer than the one seen at the previous prompt; otherwise it uses `BASH_COMMAND`.
  `HISTTIMEFORMAT` is hidden from that read so a timestamp does not enter `E`. This keeps `;`/`&&`
  lists and multi-line `for`/`if` commands whole, while `HISTIGNORE` and disabled history cannot
  reuse a stale line. A per-prompt marker directory ensures a compound command containing a
  subshell, such as `(echo a); echo b`, reports `E`/`C`/the command-submitted event once even
  though the inherited trap runs in both processes; the prompt also uses that marker to report
  `D` when only the child reported. Each prompt checks that `DEBUG` still contains `_p11k_debug`;
  if a user trap, bash-preexec or ble.sh took it over, plain bash falls back to `C` from `PS0`,
  emits `P;HasRichCommandDetection=False` so an already-rich terminal downgrades, and writes no
  `E` or rich-detection property. `bash.rc` and `login.rc` turn on `functrace` before sourcing
  `prompt.rc`, because bash hides a DEBUG trap from a sourced file unless functrace was already on
  when the file was sourced; `prompt.rc` restores the user's original option when it does not
  install its own trap.
- `D;status` is written when the command finishes, before the next prompt. zsh, fish and bash
  report the shell's real exit status. pwsh reports `0` for success and `1` for failure, matching
  VS Code's prompt integration, so a stale `$LASTEXITCODE` from an earlier native command cannot
  leak into a failed cmdlet. Bash captures `$?` before any user `PROMPT_COMMAND` hook and reports
  it after the hook runs, so a user hook returning success cannot turn `false` into `D;0`.
- On 633 the shell reports the following properties and auxiliary sequences. The table lists
  what p11k emits and what it intentionally leaves to VS Code's own integration; p11k does not
  send empty or guessed values for features it does not have.

| Sequence | p11k | Condition and meaning |
| --- | --- | --- |
| `P;HasRichCommandDetection` | yes | `True` for zsh, fish, pwsh, bash with ble.sh and plain bash while its `DEBUG` trap owns `DEBUG`; `False` on the plain bash `PS0` fallback so a terminal that previously saw `True` downgrades |
| `P;Cwd=<escaped path>` | yes | every 633 prompt with an ack; carries the nonce when `VSCODE_NONCE` is set |
| `P;Prompt=<escaped visible left prompt>` | yes | every 633 prompt with an ack and an input row; plain text comes from the rendered input row |
| `P;ContinuationPrompt=<escaped PS2>` | yes | zsh, bash and pwsh; omitted for fish |
| `P;IsWindows=False` | yes | every 633 prompt; p11k targets POSIX terminals |
| `F` / `G` | yes | zsh and bash `PS2` while p11k owns the prompt |
| `H` / `I` | yes | zsh `RPROMPT` and the fish right prompt when non-empty |
| `EnvSingleStart;1` / `EnvSingleEntry` / `EnvSingleEnd` | yes | only when `VSCODE_SHELL_ENV_REPORTING` names variables; full snapshot, values escaped, nonce attached |
| `P;PromptType` | no | p11k is not starship, oh-my-posh, posh-git or p10k; no proxy value is emitted |
| `P;Task` | no | p11k is not a task terminal |
| `SetMark` | no | used by VS Code's AI/Copilot terminal marks, not by shell integration |
| `EnvJson` | no | `EnvSingle*` carries the same environment snapshot |
| `F/G` on fish and pwsh | no | VS Code's own fish and pwsh scripts do not emit them either |

Command navigation (`Ctrl+Up`/`Ctrl+Down`, Scroll to Previous/Next Command, Select to
Previous/Next Command) has no separate OSC. VS Code's mark tracker derives the navigable command
positions from the command-detection records fed by `A/B/E/C/D`; it filters to commands that have
a final exit code from `D` and maps their prompt-start/command markers. `E` supplies the command
line, `P;HasRichCommandDetection` marks the detection as rich, `F/G` and `H/I` keep continuation
and right-prompt regions out of the command, and `P;Cwd`/`P;Prompt`/`P;ContinuationPrompt` support
the same detection. `633;SetMark` and `1337;SetMark` add explicit marks for VS Code's AI marks and
for mark-based navigation when command detection is absent; p11k emits rich command detection and
does not need `SetMark`.

Shell hooks are zsh `preexec`/`precmd`, fish `fish_preexec`/`fish_postexec`, pwsh's
`PSConsoleHostReadLine` wrapper and prompt function, and ble.sh's `PREEXEC`/`POSTEXEC` for bash.
Plain bash uses a `DEBUG` trap for `E`/`C`/`c` when it owns `DEBUG`; otherwise it emits `C` from
`PS0`. `D;status` always comes from `PROMPT_COMMAND`, capturing `$?` before user hooks and
watching the history count for commands that do not raise a trap. Fish 4.9's own OSC 133 prompt
marking is disabled with `--features=no-mark-prompt` so the terminal sees only p11k's markers. The
pwsh wrapper covers Enter, Ctrl+O/AcceptAndGetNext and custom accept bindings, not only the Enter
key handler used for transient folding.

The old prompt is not repainted while a command runs: the shell has no active input row then, and
moving a header over output or a full-screen program would corrupt it. The next prompt is marked
with `A` when its header is painted. `133;A;redraw=0` only disables prompt clearing on a
shell-redraw terminal; it does not make a non-reflowing terminal wrap old lines, and this path
therefore assumes the terminal reflows on width changes (see the known limits).

The engine's prompt-ready signal (`OSC 1337 ; p11k ; p ; gen`) is a separate protocol. The engine
removes that signal from the forwarded stream; OSC 133/633 markers are forwarded to the terminal.
The engine does not read the command line; exit status and the related prompt state arrive
through the prompt state snapshot described below. The OSC markers are for the terminal.

## Ack

The engine writes the ack atomically to `P11K_ACK`. The format is line-oriented and has nine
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
<prompt text>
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
- `prompt text` is the visible text of the input row's left prompt, without shell encoding. It is
  empty when there is no input row. The shell reports it as VS Code's `P;Prompt` property; the
  value must not contain a line break.

The engine writes `ack.tmp` and renames it over `ack`. A failure leaves any previous ack file
untouched. The shell reads the ack after it announces the prompt state and removes it only when
the generation matches its current request. An ack from an older generation stays in place until
the engine overwrites it or the next prompt removes it before announcing. The ack lines themselves
are raw values; only the prompt strings carry shell syntax.

## Environment snapshot

`{env:VAR}` and prompt-time segments must see what the shell has exported now, not what the
engine inherited when p11k started. `P11K_ENV` names a file in the session directory (mode 0600,
precreated empty by the engine; the directory itself is 0700 and lives under `$XDG_RUNTIME_DIR`
when available, otherwise in the platform temporary directory). Before writing `h<TAB><generation>`
to `P11K_ANNOUNCE`, the shell truncates and writes this file with its full exported environment.
The write finishes before the announce, so the engine reads the snapshot for that generation
rather than a partial or previous one.

The format is one NUL-terminated `KEY=VALUE` record per variable:

```text
KEY1=VALUE1\0KEY2=VALUE2\0
```

The shell appends one generation record after the exported environment:
`P11K_ENV_GENERATION=<generation>\0`. The reader removes this record from the environment map
and keeps it as snapshot metadata, so no segment or `{env:...}` template can observe it. The
value is the generation of the prompt announce that follows the write.

A key cannot contain `=` or NUL. A value may contain `=`, newlines and non-UTF-8 bytes; only NUL
is impossible in a Unix environment entry. Duplicate keys keep the last entry, and entry order is
unspecified. zsh, bash and fish run `env -0` from PATH with the file as stdout (resolved through
the shell's PATH so sandboxed or Nix environments without `/usr/bin/env` work). pwsh resolves `env`
from PATH and copies raw standard-output bytes into the file, because text redirection would
re-encode NUL separators and non-UTF-8 values. A shell builtin does not preserve arbitrary bytes
across all four shells; zsh, bash and fish cannot hold NUL in a variable, and PowerShell's
environment provider is text.

The engine reads and parses the file when it handles `Prompt(generation)`, before planning
asynchronous segments or creating that prompt's `RenderContext`. The parsed snapshot is shared by
the header, the input row, the async plan and every async worker job for that prompt. Renders for
a running command and for the next input row keep the last prompt snapshot until the next prompt
replaces it.

An empty file is not a valid snapshot. A missing, unreadable, empty or malformed file, a
snapshot with no variables, or a generation that does not match the prompt announce, makes the
engine log the failure reason (never a key or value) and use the environment inherited at
engine start for that prompt. Supported shells append the generation record only after
`env -0` succeeds, so a failed environment write cannot pass validation. The fallback covers a
failed write, an unset `P11K_ENV`, or a session without templates.

The snapshot is the full exported shell environment at the prompt. It includes the p11k session
variables that remain exported at that point (`P11K_ACK`, `P11K_ANNOUNCE`, `P11K_ENV`,
`P11K_ENGINE_SESSION`, ...); the templates still unset `P11K_ENGINE`, `P11K_OSC` and the VS Code
injection variables before the snapshot, as they did before. The snapshot stays in the session
directory, is removed with it on a clean exit, and never appears on the terminal. A crash leaves
it in the runtime or temporary directory, which the OS clears at logout or reboot.

## Prompt state snapshot

Prompt-time segments need shell state that is not exported: the logical working directory, exit
status, pipeline statuses, command duration, background jobs, history number and prompt-editing
state. `P11K_STATE` names a separate file in the session directory (mode 0600, precreated empty
by the engine). Before writing the announce, the shell writes this file after the environment
snapshot. The format is the same NUL-terminated record format:

```text
FIELD1=VALUE1\0FIELD2=VALUE2\0
```

The fields are:

| Field | Meaning |
| --- | --- |
| `GENERATION` | The prompt generation this snapshot belongs to. The engine uses the snapshot only when it matches the announce generation. |
| `PWD` | Logical working directory (`$PWD`) |
| `EXIT_STATUS` | Exit status of the previous command; `0` on the first prompt. A prompt without a command, such as a redraw or an empty line, keeps the last command's status. pwsh reports `0` for a successful command, `1` for a PowerShell error that belongs to the last history command, and the native `$LASTEXITCODE` for a failed external command. In bash, when a user DEBUG trap takes over DEBUG without bash-preexec and a command is not added to history (disabled history or `HISTIGNORE`), the shell cannot detect that the command ran and keeps the previous status. |
| `PIPESTATUS` | Pipeline statuses separated by spaces. zsh, bash and fish report them; the first prompt is empty. pwsh leaves the field empty. |
| `FIRST_PROMPT` | `1` for the first prompt of the shell, `0` afterwards. |
| `DURATION_MS` | Duration of the previous command in milliseconds. Absent on the first prompt. pwsh uses the start and end times from `Get-History`. Bash uses its DEBUG trap or a bash-preexec preexec hook; when a user DEBUG trap takes over without bash-preexec, the PS0 fallback cannot record the command start and the field is empty. |
| `BACKGROUND_JOBS` | Number of background jobs at the prompt. fish counts jobs, not processes in a pipeline. pwsh counts running jobs only. |
| `HISTORY_NUMBER` | Number of the previous command in the shell history. zsh uses `HISTCMD` minus one, bash uses the last history entry number, fish uses the history entry count, and pwsh uses the newest `Get-History` id. A fresh shell reports `0`; a shell that loaded a history file can start at a higher number. pwsh leaves the field empty when history is empty. |
| `KEYMAP` | Prompt keymap name. zsh reports `viins`, `vicmd`, `vis`, `viopp` or `main` from its zle hooks; pwsh reports `viins` or `vicmd` when PSReadLine is in Vi edit mode and `main` otherwise. |
| `OVERWRITE` | `1` or `0` overwrite mode. zsh updates it from `$ZLE_STATE`; the other shells report `0`. |
| `REGION` | `1` or `0` visual-region state. zsh updates it from `$REGION_ACTIVE`, mapping every nonzero value to `1`; the other shells report `0`. |
| `PER_DIRECTORY_HISTORY` | `global` or `local` when zsh has `_per_directory_history_is_global` set to a true or false value; otherwise empty. |

All four shells report `PWD`, `EXIT_STATUS`, `FIRST_PROMPT`, `DURATION_MS`, `BACKGROUND_JOBS`
and `HISTORY_NUMBER`. The value of `PWD` is the logical path from the shell, which can differ
from the engine's physical cwd after a symlink.

The engine parses the file when it handles `Prompt(generation)`, before planning asynchronous
segments or creating that prompt's `RenderContext`. The parsed state is available as
`RenderContext.prompt_state`; the physical cwd remains `RenderContext.cwd`. Renders for a running
command and for the next input row keep the last prompt state until the next prompt replaces it.

The engine uses a snapshot only when its `GENERATION` matches the announce generation. A
missing, empty or malformed file, a generation mismatch, or a state written by an older prompt
makes the engine log the failure reason (never a field value) and use an empty state for that
prompt. Supported shells always write the file; the fallback covers a failed write, an unset
`P11K_STATE`, or a session without templates.

## Editing state snapshot

The editing fields in `P11K_STATE` describe the prompt at the moment it is printed. While the
user edits the input line they can change without a new prompt, so zsh and pwsh also update the
separate `P11K_EDIT` file (mode 0600, precreated empty by the engine). Its fields are:

```text
GENERATION=<current prompt generation>\0KEYMAP=<keymap>\0OVERWRITE=<0|1>\0REGION=<0|1>\0
```

After writing the file, the shell appends `v<TAB><generation>` to `P11K_ANNOUNCE`. The engine
accepts the update only when the generation equals the current prompt generation and the prompt
is still editable. It overlays `KEYMAP`, `OVERWRITE` and `REGION` on the prompt state and
repaints the header in place using the tracked cursor offset (see Refresh). No new ack is written.
A missing, malformed or stale edit snapshot leaves the previous editing fields in place and logs
the failure reason.

zsh wraps `zle-line-init`, `zle-keymap-select`, `zle-line-pre-redraw` and the `overwrite-mode`
widget, and reports only when the normalized keymap, overwrite bit, region bit or generation
changes. It uses `add-zle-hook-widget` when available and falls back to widget aliases. In Vi
mode it normalizes the insert keymap to `viins`; `$REGION_ACTIVE` values other than zero become
`REGION=1`. pwsh installs a PSReadLine `ViModeChangeHandler` when the edit mode is `Vi`, maps
`InViCommandMode()` to `vicmd` and the other mode to `viins`, and leaves `main` for Emacs mode.
In that Vi mode it sets `ViModeIndicator` to `Script` so PSReadLine invokes the handler, and
chains a user-provided `ViModeChangeHandler` after writing the snapshot.

## Announce

The shell increments a per-session generation for each prompt and writes `h<TAB><generation>` to
the `P11K_ANNOUNCE` FIFO. Before that write it writes the environment snapshot and the prompt
state snapshot for the same prompt (see Environment snapshot and Prompt state snapshot). The
engine renders the prompt for that generation and writes an ack with the same generation. The
shell ignores an ack whose generation does not match its current request and keeps waiting; it
removes stale ack files before announcing. Unknown lines are ignored so a newer shell can add
messages without breaking an older engine.

Three events share the FIFO:

- `e<TAB><0|1>` says whether this shell reports command submission from a preexec/accept hook.
  zsh, fish, pwsh, bash with ble.sh and plain bash while its `DEBUG` trap owns `DEBUG` send `1`;
  plain bash on the `PS0` fallback sends `0` and keeps the Enter fallback.
- `c<TAB><generation>` says the shell really submitted a command for that prompt. The engine
  records the prompt's working directory for `same-dir` and leaves the editable prompt phase. A
  stale generation is ignored.
- `v<TAB><generation>` says the shell updated the editing state for the current prompt. The
  engine reads `P11K_EDIT`, validates its generation and updates the prompt state. It repaints
  the header without an ack, moving up by the tracked cursor offset when the input is wrapped. A
  stale generation is ignored.

Prompt requests, capability and command events are processed in FIFO order. For the event-reporting
shells the `c` event is written by the preexec/accept hook, so typeahead, Ctrl-O, custom accept
widgets and multi-line continuations cannot create or lose it. Plain bash on the PS0 fallback
cannot write the announce event because prompt parameter expansion is disabled; its PS0 appends a
zero-width `ESC ] 1337 ; p11k ; c ; <generation> BEL` command-start signal before the command
runs; the generation is expanded when PS0 is assigned. The engine strips the signal, matches it
by generation (a marker for a future request is remembered until that request, an older one is
ignored) and treats it like `c` for the same prompt, so command acceptance without an Enter byte
and typeahead also leave the editable phase before command output. The fallback marker also
advances `same-dir` like the `c` event.

If the ack does not arrive, the shell prints its fallback prompt without the prompt-ready signal.
The engine then does not paint rows the shell did not reserve, even if a late ack arrives after the
timeout. If an ack from an older prompt arrives late, its generation does not match the next
request, and its header is never painted for the wrong prompt.

## Transient prompt

The fold decision is made when a prompt is acknowledged. `same-dir` compares the current
prompt's working directory with the working directory of the last prompt following command
submission, in the same way p10k records the directory at line finish. The engine records the
current prompt's directory when it receives the prompt request and advances the previous
directory when the shell's `c` event reports a real command submission. Plain bash has no preexec
hook; it uses the Enter fallback and its PS0 command-start signal, and an early command-start
marker that overtakes the prompt request advances the previous directory to that prompt's
directory. Ctrl-C advances the previous directory from the input stream in every shell, which is
why the shells that do not re-run their prompt after Ctrl-C keep the old ack's fold until the next
prompt. The first prompt has no previous directory and stays whole. The fold flag and the transient
string travel in the same ack as the prompt shape.

A prompt re-request before command submission, such as a pwsh F12/resize redraw or bash + ble.sh
running PROMPT_COMMAND a second time while starting, leaves the previous directory unchanged and
computes the same fold decision again. A refresh of the same generation does not change them
either. If the ack cannot be written, the shell still displays its fallback prompt; the directory
is recorded on the next command event or Enter/Ctrl-C, not when the ack fails. For plain bash the
fallback Enter still records the requested directory.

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
replaces the placeholder without changing the shell hooks. The transient row carries `A`/`B`
markers, and `C`/`D` follow from the same preexec/postexec hooks as a normal prompt.

## Order

```text
shell writes the exported-environment and prompt-state snapshots, increments the generation and announces prompt state
→ engine reads both snapshots, renders header and input row for that generation
→ engine writes the ack with the same generation
→ shell accepts the matching ack and installs the prompt strings
→ shell prints the reserved rows, the prompt-ready signal with the generation, the input row and B
→ engine paints the header and its A marker when a matching signal reaches it
→ user submits a command: the shell's preexec hook writes E/C and sends c<generation>
→ shell runs the command; its old prompt is history, not a live prompt
→ the shell's postexec/precmd hook writes D;status before the next prompt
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

A matching pending signal paints the new header. It resets the phase to `Prompt` unless a command
for that generation was already submitted by typeahead, a pre-signal `c` event or the fallback
command-start signal; in that case it stays `Running`. A signal matching the last header is only a
refresh in `Prompt` or `Typing`; in `Running` it is ignored, so a stale redraw or an OSC sequence
printed by a command that started after a prompt Enter cannot paint over its output. Other signals
leave the phase unchanged.

Command submission leaves the editable phase for every accept path. A `c` event, the PS0 fallback
command-start signal or an Enter byte sets `Running`, clears the painted-header snapshot and
disables in-place refreshes. Enter consumed while a prompt request is still pending (typeahead)
and a command-start event received before the prompt signal still paint the reserved header, but
the phase stays `Running` afterwards. A prompt re-request therefore restores a visible prompt only
for a shell that reports command submission and only when no command was submitted in between.

A control byte aborts a partial CSI or OSC sequence. CR or LF after an `Esc` counts as Enter, so
finding a vi-mode or fish submission leaves the prompt state. In an emacs keymap where `Esc`
followed by Enter is a no-op, this can leave the phase in `Running` until the next prompt signal.
Ctrl-C clears the painted-header geometry and blocks in-place refreshes until the next prompt is
painted, because the shell prints a new line after the interrupt.

Typeahead entered before the next prompt request cannot be attributed to that prompt from the
Enter byte alone. Between the prompt signal and the command-start event (`c` or the PS0 marker),
the new prompt is briefly in the editable phase; a ready asynchronous result or a due timer can
repaint the header in that window. The command-start marker's generation limits the risk to that
short interval; closing it fully would require holding refreshes until the pty input is drained.

A refresh re-renders the current prompt's header at the current terminal size. When the header
row count stays the same, the engine paints the new header in place and keeps the current
generation; this path serves Ctrl-L, `zle reset-prompt`, resize and asynchronous results. An
asynchronous or timer refresh whose header rows, content and geometry match the header already on
screen skips the terminal write; shell redraws paint unconditionally because the rows may have
been cleared or reprinted. A
shrink can paint fewer rows than the shell reserved; the reserved count
stays with the current prompt, so growing back within it needs no new handshake. Growing past
the reserved count reports that a new handshake is required and paints nothing.

### In-place repaint geometry

Moving up from the cursor reaches the header only when the move accounts for the cursor's row
below the first input row. The shell line editors do not report that row, so the engine tracks
the terminal cursor during the editable phase. Immediately after a prompt signal that paints or
refreshes, it writes a cursor-position query (`CSI 6n`). The left prompt, header paint and input
output that follow are buffered until the reply arrives, then replayed into a cursor model built
on the ANSI parser from `vte`. The model follows cursor movement, wrapping, scrollback, scroll
regions, origin and autowrap modes, saved cursors and the alternate screen. Text is measured by
grapheme cluster with the same width function as the renderer, so emoji modifiers and joined
emoji advance by their terminal cell width instead of the sum of their code points.

The prompt row is recorded when the prompt's initial header paint ends. A paint can remove
reflowed rows above the header or hit the top of the screen, so the row at the prompt signal and
the final first input row can differ; recording the cursor after the paint keeps the anchor in
step with the rows that are actually on screen. The model treats the last text grapheme as
pending until the next character or control sequence proves the cluster complete; its effective
cursor includes that cluster when a refresh computes the offset.

An in-place refresh computes the cursor offset from the prompt's first input row. When the
cursor is on that row the movement is `header rows`; when the input, left prompt or a prior
paste has moved it down, the movement is `header rows + offset`. The paint starts at the header
top, rewrites the header rows, restores the cursor, and leaves the input rows below untouched.
A carriage return precedes the prompt-start marker because Ghostty moves the cursor down when
`133;A` arrives in a non-zero column, which happens after the upward move when the cursor is
wrapped. A refresh is skipped when the header top has scrolled above the screen, the cursor is
above the prompt row or a full-screen application has switched to the alternate screen, and
deferred while the cursor anchor is still pending. A resize drops the model until a shell redraw
signal starts a new anchor. When the shell starts a command, tracking ends; command output and
full-screen programs are not tracked.

Shell and application cursor queries share the reply stream with the engine's query. The engine
records every cursor-position query in the pty output with the ANSI parser, including split
sequences and parameter forms such as `CSI 06 n`, `CSI 6;1 n` and `CSI 6;n`, and forwards their
replies to the pty unchanged; only the reply to its own prompt query is consumed. Replies to other
queries are passed through as ordinary terminal input. The terminal must answer cursor-position
queries. If no reply arrives within one second, the anchor is dropped, a warning is logged once,
and in-place refreshes stay disabled until a resize changes the layout. Expired expectations are
removed from the front of the query queue only: an older shell query timing out keeps a newer
pending anchor, while an expired anchor disables tracking.

Synchronous segments render at prompt time. An asynchronous segment renders from the cache owned
by the main thread and computes on its own worker; a result for the current prompt is another
header refresh, and the input row remains the prompt-time snapshot. A result or timer refresh
arriving while the cursor anchor is pending is retried when the reply arrives. A result that
arrives while the prompt signal or a command is in flight updates the cache without painting,
and the prompt paint or the next prompt uses it. A timer refresh starts only while the prompt is
idle and first re-plans the due behavior with the current context. A prompt re-request while the
prompt is
already visible (bash + ble.sh startup redraw, pwsh F12) keeps the prompt phase only when the new
ack reserves no more rows than the painted header and no command was submitted; a taller
re-request or a submitted command waits for the prompt signal. Generation matching makes a late
ack safe to discard. On a resize the engine keeps the current prompt snapshot, resizes the pty
immediately, and records the header snapshot last painted on screen. The previous header's
physical rows at the new width are computed from that painted snapshot; a resize back to the
old width therefore does not remove by a larger intermediate count. The resize refresh sends a
cursor-position query at the shell signal and holds the signal-following bytes until the reply
confirms the signal row. The reply row is the current prompt row for a resize prompt marker
placed at the first input row; fish's reflow-disabled handler moves to that row, emits the prompt
marker and restores the cursor below it. A resize refresh may delete rows only under one guard:
the prompt generation matches, a fish resize notification with known geometry matches the
terminal size and signal generation (or the shell has no resize notification), the old header
top is visible (`old_prompt_row - old_header_rows >= 0`), the old header has rows, and every row
to delete is confirmed to belong to the current p11k header. A missing cursor reply, stale
generation, unknown geometry, or a prompt row that cannot fit the new header preserves the
screen until a fresh prompt.

The unified deletion primitive soft-clears each extra row and deletes it with DL (`CSI M`) from
the bottom of the old header. Soft-clearing fills the row with spaces, writes one wrap-triggering
space and erases the cleared cells (`CSI K`, not `CSI 2K`: VTE pads a `2K` row to the full
terminal width, which would turn a short header row into an extra blank row on the next reflow),
leaving no content and a soft-continuation flag. With `DECAWM` off the primitive enables
auto-wrap around the soft-clear trigger and restores the previous mode afterwards. Soft-clearing
keeps a terminal that stores a deleted row in scrollback (foot) from bringing old header text
back when it later grows and reflows. The surviving top header rows are overwritten by the new
header. The terminal reflows the old prompt first; `133;A;redraw=0` keeps prompt-clearing
terminals on that reflow path.

A prompt signal that creates a fresh ack can be printed at a shell-cached prompt row rather
than the row the old header reflowed to (pwsh F12 after a resize). That repaint cannot treat
the signal row as the confirmed prompt row. It moves up by the new header rows, extra rows and
cursor offset with the terminal's top clamp, soft-clears and deletes the extra rows one at a
time from the top with the same soft-clear+DL primitive, restores the input row and paints the
complete new header from the top. This is the only repaint path that does not wait for a
cursor reply before deleting; it belongs to the fresh-ack paint path, not to the confirmed
resize refresh, and it never relies on the signal row being the reflowed prompt row.

If the old header top has already entered scrollback, DL is forbidden: the engine may only erase
the confirmed visible old-header cells above the rows the new header will cover, without
deleting or moving history, and leaves the prompt row unchanged. If the visible rows are not
confirmed to be old header cells, nothing is erased. A removal that reaches the top of the screen
before the new header fits is not performed.

bash and zsh reprint their old prompt and signal, which reaches the refresh path above. readline
clears its visible prompt lines and, for a multi-line prompt, redraws only the last line, so the
signal sits on that line. zsh resets and redraws the prompt when the window size changes. fish
keeps its native WINCH handler when `fish_handle_reflow=1`: the handler records the resize
generation and dimensions and emits the resize notification, and the native handler runs
`commandline -f repaint`. When `fish_handle_reflow=0` the template does not use F12, `CSI 18 t`,
or `SIGUSR1`; its handler records the generation and dimensions, emits the notification and a
prompt marker at the prompt row without repainting the prompt or input. Konsole is the
exception: it reflows completed lines but leaves the active wrapped input row and its cursor on
the first row. The template detects Konsole through `KONSOLE_VERSION`, moves the cursor down by
the rows fish's repaint moves up, and calls `commandline -f repaint` so the input is redrawn at
the reflowed prompt row. The pre-move is the old cursor offset plus the reserved header rows
after a fresh prompt; after the first redraw it subtracts the hard first-row break Konsole
leaves between the prompt row and the continuation rows (`1` when growing, `ceil(old / new)`
when shrinking), and later redraws subtract nothing because the input stays soft-wrapped. The
redraw branch suppresses its own delta while that repaint runs. For a visible-prompt redraw fish prints no reserved header rows
because the engine owns them; it emits the signal and `B` against the existing ack (`A` is
painted by the engine) and moves the cursor by the difference the prompt reset did not apply.
The template computes the input rows from the current command line on every resize repaint:
each hard-newline segment has its own visible width (including fish's prompt width and the
syntax indentation supplied by `fish_indent --only-indent`), the current segment has a prefix
width through the prompt, `segment_rows = max(1, ceil(width / cols))`, and
`cursor_rows = floor((prefix - 1) / cols)` preserves the terminal's pending-wrap semantics.
`rows_before_cursor` sums the completed segment rows and the current cursor row. The cursor
movement combines those rows with fish's previous prompt-row count and the terminal-reflowed
hard first-row break; no scalar hard-break count is carried between resizes. `_p11k_model_rows`
tracks only the Header physical rows reserved by the ack, is set after a fresh ack and
preserved on resize, and is cleared only when geometry is unknown; an unknown geometry
notification forbids deletion until a fresh prompt. A resize while a command runs is detected at
the next prompt, because fish may not have seen the new size in `fish_postexec`; that prompt
always requests a fresh ack and re-emits properties, so the header, `P;Cwd` and `E` reflect the
final width. pwsh has no resize event, so its template binds F12 to PSReadLine's `InvokePrompt`;
the engine writes the standard F12 sequence while the prompt is active. F12 is retained only for
pwsh. The handler marks that prompt invocation as a redraw, so the prompt function keeps the
rows already on screen and prints only the rows a taller terminal added; it requests a new ack
for the new height, the engine recomputes the same fold decision because the previous prompt's
directory only changes when a command line finishes, and paints the new header over the old
header rows; `InvokePrompt` redraws the current input without submitting the buffer. The extra
rows keep a taller header from covering the line above the prompt, which can be command output.
`InvokePrompt` takes no Y argument: PSReadLine's cached initial row is the first input row, also
when the input wraps, so the prompt is redrawn from that row and the new header covers the old
header rows. This keeps repeated width changes from stacking one header per resize. Resize is
ignored while a command runs, because the header must not move over its output. The resize
repaint decisions and the limits behind this order are recorded in the
[resize repaint note](notes/2026-12-18-resize-repaint.md).

A fish WINCH emits the resize notification and leaves the previous header geometry to the
engine. With `fish_handle_reflow=1` the native handler repaints the prompt string from the
existing ack and emits the prompt signal. With `fish_handle_reflow=0` the template's handler
does not call `commandline -f repaint`; it moves the cursor to the reflowed prompt row, emits
the notification and prompt signal, then restores the cursor to the input row. The template
does not bind F12 for fish and the engine has no fixed-delay fallback. A later prompt signal
reprinted from fish's cached prompt string on a keypress reuses the latest matching resize
notification for that prompt generation so the engine can refresh the header again.

Known limit: a prompt started in a short terminal reserves a clipped header height. Growing the
terminal later needs a new prompt request before the extra rows exist; bash and zsh do not
re-announce the header on resize, and fish reprints the previous ack on a visible-prompt resize,
so they show the clipped layout until the next prompt. pwsh requests a new ack on its F12
redraw.

Known tradeoff: Ctrl-C records the current directory as the previous one, and zsh re-runs its
prompt so the next command folds consistently. fish does not re-run `fish_prompt` on Ctrl-C; its
current prompt keeps the fold from the old ack until the next prompt. pwsh's PSReadLine Ctrl-C
re-prompt has not been verified. The shell-specific line-finish behavior is the reason for the
difference; the next prompt always uses the recorded directory.

Known limit: rows that terminal reflow has already moved into scrollback are not removed. When
the old header top is in scrollback, the engine only erases confirmed old-header cells in the
visible overlap above the new header and forbids DL; earlier copies that terminal reflow already
moved into scrollback remain there and are diagnostic only. The visible viewport carries the
single current header, complete input and the terminal's cursor position. Terminals can also
scroll reflowed history into scrollback to keep the cursor row; Alacritty, tmux and the other
tested terminals do this at some widths. Konsole 26.12 reflows completed lines but leaves the
active wrapped input line on its first row and keeps the cursor on that row; the fish template
compensates by moving the cursor before `commandline -f repaint`, so the 38/80/59/80/38/80 and
38/30/59/80/38/80 column runs keep the current header, history and wrapped input. In a
controlled Alacritty run starting at 92 columns with the 45/92/69/92/45/92 curve, the previous
header's first row stayed in scrollback and reappeared above the current header after the final
grow, separated by one blank row; the scrollback retained the full history. This scrollback
residue in Alacritty is not removed by a resize refresh and is not covered by the matrix claim
below.

Known limit: a terminal that restores scrollback rows when its height grows (tmux) can bring
earlier clipped header rows back above the prompt. When a prompt was painted in a terminal
shorter than its header, growing the height while that prompt is visible can leave old rows above
the new header: bash and pwsh can keep an old ruler, and fish can keep an old ruler and a TOP
row. The new header, input row and buffer are correct, and command output above the prompt is
preserved. The old rows stay on screen until later output or scrolling moves them out of view; a
new prompt does not remove them. The earlier implementation also left a fragment in this case.

A wrapped input buffer moves the cursor off the first input row. Edit, asynchronous and timer
refreshes include that offset in their upward movement, so the header updates and the wrapped
input rows remain intact. A resize uses the row-removal path above and records the prompt row
after the initial paint, so row removal and clamping are reflected in later in-place refreshes;
the wrapped input and the previous command output remain in place. The resize tests cover all
four shells at a width that reflows the header, and the GUI terminal checks cover the same
shrink path in tmux, foot, kitty, Alacritty and Ghostty.

The pwsh template binds F12 for the resize redraw, so F12 is reserved while p11k runs with
pwsh; rebinding it after startup disables the automatic resize redraw until the next prompt.

Known limit: the row-removal path requires the terminal to reflow content when its width
changes. `133;A;redraw=0` only stops a shell-redraw terminal from clearing the live prompt; it
does not make a non-reflowing terminal wrap old lines. On a terminal that keeps old rows in place, a
shell redraw leaves only `new_header_rows` above the cursor while the engine still counts
`old_header_rows + reflow_extra_rows`; DL (`CSI M`) then removes history rows above the prompt. The
old in-place clearing had the same assumption. Modern GUI terminals checked here reflow: kitty,
foot, Alacritty, GNOME Terminal (VTE), Ghostty and tmux were run. Classic non-reflowing
terminals such as xterm, st without a reflow patch, and GNU screen are not supported; urxvt
reflows only in some modes. A geometry unknown notification from the fish handler forbids the
row-removal path until a fresh prompt. A
terminal that clears the live prompt on resize without honouring `redraw=0` has the same failure
mode; kitty has supported `redraw=0` in every version that clears prompts, and Ghostty implements
the extension (not run). A terminal without DL would fail differently; DL is part of ANSI/VT and
present in the tested terminals.

Known limit: plain bash reports `E`/`C`/`c` through a `DEBUG` trap while it owns `DEBUG`. A user
`DEBUG` trap visible at init (detected with `bash.rc`/`login.rc` enabling `functrace` before
`prompt.rc`), bash-preexec, ble.sh, or a `trap ... DEBUG` set at runtime takes over; the next
prompt detects that and returns to the `PS0` fallback, which emits `C` and
`P;HasRichCommandDetection=False` after a complete line and writes no `E`. The command that ran
while the trap was being replaced can report `D` without `E`/`C`. On the fallback, `D;status` comes
from `PROMPT_COMMAND` by comparing the history count, so a command excluded from history can miss
`D`; while the `DEBUG` trap owns `DEBUG`, a command with a history entry disabled still reports `D`
because the trap (or the shared marker for a subshell) set the submitted state. `set -T` only
enables trap inheritance; it restores the user's previous `functrace` setting if ownership is lost
to a user trap. Bash with ble.sh uses real `PREEXEC`/`POSTEXEC` hooks. Fish, zsh and pwsh use their
preexec/accept and postexec/prompt hooks; the engine's prompt phase no longer depends on an Enter
read for marker emission. A typeahead command can still print a matching prompt OSC sequence while
the phase says `Prompt`; a resize in that window can send the pwsh redraw key before the queued
command starts.

Known limit: a resize during a continuation makes zsh and bash reprint their static `PS2`, so
`F/G` are emitted again for the same continuation line. VS Code overwrites the current
continuation start marker and appends another continuation entry; command boundaries, `E/C/D`
and navigation stay single, and VS Code's own zsh and bash scripts wrap `PS2` the same way.
fish has no `F/G`. On a continuation resize it re-runs the prompt and reprints `B` against the
previous signal; the engine is `Running` and ignores that signal, so there is no `A`. `B` moves
VS Code's command-start marker (and the command decoration) to the continuation line; the prompt
start marker from the previous `A`, and therefore command navigation, stay at the first prompt
line. Each right-prompt render emits another `H`/`I` pair, updating the same right-prompt
positions. None of these repeats adds a command. The resize tests assert one `E`/`C`/`D` per
command, paired `F/G`, and that fish keeps a single `A` after the command while `B` is re-emitted
by each redraw.

Known limit: the 633 coverage is intentionally bounded by what each shell can report. Plain bash
has no `E` and reports `P;HasRichCommandDetection=False` while it is on the `PS0` fallback (user
`DEBUG` trap or bash-preexec owns `DEBUG`, or the trap was replaced at runtime); pwsh
reports `D;0`/`D;1` instead of the native exit code to
avoid a stale `$LASTEXITCODE`; `F/G` are emitted by zsh and bash only (VS Code's fish and pwsh
scripts do not emit them); `H/I` cover zsh's right prompt and the fish right prompt, while bash
and pwsh have no right prompt. `P;PromptType`, `P;Task`, `SetMark` and `EnvJson` are not emitted:
p11k is not one of the named prompt frameworks, is not a task terminal, does not create AI buffer
marks and reports the environment through `EnvSingle*`. Environment reporting starts only when
`VSCODE_SHELL_ENV_REPORTING` is present. When `VSCODE_NONCE` is absent, `E` and `EnvSingle*`
carry an empty nonce field and `P;Cwd` omits it; without the nonce VS Code treats those values as
untrusted. With the nonce present it is attached to `E`, `P;Cwd` and `EnvSingle*`, and the
variable is consumed before user commands run.

The prompt-time environment snapshot (`P11K_ENV`) is independent of VS Code's `EnvSingle*`
reporting. `EnvSingle*` still appears only when `VSCODE_SHELL_ENV_REPORTING` names variables; the
engine uses `P11K_ENV` for `{env:VAR}` and the other prompt-time environment consumers in every
terminal.

Known limit: the prompt-ready signal (`OSC 1337 ; p11k ; p ; gen`) and shell integration markers are
separate protocols. The engine removes the p11k signal from the forwarded stream; OSC 133/633
markers are forwarded to the terminal. Prompt state such as exit status and pipeline statuses
comes from `P11K_STATE`; the engine still uses the input stream for `.same-dir` Ctrl-C handling
and for plain bash fallback, and it does not consume command lines from the shell yet.

The 633 wire sequences are covered by `tests/osc.rs`, which records the raw pty output. The
resize cases include a burst of width changes after commands with a typed buffer, during a running
command and during a multi-line command, for all four shells where applicable; they assert one
lifecycle per command, no prompt/right-prompt markers inside a running command and preserved
input; continuation `F/G` stay paired and fish keeps a single next-prompt `A` while re-emitting
`B`. Plain bash cases cover `(echo sub)`, subshell compounds such as `(echo a); echo b`, `&&`,
`HISTIGNORE`, disabled history, `HISTTIMEFORMAT`, multi-line `for`, a real user `trap ... DEBUG`
in `P11K_USER_RC` and a runtime `trap ... DEBUG` override. In
VSCodium 1.143 the resulting command decorations were also checked in a controlled headless
VSCodium window: zsh, fish, pwsh and plain bash all showed a blue success dot for `true` and a red
failure dot plus overview-ruler mark for `false`; hover reported rich shell integration for plain
bash. The zsh run went through VSCodium's real injection path (`VSCODE_INJECTION`, `VSCODE_NONCE`,
`VSCODE_SHELL_ENV_REPORTING`), p11k consumed them, a rerun from the decoration menu did not show
the untrusted-command confirmation, and a multi-line loop produced one decoration for the whole
command while the right prompt stayed outside the command. A direct `p11k` terminal profile (no
injected scripts) also reported rich shell integration and blue/red decorations: VSCodium passed
`VSCODE_NONCE` and `TERM_PROGRAM=vscode` without `VSCODE_INJECTION`, `USER_ZDOTDIR` or
`VSCODE_SHELL_ENV_REPORTING`; p11k consumed and echoed the nonce, rerun from the decoration menu
ran without the untrusted confirmation, environment reporting stayed inactive, and the terminal's
Scroll to Previous/Next Command actions moved the viewport to the previous command and back to
the next one with the command guide visible. After several typed commands, a burst of window
width changes kept the header, right prompt, command decorations and the three red failure dots,
and Scroll to Previous Command still moved to the previous command. The fish profile opened in
the same headless window with its user prompt; `true`/`false` showed the success and failure marks.
VSCodium does
not expose the reported shell environment in a terminal UI; the extension-host consumer has no
public API assertion here, so environment reporting is covered by the injected-variable check and
the wire tests only.
