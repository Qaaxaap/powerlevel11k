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
_p11k_prompt() {
  unset P11K_ENGINE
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
  while (( _wait < 400 )); do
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
  local _signal=''
  if (( _acked )); then
    _signal=$'%{\e]1337;p11k;p;'"$_p11k_gen"$'\a%}'
  fi
  PROMPT=$'\r'"$_lead$_signal$_left"
  RPROMPT=$_right
  ZLE_RPROMPT_INDENT=$_indent
}
add-zsh-hook precmd _p11k_prompt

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
    if [[ "${_p11k_fold:-0}" == 1 && -n "${_p11k_transient:-}" ]]; then
      PROMPT=$_p11k_transient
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
