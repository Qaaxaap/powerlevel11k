# p11k shell layer: load the user's .zprofile in a login shell, then keep ZDOTDIR on the engine
# directory so the next startup file is the engine's.
_p11k_session=${ZDOTDIR:-$HOME}
_p11k_zdotdir=${P11K_ZDOTDIR:-$HOME}
ZDOTDIR=$_p11k_zdotdir
if [[ -r "$_p11k_zdotdir/.zprofile" ]]; then
  source "$_p11k_zdotdir/.zprofile"
fi
ZDOTDIR=$_p11k_session
