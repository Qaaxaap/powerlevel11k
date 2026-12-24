# Shell startup

p11k starts the inner shell from a per-session template directory. The templates source the user's own startup files and install the prompt layer after them. Each shell exposes a different injection point, so the startup model differs per shell. This document records those points and the limits that follow from them.

## Template directory

A nested engine under VSCodium treats `USER_ZDOTDIR` as leaked state when it names the current outer session, the inherited `ZDOTDIR`, or a p11k legacy/new run directory (by template marker or run-directory name); it then uses `P11K_ZDOTDIR` or the home directory instead. The templates are embedded with `include_str!` and written to a private session directory at startup. The directory is created by `tempfile` with mode 0700 under `$XDG_RUNTIME_DIR` when that is a valid, accessible runtime directory (checked by the `xdg` crate), and otherwise in the platform temporary directory (a per-user `$TMPDIR` on macOS; `$TMPDIR` or `/tmp` on Linux). The name is random (`p11k-...`), so several engines never collide. The directory holds the shell templates, the `announce` FIFO, `ack`, the environment snapshot (`env`, mode 0600), the prompt state snapshot (`state`, mode 0600) and the editing state snapshot (`edit`, mode 0600). The templates have to exist on disk: zsh's `ZDOTDIR` is a directory of fixed file names, and bash's `--rcfile` needs a file path. The state directory (`$XDG_STATE_HOME/p11k/`, or the platform default) is used only for logs.

The templates are grouped by shell:

```text
templates/zsh/.zshenv
templates/zsh/.zprofile
templates/zsh/.zshrc
templates/bash/bash.rc
templates/bash/login.rc
templates/fish/p11k.fish
templates/pwsh/p11k.ps1
```

`install_templates` maps them to the names the shell reads in the session directory.

## Injection points

### zsh

`ZDOTDIR` points at the session directory. `.zshenv`, `.zprofile` and `.zshrc` each switch `ZDOTDIR` to the user's value (`P11K_ZDOTDIR`, or `HOME`) while sourcing the matching user file, then switch back to the session directory. That lets zsh find the next engine template while the user file still sees the normal `ZDOTDIR`.

`.zshrc` ends with `export ZDOTDIR=$_p11k_zdotdir`, where that variable is `${P11K_ZDOTDIR:-$HOME}`; the last line unsets the private variables. A login shell reads `.zlogin` and `.zlogout` after `.zshrc`, so those files come from the user directory, not from the engine directory. `.zlogout` runs normally.

### bash, non-login

bash starts with `--rcfile <session>/bash.rc`. The template sources the user's `.bashrc` (or `P11K_USER_RC`) and appends `_p11k_prompt` to `PROMPT_COMMAND`. Arrays get `PROMPT_COMMAND+=(_p11k_prompt)`; strings get `PROMPT_COMMAND="${PROMPT_COMMAND:+$PROMPT_COMMAND; }_p11k_prompt"`, so an unset value has no leading `; `. User hooks run before the engine hook, so the engine writes `PS1` last.

### bash, login

A login bash does not read `--rcfile`. It reads `/etc/profile`, then the first of `~/.bash_profile`, `~/.bash_login` and `~/.profile`. The engine starts `bash -l` and exports `P11K_RC=<session>/bash.login.rc`. The user profile has to source it:

```bash
# ~/.bash_profile, after sourcing .bashrc
[[ -r "${P11K_RC:-}" ]] && source "$P11K_RC"
```

`bash.login.rc` only installs the prompt hook. It does not source `.bashrc` again; the login profile owns that. Without the line, `p11k -l --shell bash` is a native login bash with no p11k prompt. `.bash_logout` runs normally either way.

### fish

fish starts with `--init-command 'source "$P11K_FISH_INIT"'` and `P11K_FISH_INIT=<session>/fish/p11k.fish`. fish loads the user's `config.fish` and `conf.d` normally; the init command runs after that, sources `P11K_USER_RC` when set, and defines `fish_prompt`. `XDG_CONFIG_HOME` is not changed, so child processes keep the user's config directory.

### pwsh

Non-login: `pwsh -NoProfile -NoLogo -NoExit -Command '. $env:P11K_PWSH_INIT'` with `P11K_PWSH_INIT=<session>/pwsh.ps1`. The template sources `P11K_USER_RC` or `$PROFILE`, then defines `prompt`.

Login: `pwsh -Login` has to be the first argument. On Linux it runs `/etc/profile` and `~/.profile` through `/bin/sh`; pwsh also loads its PowerShell profile because `-NoProfile` is absent. The template sees `P11K_LOGIN=1` and only defines `prompt`, so the profile is not sourced twice. `P11K_USER_RC` does not replace the profile on this path.

## Login mode

`p11k -l` and `p11k --login` start the inner shell as a login shell:

| Shell | Argument | Login files |
| --- | --- | --- |
| zsh | `-l` | `.zshenv`, `.zprofile`, `.zshrc`, `.zlogin`, `.zlogout` |
| bash | `-l` | `/etc/profile`, `.bash_profile`/`.bash_login`/`.profile`, `.bash_logout` |
| fish | `-l` | user config (same as non-login); `status --is-login` is true |
| pwsh | `-Login`, first | `/etc/profile`, `~/.profile`, PowerShell profile |

`p11k -l` inside a login shell reads the login files again. That is the shell's own behaviour: the flag asks for a login shell, so the duplication is expected. Inside a non-login shell it is the way to get a login shell without changing the parent.

`exec p11k -l` typed at an interactive prompt replaces the parent shell after its prompt has been drawn. The screen starts at a known line, the inner login shell owns `.zlogout`, and one Ctrl-D closes the terminal. Only this form is the one-exit path. An `exec` in the middle of `.zshrc` starts p11k before the prompt is drawn, so the terminal state is not defined.

## Environment

| Variable | Role |
| --- | --- |
| `P11K_USER_RC` | user rc file used instead of the shell's default |
| `P11K_ZDOTDIR` | user's `ZDOTDIR`, or `HOME`, used by the zsh templates |
| `P11K_RC` | login rc path, read by the user's `.bash_profile` |
| `P11K_LOGIN` | login marker, read by the pwsh template |
| `P11K_FISH_INIT` | fish init-command path, read by fish |
| `P11K_PWSH_INIT` | pwsh startup script path, read by pwsh |
| `P11K_ENGINE` | recursion marker, cleared by the prompt hook |
| `P11K_ENV` | exported-environment snapshot written before each prompt (`ack`, `announce` and `env` are the session files) |
| `P11K_EDIT` | editing-state snapshot written by zsh zle hooks and the pwsh PSReadLine handler (`edit` is the session file; see [protocol](protocol.md#editing-state-snapshot)) |
| `P11K_STATE` | prompt-state snapshot written before each prompt (`state` is the session file; see [protocol](protocol.md#prompt-state-snapshot)) |
| `P11K_LOG_FILE` | session log path |

## Limits

- bash login needs the `P11K_RC` line in the user profile. Without it there is no p11k prompt.
- A user `.zshenv` or `.zprofile` that exports `ZDOTDIR` is overwritten while the engine template switches directories. The engine restores the outer value, not the value the user file set.
- `-l` applies to the four supported shells. An unknown `SHELL`, or the `/bin/sh` fallback, ignores it.
- A recursive launch falls back to `$SHELL` without startup files and prints the guarded bootstrap form. The clean shell also drops `ENV`, so an sh startup file cannot start p11k again.
- A clean exit removes the session directory. A crash leaves it for the runtime or temporary directory's own cleanup (`XDG_RUNTIME_DIR` is cleared at logout; `$TMPDIR` is cleared by the OS); there is no state-directory residue.
- A session without the templates keeps `P11K_ENGINE` set: an unknown or unusable `SHELL`, an unusable runtime and temporary directory, or a login bash whose profile did not source `P11K_RC`. A manual `p11k` in such a shell is treated as recursive.

## Tests

`tests/proxy.rs` runs the engine in tmux with an isolated `HOME`. The login tests assert:

- zsh writes `profile`, `login`, `logout` in that order;
- bash sources `.bash_profile`, loads `$P11K_RC`, and runs `.bash_logout`;
- pwsh runs `~/.profile` through `-Login`;
- fish loads `config.fish` before the init command.

`the_prompt_survives_a_user_precmd` covers the zsh `precmd` and bash `PROMPT_COMMAND` cases.

## References

- `man bash`, INVOCATION.
- `pwsh -h`, `-Login` and `-NoProfile`.
- zsh Files, startup and shutdown files.
