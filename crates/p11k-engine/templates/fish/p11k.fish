# p11k shell layer: load the user's rc when asked, then give the prompt to p11k.
if test -n "$P11K_USER_RC"; and test -r "$P11K_USER_RC"
    source "$P11K_USER_RC"
end

function fish_prompt
    set -e P11K_ENGINE
    printf '\n❯ \e]1337;p11k;p\a'
end
