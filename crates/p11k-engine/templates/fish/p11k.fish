# p11k shell layer: load the user's rc when asked, then give the prompt to p11k.
if test -n "$P11K_USER_RC"; and test -r "$P11K_USER_RC"
    source "$P11K_USER_RC"
end

# Prompt shape, refreshed from the ack on every prompt.
set -g _p11k_gen 0
set -g _p11k_rows 0
set -g _p11k_input 0
set -g _p11k_left '❯ '
set -g _p11k_right ''
set -g _p11k_indent 1
set -g _p11k_last_cols $COLUMNS
set -g _p11k_last_rows $LINES
set -g _p11k_prompted 0
set -g _p11k_fold 0
set -g _p11k_transient ''
set -g fish_transient_prompt 0

# Remember the size that belonged to the last prompt after a command. A later size change can
# then only mean a resize while the prompt was visible, where the prompt is redrawn in place.
function _p11k_postexec --on-event fish_postexec
    set -g _p11k_last_cols $COLUMNS
    set -g _p11k_last_rows $LINES
end

function _p11k_read_ack
    set -l _expected $argv[1]
    set -l _wait 0
    while test $_wait -lt 400
        if test -f "$P11K_ACK"
            set -l _ack
            while read -l _line
                set -a _ack $_line
            end < "$P11K_ACK"
            if test (count $_ack) -ge 7
                if test "$_ack[7]" = "$_expected"
                    rm -f "$P11K_ACK"
                    set -g _p11k_rows $_ack[1]
                    set -g _p11k_input $_ack[3]
                    set -g _p11k_left $_ack[4]
                    set -g _p11k_right $_ack[5]
                    set -g _p11k_indent $_ack[6]
                    set -g _p11k_fold $_ack[2]
                    set -g _p11k_transient $_ack[8]
                    return 0
                end
            end
        end
        sleep 0.005
        set _wait (math $_wait + 1)
    end
    return 1
end

function fish_prompt
    if test "$argv[1]" = "--final-rendering"
        if test "$_p11k_fold" = 1; and test -n "$_p11k_transient"
            printf '%s' "$_p11k_transient"
        end
        return
    end
    set -e P11K_ENGINE
    set -l _resized 0
    if test $COLUMNS != $_p11k_last_cols; or test $LINES != $_p11k_last_rows
        set _resized 1
    end
    set -g _p11k_last_cols $COLUMNS
    set -g _p11k_last_rows $LINES
    set -l _redraw 0
    if test $_resized -eq 1; and test $_p11k_prompted -eq 1
        set _redraw 1
    end
    set -g _p11k_prompted 1
    # A resize redraw reprints the prompt string from the previous ack and emits its signal;
    # the engine refreshes the header in place from the current snapshot. No new handshake is
    # needed while the header height fits the rows already reserved.
    if test $_redraw -eq 1
        set -l _old_left '❯ '
        if test "$_p11k_input" = 1
            set _old_left "$_p11k_left"
        end
        printf '\r'
        if test "$_p11k_rows" -gt 0
            printf '\n%.0s' (seq 1 $_p11k_rows)
        end
        printf '\e]1337;p11k;p;%s\a%s' "$_p11k_gen" "$_old_left"
        return
    end
    set -g _p11k_gen (math $_p11k_gen + 1)
    rm -f "$P11K_ACK"
    printf 'h\t%s\n' "$_p11k_gen" >> "$P11K_ANNOUNCE"
    set -g _p11k_rows 0
    set -g _p11k_input 0
    set -g _p11k_left '❯ '
    set -g _p11k_right ''
    set -g _p11k_indent 1
    set -g _p11k_fold 0
    set -g _p11k_transient ''
    set -l _acked 0
    if _p11k_read_ack $_p11k_gen
        set _acked 1
    end
    set -g fish_transient_prompt 0
    if test "$_p11k_fold" = 1; and test -n "$_p11k_transient"
        set -g fish_transient_prompt 1
    end
    set -l _left '❯ '
    set -l _right ''
    if test "$_p11k_input" = 1
        set _left "$_p11k_left"
        set _right "$_p11k_right"
    end
    printf '\r'
    if test "$_p11k_rows" -gt 0
        printf '\n%.0s' (seq 1 $_p11k_rows)
    end
    if test $_acked -eq 1
        printf '\e]1337;p11k;p;%s\a%s' "$_p11k_gen" "$_left"
    else
        printf '%s' "$_left"
    end
end

function fish_right_prompt
    if test "$argv[1]" = "--final-rendering"
        return
    end
    if test "$_p11k_input" = 1; and test -n "$_p11k_right"
        printf '%s' "$_p11k_right"
        if test "$_p11k_indent" -gt 0
            string repeat -n $_p11k_indent ' '
        end
    end
end
