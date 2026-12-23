# p11k shell layer: load the user's .zshrc, then give the prompt to p11k.
_p11k_session=${ZDOTDIR:-$HOME}
_p11k_zdotdir=${P11K_ZDOTDIR:-$HOME}
ZDOTDIR=$_p11k_zdotdir
if [[ -n "${P11K_USER_RC:-}" && -r "$P11K_USER_RC" ]]; then
  source "$P11K_USER_RC"
elif [[ -r "$_p11k_zdotdir/.zshrc" ]]; then
  source "$_p11k_zdotdir/.zshrc"
fi

# A user precmd may set PROMPT on every prompt. Register after the user rc, so this hook runs
# last and wins.
autoload -Uz add-zsh-hook
# The prompt string carries text from the theme (directories, branch names, content). With
# prompt_subst on, zle would expand `$VAR` and run `$(...)` from that text. The engine emits
# prompt escapes, not parameter expansions, so the option can stay off.
unsetopt prompt_subst
_p11k_gen=0
_p11k_rows=0
_p11k_input=0
_p11k_left=$'❯ '
_p11k_right=''
_p11k_indent=1
_p11k_fold=0
_p11k_transient=''
_p11k_prompt_text=''
_p11k_markers=0
_p11k_cmd_started=0
_p11k_ps2_original=${PS2-}
_p11k_wrapped_ps2=''
_p11k_env_vars=()
_p11k_osc=${P11K_OSC:-133}
unset P11K_OSC VSCODE_INJECTION
_p11k_nonce=${VSCODE_NONCE:-}
unset VSCODE_NONCE
if [[ $_p11k_osc == 633 && -n "${VSCODE_SHELL_ENV_REPORTING:-}" ]]; then
  for _p11k_var in ${(s:,:)VSCODE_SHELL_ENV_REPORTING}; do
    if [[ $_p11k_var == [[:alpha:]_]* && $_p11k_var != *[^[:alnum:]_]* ]]; then
      _p11k_env_vars+=("$_p11k_var")
    fi
  done
  unset _p11k_var
fi
unset VSCODE_SHELL_ENV_REPORTING
# A and B go into zsh prompt strings, so they are wrapped in %{...%} to keep them zero-width
# for ZLE; C, D, E, P and the continuation/right-prompt markers are printed around their text.
if [[ $_p11k_osc == 633 ]]; then
  _p11k_mark_a=$'%{\e]633;A\a%}'
  _p11k_mark_b=$'%{\e]633;B\a%}'
  _p11k_mark_c=$'\e]633;C\a'
  _p11k_mark_d=$'\e]633;D;'
  _p11k_mark_e=$'\e]633;E;'
  _p11k_mark_p=$'\e]633;P;Cwd='
  _p11k_mark_rich=$'\e]633;P;HasRichCommandDetection=True\a'
  _p11k_mark_f=$'%{\e]633;F\a%}'
  _p11k_mark_g=$'%{\e]633;G\a%}'
  _p11k_mark_h=$'%{\e]633;H\a%}'
  _p11k_mark_i=$'%{\e]633;I\a%}'
  _p11k_mark_iswindows=$'\e]633;P;IsWindows=False\a'
  _p11k_mark_prompt=$'\e]633;P;Prompt='
  _p11k_mark_cont=$'\e]633;P;ContinuationPrompt='
else
  _p11k_mark_a=$'%{\e]133;A\a%}'
  _p11k_mark_b=$'%{\e]133;B\a%}'
  _p11k_mark_c=$'\e]133;C\a'
  _p11k_mark_d=$'\e]133;D;'
fi

# Escape an OSC 633 E/P value: backslash, semicolon and control bytes become \\, \\x3b or
# \\xHH. The terminal passes other bytes through unchanged.
_p11k_escape_633() {
  emulate -L zsh
  setopt no_multibyte 2>/dev/null
  local _s=$1 _out= _c _i
  for (( _i = 1; _i <= ${#_s}; _i++ )); do
    _c=${_s[_i]}
    case $_c in
      ('\') _out+='\\' ;;
      (';') _out+='\x3b' ;;
      ($'\n') _out+='\x0a' ;;
      ($'\t') _out+='\x09' ;;
      ($'\r') _out+='\x0d' ;;
      ([[:cntrl:]]) printf -v _c '\\x%02x' "'$_c"; _out+=$_c ;;
      (*) _out+=$_c ;;
    esac
  done
  REPLY=$_out
}

# Wrap PS2 in 633;F/633;G only while p11k owns the prompt, so command detection sees the
# continuation region. The original text is reported as ContinuationPrompt.
_p11k_update_ps2() {
  if [[ $_p11k_osc != 633 ]]; then
    return 0
  fi
  if (( _p11k_markers )); then
    if [[ -z $_p11k_wrapped_ps2 || $PS2 != "$_p11k_wrapped_ps2" ]]; then
      _p11k_ps2_original=$PS2
      _p11k_wrapped_ps2="${_p11k_mark_f}${_p11k_ps2_original}${_p11k_mark_g}"
      PS2=$_p11k_wrapped_ps2
    fi
  elif [[ -n $_p11k_wrapped_ps2 && $PS2 == "$_p11k_wrapped_ps2" ]]; then
    PS2=$_p11k_ps2_original
    _p11k_wrapped_ps2=''
  fi
}

_p11k_emit_props() {
  local _value
  print -rn -- "$_p11k_mark_rich"
  _p11k_escape_633 "$PWD"
  _value=$REPLY
  if [[ -n $_p11k_nonce ]]; then
    print -rn -- "${_p11k_mark_p}${_value};${_p11k_nonce}"$'\a'
  else
    print -rn -- "${_p11k_mark_p}${_value}"$'\a'
  fi
  if [[ -n $_p11k_prompt_text ]]; then
    _p11k_escape_633 "$_p11k_prompt_text"
    print -rn -- "${_p11k_mark_prompt}${REPLY}"$'\a'
  fi
  if [[ -n $_p11k_ps2_original ]]; then
    _p11k_escape_633 "$_p11k_ps2_original"
    print -rn -- "${_p11k_mark_cont}${REPLY}"$'\a'
  fi
  print -rn -- "$_p11k_mark_iswindows"
}

_p11k_emit_env() {
  (( ${#_p11k_env_vars[@]} )) || return 0
  local _start="EnvSingleStart;1;${_p11k_nonce}" _end="EnvSingleEnd;${_p11k_nonce}" _var _value
  print -rn -- $'\e]633;'"$_start"$'\a'
  for _var in "${_p11k_env_vars[@]}"; do
    if [[ -n "${(P)_var+x}" ]]; then
      _value=${(P)_var}
      _p11k_escape_633 "$_value"
      print -rn -- $'\e]633;EnvSingleEntry;'"$_var"$';'"${REPLY};${_p11k_nonce}"$'\a'
    fi
  done
  print -rn -- $'\e]633;'"$_end"$'\a'
}

# Report a real command submission. The engine uses this event for `same-dir`; C and (when the
# terminal uses VS Code's OSC 633) E are emitted before the command can produce output.
_p11k_preexec() {
  _p11k_cmd_started=1
  print -r -- "c"$'\t'"$_p11k_gen" >> "$P11K_ANNOUNCE"
  (( _p11k_markers )) || return 0
  if [[ $_p11k_osc == 633 ]]; then
    _p11k_escape_633 "$1"
    print -rn -- "${_p11k_mark_e}${REPLY};${_p11k_nonce}"$'\a'"${_p11k_mark_c}"
  else
    print -rn -- "$_p11k_mark_c"
  fi
}

_p11k_prompt() {
  local _p11k_status=$?
  if (( _p11k_cmd_started )); then
    _p11k_cmd_started=0
    if (( _p11k_markers )); then
      print -rn -- "${_p11k_mark_d}${_p11k_status}"$'\a'
    fi
  fi
  _p11k_markers=0
  _p11k_prompt_text=''
  unset P11K_ENGINE
  # Snapshot the exported shell environment before announcing the prompt. The engine reads it
  # when it handles `h`; writing it first guarantees the file belongs to this generation. A
  # shell builtin cannot preserve arbitrary bytes and NUL separators, so use `env` from PATH.
  if [[ -n "${P11K_ENV:-}" ]]; then
    command env -0 > "$P11K_ENV"
  fi
  _p11k_gen=$((_p11k_gen + 1))
  rm -f "$P11K_ACK"
  print -r -- "h"$'\t'"$_p11k_gen" >> "$P11K_ANNOUNCE"
  _p11k_rows=0
  _p11k_input=0
  _p11k_left=$'❯ '
  _p11k_right=''
  _p11k_indent=1
  _p11k_fold=0
  _p11k_transient=''
  local _wait=0
  local _acked=0
  local _left=$'❯ '
  local _right=''
  local _indent=1
  # Allow about five seconds on a loaded machine; normal prompts leave as soon as the ack is readable.
  while (( _wait < 1000 )); do
    if [[ -f "$P11K_ACK" ]]; then
      local -a _ack=("${(@f)$(<"$P11K_ACK")}")
      if [[ "${_ack[7]:-}" == "$_p11k_gen" ]]; then
        rm -f "$P11K_ACK"
        _acked=1
        _p11k_rows=${_ack[1]:-0}
        _p11k_input=${_ack[3]:-0}
        _p11k_left=${_ack[4]:-}
        _p11k_right=${_ack[5]:-}
        _indent=${_ack[6]:-1}
        _p11k_fold=${_ack[2]:-0}
        _p11k_transient=${_ack[8]:-}
        _p11k_prompt_text=${_ack[9]:-}
        _p11k_markers=1
        if [[ "$_p11k_input" == 1 ]]; then
          _left=$_p11k_left
          _right=$_p11k_right
        fi
        break
      fi
    fi
    sleep 0.005
    _wait=$((_wait + 1))
  done
  local _lead=''
  local _i
  for (( _i = 0; _i < _p11k_rows; _i++ )); do
    _lead+=$'\n'
  done
  if [[ $_p11k_osc == 633 ]]; then
    _p11k_update_ps2
  fi
  if (( _p11k_markers )) && [[ $_p11k_osc == 633 ]]; then
    _p11k_emit_props
    _p11k_emit_env
  fi
  local _signal=''
  if (( _acked )); then
    _signal=$'%{\e]1337;p11k;p;'"$_p11k_gen"$'\a%}'
  fi
  PROMPT=$'\r'"$_lead$_signal$_left"
  if (( _p11k_markers )); then
    PROMPT+=$_p11k_mark_b
  fi
  if [[ $_p11k_osc == 633 && $_p11k_markers == 1 && -n $_right ]]; then
    RPROMPT="${_p11k_mark_h}${_right}${_p11k_mark_i}"
  else
    RPROMPT=$_right
  fi
  ZLE_RPROMPT_INDENT=$_indent
}
add-zsh-hook precmd _p11k_prompt
add-zsh-hook preexec _p11k_preexec
print -r -- $'e\t1' >> "$P11K_ANNOUNCE"

# A command submission folds the prompt to the transient string carried in the ack. The busy
# guard prevents a re-entrant reset-prompt from calling this hook again.
#
# Plugins that use `add-zle-hook-widget` leave `zle-line-finish` as a `user:azhw:*` dispatcher.
# Copying that dispatcher with `zle -A` and invoking it under another widget name makes it look
# up hooks for the new name, so their hooks never run. Register with add-zle-hook-widget instead;
# only plain widget chains go through `zle -A`.
_p11k_line_finish() {
  ((${+_p11k_busy})) && return 0
  typeset -g _p11k_busy=1
  {
    if [[ "${_p11k_chain_prev:-0}" == 1 ]]; then
      zle ._p11k_prev_line_finish -- "$@"
    fi
    if (( _p11k_markers )) && [[ "${_p11k_fold:-0}" == 1 && -n "${_p11k_transient:-}" ]]; then
      PROMPT="${_p11k_mark_a}${_p11k_transient}${_p11k_mark_b}"
      RPROMPT=''
      zle .reset-prompt
    fi
  } always {
    unset _p11k_busy
  }
}
_p11k_noop() { :; }
_p11k_chain_prev=0
# zsh's add-zle-hook-widget is the supported hook registry; plugins such as zsh-autocomplete
# register there before this template runs. At `.zshrc` time the `widgets` map may still be
# empty, so detect the registry rather than the widget name, and join it before ZLE starts.
# It calls existing hooks and ours in registration order. Without it, fall back to the direct
# widget chain.
_p11k_azhw=0
if zmodload zsh/zle 2>/dev/null && autoload -Uz add-zle-hook-widget 2>/dev/null && (( $+functions[add-zle-hook-widget] )); then
  add-zle-hook-widget zle-line-finish _p11k_line_finish && _p11k_azhw=1
fi
if (( ! _p11k_azhw )); then
  zle -N ._p11k_prev_line_finish _p11k_noop
  if [[ -n "${widgets[zle-line-finish]:-}" ]]; then
    zle -A zle-line-finish ._p11k_prev_line_finish
    _p11k_chain_prev=1
  fi
  zle -N zle-line-finish _p11k_line_finish
fi

# A login shell reads .zlogin and .zlogout after .zshrc. Restore the user's ZDOTDIR so those
# files come from the user directory, not the engine directory.
export ZDOTDIR=$_p11k_zdotdir
unset _p11k_session _p11k_zdotdir
