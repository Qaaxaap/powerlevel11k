# p11k shell layer: load the user's .zshenv, then keep ZDOTDIR on the engine directory so the
# next startup file is the engine's.
_p11k_session=${ZDOTDIR:-$HOME}
_p11k_zdotdir=${P11K_ZDOTDIR:-$HOME}
ZDOTDIR=$_p11k_zdotdir
if [[ -r "$_p11k_zdotdir/.zshenv" ]]; then
  source "$_p11k_zdotdir/.zshenv"
fi
ZDOTDIR=$_p11k_session
