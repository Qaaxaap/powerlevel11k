# p11k shell layer: load the user's fish config, then give the prompt to p11k.
if test -n "$P11K_USER_RC"; and test -r "$P11K_USER_RC"
    source "$P11K_USER_RC"
else if test -r "$HOME/.config/fish/config.fish"
    source "$HOME/.config/fish/config.fish"
end

function fish_prompt
    printf '❯ '
end
