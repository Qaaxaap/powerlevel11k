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
_p11k_prompt() {
  PROMPT=$'\n❯ %{\e]1337;p11k;p\a%}'
  unset P11K_ENGINE
}
add-zsh-hook precmd _p11k_prompt
_p11k_prompt

# A login shell reads .zlogin and .zlogout after .zshrc. Restore the user's ZDOTDIR so those
# files come from the user directory, not the engine directory.
export ZDOTDIR=$_p11k_zdotdir
unset _p11k_session _p11k_zdotdir
