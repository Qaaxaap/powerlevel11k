# Segment catalogue

This is the target segment set for p11k. p11k is not a p10k clone: p10k is a
reference for behavior, states, variables and glyphs, while p11k keeps its own
TOML configuration model and its own segment set. A segment does not need a p10k
counterpart to be a first-class p11k segment.

The reference p10k tree is
[`romkatv/powerlevel10k`](https://github.com/romkatv/powerlevel10k) at commit
`610ca4e3`. Its README "Batteries included" table is the public subset;
`internal/p10k.zsh` is the dispatch source and `internal/icons.zsh` is the glyph
source. A name that is absent from the README table but present in the source is
still a normal segment here.

This table is an inventory, not a behavior specification. The segment module
and `config.md` own states, roles, variables and the behavior schema; the
generated schema and documentation consume those, not this table. Segment
modules live at `segments/<name>.rs`, and user-visible default text uses Fluent
message ids. The catalogue records scope, refresh class and data source so the
implementation and the generated documentation do not drift.

## Conventions

- **p10k**: `same` means the p10k segment name is the same; `—` means
  p11k-specific with no p10k counterpart. A `—` is a normal segment, not a
  legacy exception.
- **Status**: `impl` is implemented today; `partial` has a working subset;
  `target` is part of the target set; `deferred` is outside the current scope
  but may return; `excluded` is deliberately not part of the product.
- **Header**: `prompt` is recomputed and repainted on prompt; `event` is
  repainted on a shell event or announce; `async` is computed in the background
  or from a cache and repainted when ready.
- **Input**: `yes` may appear in `layout.input` and is computed at prompt time;
  `snap` (the table abbreviation for `snapshot`) is a prompt-time snapshot: a
  synchronous segment computes it at prompt time, an asynchronous segment uses
  the last completed header result, empty until the first result, and never
  blocks. Repeated instances share the snapshot. It is invalidated when the cwd
  or a declared input (environment value, file mtime) changes. The input row is
  not refreshed while typing in this target; per-shell live refresh is a future
  extension. `no` is header-only and cannot be in the input row.
- **Shells**: `all` means zsh, bash, fish and pwsh, subject to the platform;
  `zsh` means zsh only; `zsh first` means zsh is implemented first and the other
  shells need their own hook.
- **Platform**: `L/M` means Linux and macOS are target platforms; `L/M TBD`
  means Linux is a target and macOS is a target whose data source or
  implementation is still under survey; `L` means Linux only. Windows is not a
  target.
- **Data source**: `announce` is a shell prompt/header announcement, `hook` is a
  shell hook or keymap event, `env` is the prompt-time environment snapshot written by
  the shell before each prompt announcement, `state` is the prompt-time shell state snapshot
  written before the same announcement, `edit` is the live editing state written by zle and
  PSReadLine hooks and announced with `v`, `env-static` is inherited at engine start,
  `gitstatus` is the in-process git status scanner for `vcs` (the gitstatusd-compatible
  daemon was removed in the rewrite), `passwd` is the system user database read through
  `getpwuid_r`, `sysinfo` is the `sysinfo` crate, `jiff`
  is date/time formatting, `clock` is the system time and zone, `file` is a
  config or state file, `config` is the theme configuration, `cmd` is an
  external command, `HTTP` is a network request, and `TBD` means a crate or
  platform API survey is still required. The `gitstatus` data source is the in-process
  `p11k-gitstatus` crate (scanner and cache, no daemon or wire protocol). The `vcs` segment
  uses it through the asynchronous runtime; the scanner is read-only and follows `Git` behaviour
  where the old gitstatusd differed deliberately (see the VCS section of `config.md`).

The header can be repainted at any time without touching the input line. Only
the input row is limited to data available when the prompt is rendered. This is
why a live header segment such as `vi_mode` is `no` for the input row but is
still a normal target.

## Core prompt and shell state

| Segment | p10k | Status | Header | Input | Shells | Platform | Data source | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `dir` | same | partial | prompt | yes | all | L/M | announce, file | p10k shortening, classes and writable states; the current renderer paints the unshortened path; writable/class checks use the filesystem |
| `text` | — | impl | prompt | yes | all | L/M | config | p11k-only static text; literal and `{env:VAR}` |
| `context` | same | impl | prompt | yes | all | L/M | env, env-static, passwd, sysinfo, cmd | `user@host`; root/remote/sudo states; user from the passwd database for the effective uid, root from the effective uid, host from `sysinfo`; remote is session-level from `env_static` with `who -m` and current-TTY `who` fallbacks, sudo from the prompt-time environment; `default-user` shortens a matching local context to the user name (`always-show-context` disables); a failed user lookup falls back to the numeric uid; overlaps `user` and `host` |
| `user` | same | target | prompt | yes | all | L/M | announce | p10k source segment; separate from `context` |
| `host` | same | target | prompt | yes | all | L/M | announce | p10k source segment; `host` and `host_short` variables |
| `root_indicator` | same | target | prompt | yes | all | L/M | announce | root is the shell's `%#` state, not an environment variable |
| `prompt_char` | same | target | event | yes | all | L/M | announce, hook | `OK`/`ERROR` at prompt time; header vi states are `OK_VIINS`/`OK_VIOWR`/`OK_VICMD`/`OK_VIVIS` and `ERROR_*`; `VIOWR` only when `behavior.overwrite-state = true`; otherwise `VIOWR` falls back to the base VIINS state for the current status; input row shows only `OK`/`ERROR`; per-shell hook, zsh first |
| `status` | same | target | prompt | yes | all | L/M | announce | exit code and `pipestatus`; pipestatus on zsh/bash/fish, pwsh has exit code only; extended states |
| `command_execution_time` | same | target | prompt | yes | all | L/M | announce | shell-measured duration; engine fallback only; locale-independent `EPOCHREALTIME` parsing; see [Command execution time](#command-execution-time) |
| `background_jobs` | same | target | prompt | yes | all | L/M | announce | job count |
| `history` | same | target | prompt | yes | all | L/M | announce | history number; zsh and pwsh report it now, bash/fish need a hook |
| `per_directory_history` | same | target | prompt | yes | zsh | L/M | announce | oh-my-zsh local/global indicator; reads the shell variable at prompt, there is no hook |
| `vi_mode` | same | target | event | no | zsh first | L/M | hook, announce | zle keymap event; old p11k implemented it; other shells need their own hook |
| `time` | same | impl | prompt | yes | all | L/M | clock, jiff, env | strftime; locale-independent; 12-hour format uses English AM/PM; header realtime refresh every second by default (`realtime = false` disables); input row is a prompt-time snapshot; see [Time and locale](#time-and-locale) |
| `date` | same | target | prompt | yes | all | L/M | clock, jiff | strftime; locale-independent; see [Time and locale](#time-and-locale) |
| `dir_writable` | same | target | prompt | yes | all | L/M | file | writable check; may overlap `dir` states |
| `detect_virt` | same | target | prompt | yes | all | L | TBD | p10k uses `systemd-detect-virt`; no `/proc`; macOS detection is TBD |
| `os_icon` | same | target | prompt | yes | all | L/M | sysinfo, config | OS logo; the old p11k `os` alias is not part of the target |

## Version control

| Segment | p10k | Status | Header | Input | Shells | Platform | Data source | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `vcs` | same | impl | async | snap | all | L/M | gitstatus | in-process scanner; p10k default formatter plus action-family states; `svn`/`hg` backends are not supported; input snapshot uses the last completed result |

## System

| Segment | p10k | Status | Header | Input | Shells | Platform | Data source | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `load` | same | target | async | snap | all | L/M | sysinfo | CPU load |
| `ram` | same | target | async | snap | all | L/M | sysinfo | free RAM |
| `swap` | same | target | async | snap | all | L/M | sysinfo | used swap |
| `disk_usage` | same | target | async | snap | all | L/M | sysinfo (disk) | disk usage; enable the `disk` feature |
| `battery` | same | target | async | snap | all | L/M | TBD | candidate `starship-battery`; verify license/MSRV; hide when unavailable; no `/proc` parsing |
| `wifi` | same | target | async | snap | all | L/M TBD | TBD | Linux first; macOS source TBD; crate/platform API survey; command fallback only if no crate; hide on failure; no `/proc` parsing |
| `ip` | same | target | async | snap | all | L/M | sysinfo (network) | addresses and counters; enable the `network` feature; rate from the refresh delta |
| `vpn_ip` | same | target | async | snap | all | L/M | sysinfo (network) | filters the interface enumeration used by `ip` |
| `public_ip` | same | target | async | no | all | L/M | HTTP | opt-in network request; define endpoint, TTL, timeout and proxy behavior; cache and privacy-sensitive |
| `proxy` | same | target | prompt | yes | all | L/M | env | `all_proxy`/`http_proxy`/`https_proxy`/`ftp_proxy`, upper and lower case |
| `cpu_arch` | same | target | prompt | yes | all | L/M | sysinfo | machine architecture |
| `nordvpn` | same | deferred | async | no | all | L | cmd | p10k's implementation is disabled upstream (#2860); Linux socket; a fresh implementation is deferred; refresh/shell columns are reference only |
| `toolbox` | same | target | prompt | yes | all | L | file, env | `/run/.containerenv` or `DISTROBOX_ENTER_PATH`; Linux only |
| `dropbox` | same | target | async | snap | all | L | cmd | p10k uses `dropbox-cli`; macOS support is TBD |
| `ssh` | same | target | prompt | yes | all | L/M | env-static | `SSH_CONNECTION`/`SSH_TTY` |

## Cloud and infrastructure

| Segment | p10k | Status | Header | Input | Shells | Platform | Data source | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `aws` | same | target | prompt | yes | all | L/M | env | AWS profile |
| `aws_eb_env` | same | target | async | snap | all | L/M | file | Elastic Beanstalk environment; cache by config mtime and parse off the prompt path |
| `azure` | same | target | async | snap | all | L/M | file, env | Azure account; cache by profile mtime and parse off the prompt path |
| `gcloud` | same | target | async | snap | all | L/M | cmd, file | active account and project; cache |
| `google_app_cred` | same | target | prompt | yes | all | L/M | env | `GOOGLE_APPLICATION_CREDENTIALS` |
| `kubecontext` | same | target | async | snap | all | L/M | file | kubeconfig current context; cache by every `KUBECONFIG` path and mtime; parse off the prompt path |
| `terraform` | same | target | prompt | yes | all | L/M | env, file | workspace |
| `terraform_version` | same | target | async | snap | all | L/M | cmd | version command; cache |
| `nix_shell` | same | target | prompt | yes | all | L/M | env | `IN_NIX_SHELL` |
| `direnv` | same | target | prompt | yes | all | L/M | env | `DIRENV_DIR` |
| `docker_machine` | same | target | prompt | yes | all | L/M | env | `DOCKER_MACHINE_NAME` |
| `openfoam` | same | target | prompt | yes | all | L/M | env | `WM_PROJECT_DIR` |

## Languages and environment managers

| Segment | p10k | Status | Header | Input | Shells | Platform | Data source | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `anaconda` | same | target | prompt | yes | all | L/M | env | conda environment |
| `asdf` | same | target | prompt | yes | all | L/M | env, file | asdf tool versions |
| `chruby` | same | target | prompt | yes | all | L/M | env | Ruby environment |
| `dotnet_version` | same | target | async | snap | all | L/M | cmd | version command; cache |
| `fvm` | same | target | prompt | yes | all | L/M | env, file | Flutter environment |
| `go_version` | same | target | async | snap | all | L/M | cmd | version command; cache |
| `goenv` | same | target | prompt | yes | all | L/M | env | Go environment |
| `haskell_stack` | same | target | async | snap | all | L/M | cmd | stack GHC version; cache |
| `java_version` | same | target | async | snap | all | L/M | cmd | version command; cache |
| `jenv` | same | target | prompt | yes | all | L/M | env | Java environment |
| `laravel_version` | same | target | async | snap | all | L/M | cmd, file | Artisan version; cache |
| `luaenv` | same | target | prompt | yes | all | L/M | env | Lua environment |
| `node_version` | same | target | async | snap | all | L/M | cmd | version command; cache |
| `nodeenv` | same | target | prompt | yes | all | L/M | env | nodeenv environment |
| `nodenv` | same | target | prompt | yes | all | L/M | env | nodenv environment |
| `nvm` | same | target | prompt | yes | all | L/M | env | nvm environment |
| `perlbrew` | same | target | prompt | yes | all | L/M | env | Perl environment |
| `phpenv` | same | target | prompt | yes | all | L/M | env | PHP environment |
| `php_version` | same | target | async | snap | all | L/M | cmd | version command; cache |
| `plenv` | same | target | prompt | yes | all | L/M | env | Perl environment |
| `pyenv` | same | target | prompt | yes | all | L/M | env | Python environment |
| `rbenv` | same | target | prompt | yes | all | L/M | env | Ruby environment |
| `rspec_stats` | same | target | async | snap | all | L/M | file | scans `app/` and `spec/`; no `rspec` command |
| `rust_version` | same | target | async | snap | all | L/M | cmd | version command; cache |
| `rvm` | same | target | prompt | yes | all | L/M | env | Ruby environment |
| `scalaenv` | same | target | prompt | yes | all | L/M | env | Scala environment |
| `swift_version` | same | target | async | snap | all | L/M | cmd | version command; cache |
| `symfony2_tests` | same | target | async | snap | all | L/M | file | scans `src/` and `app/`; no test command |
| `symfony2_version` | same | target | async | snap | all | L/M | file | reads `app/bootstrap.php.cache`; no console command |
| `virtualenv` | same | target | prompt | yes | all | L/M | env | Python virtual environment |

## Editors, shells and task tools

| Segment | p10k | Status | Header | Input | Shells | Platform | Data source | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `chezmoi_shell` | same | target | prompt | yes | all | L/M | env | chezmoi shell |
| `lf` | same | target | prompt | yes | all | L/M | env | lf shell |
| `midnight_commander` | same | target | prompt | yes | all | L/M | env | midnight commander |
| `nnn` | same | target | prompt | yes | all | L/M | env | nnn shell |
| `ranger` | same | target | prompt | yes | all | L/M | env | ranger shell |
| `vim_shell` | same | target | prompt | yes | all | L/M | env | vim `:sh` |
| `xplr` | same | target | prompt | yes | all | L/M | env | xplr shell |
| `yazi` | same | target | prompt | yes | all | L/M | env | yazi shell |
| `taskwarrior` | same | target | async | snap | all | L/M | file, cmd | `task show data.location` locates the data; the data itself is file-based |
| `timewarrior` | same | target | async | snap | all | L/M | file | reads `~/.timewarrior/data/*.data`; `timew` is the availability condition |
| `todo` | same | target | async | snap | all | L/M | file, cmd | todo.txt count; cache |
| `package` | same | target | prompt | yes | all | L/M | file | `name@version` from `package.json` |

## Input row snapshot policy

`yes` is a cheap prompt-time value. `snap` is a prompt-time snapshot: a
synchronous segment computes it at prompt time, an asynchronous segment uses the
last completed header result, empty until the first result, and never blocks.
Repeated instances share it. It is invalidated when the cwd or a declared input
(environment value, file mtime) changes. `no` is header-only: the segment needs
live state that the input row cannot refresh, or a network request that must not
delay typing.

The input row is not refreshed while the user types in this target; per-shell
live refresh is a future extension. The header is different: it can repaint on a
prompt, a keymap event, a resize, an async result or a segment timer. This is why
`vi_mode` is `no` for the input row but is still a normal target, and why `time`
can update a header clock every second while its input-row instance remains a
prompt-time snapshot.

## Shell data and events

The engine process keeps the environment it inherited when it started. Shell
commands such as `export VIRTUAL_ENV=…`, `conda activate`, `nix-shell`,
`direnv` and `aws sso login` change only the shell's environment. The shell
therefore writes a full exported-environment snapshot before every prompt
announcement, and the engine reads it when it handles that prompt. `env` in
this table means that prompt-time snapshot; `env-static` means a value that is
safe to inherit at engine start, such as `SSH_CONNECTION` for the `ssh` segment
and the remote-session state of `context`. The snapshot format
and fallback rules are in [protocol.md](protocol.md#environment-snapshot).

The prompt state snapshot carries the logical cwd, exit status, `pipestatus`, command
duration, background jobs, history number and per-directory-history mode
([protocol.md](protocol.md#prompt-state-snapshot)). Live keymap, overwrite and region changes
arrive through the `edit` snapshot and the `v` announce event; the engine repaints the header
without a new ack ([protocol.md](protocol.md#editing-state-snapshot)). The `context` segment
reads user, host, root and the session-level remote flag from the engine's effective identity,
hostname and `env_static` (with a `who -m` fallback), and sudo from the prompt-time environment
snapshot; user/host/root/remote/sudo identity is not part of the prompt state snapshot. A
snapshot from another generation is ignored.
Keymap and resize are header events; an async result is another header event. The old p11k
announce channel (`h` for header state, `r` for resize, `v` for the vi keymap) is a reference
for the event model, not a wire-format commitment.

`prompt_char` uses the keymap, the visual-region flag and the overwrite flag to
select `OK_VIVIS`/`ERROR_VIVIS` and `OK_VIOWR`/`ERROR_VIOWR`. `VIOWR` is used
only when `[segments.prompt_char.behavior] overwrite-state = true` and the shell
reports overwrite; p10k's `PROMPT_CHAR_OVERWRITE_STATE` maps to that field, with
a default of `false`. If the shell cannot report the visual region or overwrite,
fall back to the base `VIINS` state for the current exit status: `OK_VIINS` or
`ERROR_VIINS`. The user toggle and the shell capability are separate
conditions.

The environment snapshot uses a full exported map rather than a per-layout
variable list: the shapes of future segments are not fixed at shell startup, and
a full map needs no negotiation when the layout changes. It is NUL-separated
`KEY=VALUE` entries, so newlines, `=` and non-UTF-8 values survive; each shell
writes it before `h`, and the engine replaces the prompt snapshot on every
prompt. The prompt state snapshot uses the same record format and is written after
the environment snapshot and before `h`; its generation must match the announce generation.
The old p11k announce was tab-separated, so a new protocol must not copy that format
unchanged.

## Time and locale

This section covers the `time` and `date` segments. The command duration is a
separate measurement; see [Command execution time](#command-execution-time).

p10k's `time` segment formats with `strftime`, so `%p`, `%a` and `%b` follow
`LC_TIME`. p10k issue #2871 records the Japanese locale showing `午前`/`午後`
instead of AM/PM; the issue title says command execution time, but the
maintainer clarified that it is the `time` segment. p10k treats this as by
design and points users at an explicit 24-hour format. p10k issue #2313 records
the time appearing in UTC on WSL2; the fix there is the `TZ` environment
variable.

The old p11k used libc `strftime` for dates, which made user formats
locale-dependent and returned an empty string when a 128-byte buffer was too
small. Commit `6fabfd5` moved time and date formatting to `jiff`. Jiff's
`strtime` is locale-agnostic for `%a`/`%A`, `%b`/`%B` and `%p`/`%P`, and its
`%c`/`%r`/`%X`/`%x` use a default unknown locale rather than `LC_TIME`. The old
12-hour helper had already formatted AM/PM by hand; jiff kept that behavior.

p11k formats `time` and `date` with `jiff` and does not depend on `LC_TIME`. The
12-hour form uses `%I:%M:%S %p`, which renders English AM/PM. The time zone is
resolved from `TZ` in the prompt environment snapshot; an invalid value falls
back to the system zone with a warning. A shell-local `TZ` that is not exported
is not visible to p11k, unlike shell `strftime` in p10k.

`time` is live in the header by default: `realtime = true` lets the engine
repaint the header at each wall-clock second while the prompt is idle, using the
same cursor anchor and wrapped-input path as every other in-place header
refresh. It can be disabled with `realtime = false`, in which case the header
clock changes only when another event repaints the header. A `time` instance in
the input row always keeps its prompt-time snapshot and ignores `realtime`,
because the engine must not repaint the editable row. `date` remains a target
segment. Tests for these segments run under a non-English `LC_TIME` available in
the devShell (`zh_CN.UTF-8`) and under non-local `TZ` values; the fixture sets
`TZ=UTC` and `TZ=Asia/Tokyo` and exercises a shell-side `TZ` change.

## Command execution time

`command_execution_time` is measured by the shell, not by the engine. The old
p11k timed Enter to the next precmd announce; a delayed announce could consume
the next command's Enter and flip the duration between 0s and 1s under load
(commit `1eff5a0`). Each shell now reports its own measurement: fish
`CMD_DURATION`, zsh `preexec` and bash `DEBUG` trap with `EPOCHREALTIME`, pwsh
history timestamps. The engine uses that value and falls back to its own timing
only when the field is absent.

`EPOCHREALTIME` prints its fractional part with the separator from
`LC_NUMERIC`: `it_IT` gives `1794742215,019196`, and some locales use a
multi-byte separator. The old templates removed only a dot; bash parsed the
fraction as octal and failed, while zsh computed a wrong duration without an
error (commit `28999d1`). Split the timestamp on its first non-digit and convert
the seconds and the first six fractional digits separately. A dot, comma or
multi-byte separator then works. Commit `28999d1` adds the injected
dot/comma/Arabic-separator test; commit `7020a07` adds a real `it_IT.UTF-8` test
and the flake locale, skipping when the locale is unavailable.

`EPOCHREALTIME` is dynamic: a second read returns a new value. Read it once per
timestamp; reading the seconds and the fraction separately can cross a second
boundary and report a duration 1000 ms off (commit `aadf04d`).

## Not in this catalogue

- `custom_*`: excluded. p11k configuration is declarative TOML; it does not
  execute arbitrary shell code. A plugin ABI could add this later, but it is not
  part of this target.
- p10k's `core` segment: excluded. It is a documentation example, not a
  built-in segment.
- `prompt__p9k_internal_nothing`, `prompt_powerlevel9k_setup` and
  `prompt_powerlevel9k_teardown`: internal p10k functions, not segments.
- Windows: not targeted.
- `svn` and `hg`: deferred. They are VCS backends of the `vcs` segment, not
  separate segments. The first implementation is git-only.
- p10k's wizard, presets, instant prompt and transient prompt: not segments.
  They are separate engine features and are not tracked by this table.
- Live input-row refresh: not part of this target; per-shell refresh may be
  added later. The header can refresh at any time; the input row remains a
  prompt-time snapshot.

## Asynchronous segments

An asynchronous segment computes off the prompt path. The engine renders it from a cache owned by
the main thread; each asynchronous behavior instance has one lazily started worker thread. The
behavior supplies a key, a refresh decision, a compute function and a render function. The engine
owns workers, the cache, deadlines, cancellation and repaint.

The key describes the computation: every prompt input and behavior setting that affects the
result, such as cwd, declared environment values, file mtimes and the command path. Equal keys
reuse the cached result. A changed key cancels the in-flight computation and starts a new one; the
previous key's last-known entry stays in the bounded per-key cache. Terminal width and height are presentation inputs: they must not
affect the key or the computation; formatting and truncation happen during rendering. Repeated
layout instances that share a behavior share the worker and cache; an instance with a behavior
override is a separate behavior and gets its own worker and cache.

At a prompt, the engine asks each behavior for its key and refresh decision. `keep` keeps the
cached result, `run` starts a computation, and `run-at` registers a deadline. A TTL segment
returns `run-at` while its result is still fresh. The event loop wakes at the nearest deadline
while the prompt is idle and re-plans the due behavior with the current context: the key is
evaluated again, a changed key keeps the previous key in the bounded history and starts a new
computation, and an unchanged key asks `refresh` again. The header repaints when the result arrives. A timer never starts a
computation while a command runs; the next prompt re-evaluates the refresh decision. A segment
whose data changes after every command, such as VCS state, returns `run` on every prompt instead.
Only prompt requests trigger planning in the current implementation; input-changing shell events
will evaluate the same plan when they feed the prompt context.

There is no engine-wide refresh interval. An asynchronous behavior returns `Keep`, `Run` or
`RunAt` from its own `refresh`, based on its data and cost. A synchronous behavior can return an
`Instant` deadline from `next_refresh` when it needs periodic header repaint; the engine wakes at
the earliest header deadline and re-renders the header, and input-row instances never contribute
a deadline. A segment that wants a user-tunable interval declares its own behavior key and
computes the deadline from it. The engine must not impose one interval on every segment.

The key, refresh and render callbacks run on the main thread for every asynchronous segment on
every prompt; keep their work small. The first real consumer is `vcs`; its scanner work runs on the
behavior worker and its key is only the cwd plus the prompt-time `GIT_DIR`/`GIT_WORK_TREE`.
`BehaviorId` is the behavior's allocation address and slots are kept for the process, so the
runtime assumes one compiled theme; adding config or theme reload requires pruning old slots and
cache entries (or assigning stable ids) before old behaviors drop.

The worker runs at most one computation for a behavior and keeps only the newest pending request.
A key change sets the current cancellation token and submits the new request; the computation
checks the token between blocking steps. A computation that ignores the token delays only the next
request for that behavior. External commands must be killed on cancellation and network calls must
carry their own timeouts; the engine does not interrupt threads, but shutdown waits only a bounded
grace and detaches a worker still stuck after it. Results carry the behavior
identity, key and job; the engine drops a result whose key or job is no longer current. One
behavior's worker never blocks another behavior's worker. The engine's key, refresh and render
callbacks run on the main thread and must be cheap; they may overlap the same behavior's compute
on its worker, so shared mutable state must be synchronized. A panic in compute becomes a failed
result; a panic in a main-thread callback is a bug and is not caught.

Each asynchronous behavior creates its worker lazily and reuses it while active. A worker with no
pending job exits after 30 seconds idle (`IDLE_WORKER_TIMEOUT`), wakes the engine, and is reaped
and joined; the next job starts a fresh worker. Shutdown cancels pending jobs, closes the workers
and waits a bounded grace (2 seconds) for them to return; a worker still blocked after the grace is
detached with a warning. Normal exit and SIGTERM call shutdown before `process::exit`; error paths
run the same bounded shutdown from `Drop`. `compute` must be bounded, kill its external children on
cancellation and not leave them behind; the engine does not interrupt threads. Idle workers do not
accumulate with configured segments; when many behaviors are active at once, the thread count
equals the active behaviors, which is the cost of keeping one behavior's worker from blocking
another's. A shared pool would need to preserve that isolation before it could replace per-behavior
workers.

The engine has no hard timeout for `compute` and cannot interrupt a thread stuck in a blocking or
uninterruptible system call, such as SSHFS metadata or a stalled network mount, including D-state
waits. A worker blocked that way keeps its behavior pending and the newest queued job waiting:
the cancel token is observed only after the call returns, the idle timeout never starts, and a key
change only queues the new job behind the old call. Other behaviors and the prompt stay usable
because each behavior has its own worker, and the synchronous main-thread callbacks must not
perform blocking filesystem or network I/O for the same reason. The segment owns this safety
boundary: keep `compute` bounded, run external commands in killable child processes with
timeouts, use network clients with their own timeouts, and avoid calls that can block indefinitely
on a hung mount. Normal exit and error-path teardown both call the bounded shutdown: a worker that
returns within the grace is joined, and one still blocked is detached and logged; process exit then
ends the process, and external children are the segment's responsibility to kill on cancellation.
Workers that outlive an abrupt process death need platform child-death handling where available.

The cache keeps a bounded last-known result per behavior key (at most 16 keys per behavior, least
recently used evicted; the current key is never evicted). Each key records `pending`, `ready` or
`failed`, the last completed output and when the last computation finished. During a refresh,
`pending` keeps that key's previous completed output. The header render view selects only the
current key and exposes its pending/ready/failed state and last completed output; a result from a
different key is never painted. The input-row view exposes only the last completed result for the
current key: it is empty before the first result and never shows loading. On failure the engine
logs the error, clears the completed value, hides the segment, and does not call the behavior's
render hook; a later refresh may retry. A changed key cancels the in-flight computation and starts
the new one; the old key's entry stays in the history so returning to it shows its last-known
result under `pending` until the refresh completes. When a key has no completed result, a pending
segment renders its loading placeholder; with a last-known result it renders the old data with
`pending`/`LOADING`. Only a pending current key renders `LOADING`; an old key is never selected
while another key is current. A key whose last completed result was hidden (for example a
non-repository or a disabled workdir) stays hidden while pending instead of showing a loading
placeholder.

An asynchronous result is another header event. While the prompt is visible, a changed result
re-renders the current prompt and repaints the header in place through the existing refresh path,
using the tracked cursor offset so the input row is not touched even when it wraps. The offset is
computed by the same grapheme-aware terminal cursor model as prompt-time refreshes. The in-place
path compares the rendered header rows, content and geometry with the header already on screen
and skips the terminal write when they are identical, as the previous async git result path did.
Shell redraws such as Ctrl-L and `zle reset-prompt` still paint unconditionally because the
terminal rows may have been cleared. A result that arrives before the prompt signal or while a
command runs updates the cache without painting; the prompt paint or the next prompt uses it. A
result or timer refresh that arrives while the cursor anchor is pending is retried when the reply
arrives. The one exception is a visible prompt re-request (bash + ble.sh startup redraw, pwsh
F12): that prompt is already on screen and no command was submitted, so a result may repaint
before the re-request's prompt signal. A result that changes the header row count reports that a
new handshake is needed and paints nothing; the next prompt carries the new rows. Input-row
async refresh remains out of scope: the input row stays a prompt-time snapshot.

A prompt re-request while the current prompt is already visible (bash + ble.sh startup redraw,
pwsh F12) keeps the current prompt phase when the new ack reserves no more rows than the painted
header and no command was submitted in between. This lets in-place header refreshes continue
without a second prompt signal; a taller re-request or a submitted command waits for the prompt
signal as usual. The fallback shell does not use this path.

Test-only segments use the `__` prefix and the `test-segments` cargo feature. They are compiled
into test builds only and excluded from the public configuration schema; the xtask `test`, `lint`
and `msrv` tasks enable the feature.

### Test-only segments

The feature registers five segments with `InputRow::Snapshot`. All are hidden from the schema and
rejected as unknown segments by a build without the feature. The behaviour tables use
`deny_unknown_fields` and kebab-case keys. The keys in this table are test-only simulation
controls (`delay-ms` fakes slow computation, `ttl-ms` exercises `RunAt`); they are not engine-wide
settings or a preview of a shared real-segment TTL option.

| Segment | Behaviour keys | Result |
| --- | --- | --- |
| `__test_async` | `delay-ms` (default 0), `text` (default `ASYNC`), `loading` (optional header text) | Succeeds after the delay with `text@<cwd>`. While the first result is pending, the header shows `loading` and the input row stays empty. Refreshes on every prompt. |
| `__test_async_fail` | `delay-ms` (default 0) | Fails on every prompt; the engine hides it, clears any completed value and logs the failure. |
| `__test_async_ttl` | `delay-ms` (default 0), `ttl-ms` (default 1000), `text` (default `ASYNC`) | Succeeds with `text#<attempt>@<cwd>`. The engine schedules the next computation `ttl-ms` after completion; a fresh cache returns `run-at` instead of computing on prompt. `ttl-ms = 0` recomputes on prompts without a timer. |
| `__test_async_recover` | `delay-ms`, `fail-first` (default 1), `text` (default `RECOVER`) | Fails the first `fail-first` attempts, then succeeds with `text#<attempt>@<cwd>`. The failure is hidden; the next prompt retries. |
| `__test_async_late_fail` | `delay-ms`, `succeed-first` (default 1), `text` (default `ONCE`) | Succeeds for the first `succeed-first` attempts, then fails; the failed refresh clears the completed result and hides the segment. |

The attempt counters start at one and are shared by repeated instances of the same compiled
behaviour, so a header and an input-row instance using the same segment share one worker, cache
and counter.

Manual check:

```bash
nix develop --command cargo build -p p11k-engine --features test-segments
# A plain `cargo build` without the feature overwrites target/debug/p11k without these segments.
target/debug/p11k --config /path/to/config.toml --shell zsh
```

A configuration that exercises loading, header repaint, input-row snapshot and the TTL timer:

```toml
version = 1

[layout]
left = [[{ text = "H>" }, { segment = "__test_async" }, { text = "|" }, { segment = "__test_async_ttl" }]]
right = []
prompt-add-newline = 0
show-ruler = false

[layout.input]
left = [[{ text = "I>" }, { segment = "__test_async" }]]
right = []

[segments.__test_async.behavior]
delay-ms = 1500
text = "ASYNC"
loading = "LOADING"

[segments.__test_async_ttl.behavior]
delay-ms = 200
ttl-ms = 1500
text = "TICK"
```

The header starts as `H> LOADING | TICK#1@<cwd>` while the first delayed result is pending.
After the delay it becomes `H> ASYNC@<cwd> | TICK#n@<cwd>`; text typed into the input row stays in
place through the repaint. The TTL segment keeps incrementing `TICK#n` while the prompt is idle,
while the input row keeps the previous completed snapshot until the next prompt. Pressing Enter
makes the next prompt's input row show `I> ASYNC@<cwd>`.

To check the failure paths, replace the layout items and behaviour table with one of the following
(keep one async segment in the header for the visible result):

- `__test_async_fail` with `delay-ms = 100`: only `F>` appears; no error text is painted, the
  prompt accepts commands, and the engine log (with `P11K_LOG=info`) records the failed segment.
- `__test_async_recover` with `delay-ms = 200`, `fail-first = 1`, `text = "RECOVER"`: the first
  prompt hides the failure; running a command makes the next prompt show `RECOVER#2@<cwd>`.
- `__test_async_late_fail` with `delay-ms = 200`, `succeed-first = 1`, `text = "ONCE"`: the first
  prompt shows `ONCE#1@<cwd>`; the next prompt's refresh fails and hides it, while the input row
  keeps its old snapshot until the following prompt.

The integration coverage is `crates/p11k-engine/tests/async_exec.rs`; wrapped-input in-place
refresh is covered by `crates/p11k-engine/tests/wrapped_input.rs`, and the runtime unit tests are
in `crates/p11k-engine/src/async_runtime/tests/`.

## Data sources and dependencies

Prefer a maintained crate over hand-written platform code. `sysinfo` covers
load, RAM, swap, CPU architecture and OS name/version with the `system` feature;
`disk_usage` needs the `disk` feature, and `ip`/`vpn_ip` need the `network`
feature for addresses and counters. `jiff` covers time and date formatting.
Enable the feature when the segment lands. Candidate selection is by
maintenance, license, MSRV and support for both Linux and macOS. A selected
crate must pass `just deny` and the MSRV build, and its use is recorded in the
pull request.

The remaining `TBD` cells have candidates and fallbacks:

- `battery`: candidate `starship-battery`; verify license/MSRV and both
  platforms; hide the segment when the battery is unavailable.
- `wifi`: Linux first; macOS source is TBD. Survey a crate or platform API;
  command fallback only if no crate covers the platform; hide on failure.
- `detect_virt`: p10k uses `systemd-detect-virt` on Linux; macOS is TBD. Prefer a
  crate or platform API; hide on failure.
- `public_ip`: opt-in network request. Define the endpoint, TTL, timeout and
  proxy behavior before enabling it; no request runs by default.

Do not parse `/proc` or `/sys` by hand, and do not use a shell command as the
default implementation for data that a crate can provide. Tool-specific data
(AWS, gcloud, Kubernetes, Terraform, taskwarrior, timewarrior, language
versions) may come from the tool's command or config file, but it must be
cached and must not block the prompt. Tool config files are parsed with
maintained parsers, not hand-written string surgery.

p10k uses asynchronous workers for the expensive segments. p11k needs the same
separation: the header can repaint when a result arrives, while the input row
keeps its prompt-time snapshot. The execution and cache model is described in
[Asynchronous segments](#asynchronous-segments) below.

## Updating this table

Adding a segment updates this table, the registry module, the behavior schema,
the generated schema and the documentation generator. Keep the p10k mapping
column accurate; a `—` is a normal p11k segment, not a legacy exception. Mark a
segment `deferred` or `excluded` with a reason rather than leaving the status
ambiguous.
