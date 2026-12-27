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
set -g _p11k_last_cols 0
set -g _p11k_last_rows 0
set -g _p11k_prompted 0
set -g _p11k_fold 0
set -g _p11k_transient ''
set -g _p11k_prompt_text ''
set -g _p11k_markers 0
set -g _p11k_cmd_started 0
set -g _p11k_after_command 0
set -g _hard 0
set -g _p11k_last_status 0
set -g _p11k_last_pipes
set -g _p11k_last_duration ''
set -g fish_transient_prompt 0
set -g _p11k_osc $P11K_OSC
if set -q P11K_OSC; set -e P11K_OSC; end
if set -q VSCODE_INJECTION; set -e VSCODE_INJECTION; end
if set -q VSCODE_NONCE
    set -g _p11k_nonce $VSCODE_NONCE
    set -e VSCODE_NONCE
else
    set -g _p11k_nonce ''
end
set -g _p11k_env_vars
if test "$_p11k_osc" = 633; and set -q VSCODE_SHELL_ENV_REPORTING
    for key in (string split ',' -- $VSCODE_SHELL_ENV_REPORTING)
        if string match -rq '^[A-Za-z_][A-Za-z0-9_]*$' -- $key
            set -a _p11k_env_vars $key
        end
    end
end
if set -q VSCODE_SHELL_ENV_REPORTING; set -e VSCODE_SHELL_ENV_REPORTING; end
if test "$_p11k_osc" = 633
    set -g _p11k_mark_a (printf '\e]633;A\a')
    set -g _p11k_mark_b (printf '\e]633;B\a')
    set -g _p11k_mark_c (printf '\e]633;C\a')
    set -g _p11k_mark_d (printf '\e]633;D;')
    set -g _p11k_mark_e (printf '\e]633;E;')
    set -g _p11k_mark_p (printf '\e]633;P;Cwd=')
    set -g _p11k_mark_rich (printf '\e]633;P;HasRichCommandDetection=True\a')
    set -g _p11k_mark_h (printf '\e]633;H\a')
    set -g _p11k_mark_i (printf '\e]633;I\a')
    set -g _p11k_mark_iswindows (printf '\e]633;P;IsWindows=False\a')
    set -g _p11k_mark_prompt (printf '\e]633;P;Prompt=')
else
    set -g _p11k_osc 133
    set -g _p11k_mark_a (printf '\e]133;A\a')
    set -g _p11k_mark_b (printf '\e]133;B\a')
    set -g _p11k_mark_c (printf '\e]133;C\a')
    set -g _p11k_mark_d (printf '\e]133;D;')
end

function _p11k_escape_633
    set -l s $argv[1]
    set -l out ''
    for c in (string split '' -- $s)
        switch $c
            case '\\'
                set out "$out\\\\"
            case ';'
                set out "$out\\x3b"
            case \n
                set out "$out\\x0a"
            case \t
                set out "$out\\x09"
            case \r
                set out "$out\\x0d"
            case '*'
                set -l n (printf '%d' "'$c")
                if test $n -lt 32 -o $n -eq 127
                    set -l hex (printf '%02x' $n)
                    set out "$out\\x$hex"
                else
                    set out "$out$c"
                end
        end
    end
    printf '%s' "$out"
end

function _p11k_preexec --on-event fish_preexec
    set -g _p11k_cmd_started 1
    printf 'c\t%s\n' $_p11k_gen >> $P11K_ANNOUNCE
    if test "$_p11k_markers" != 1
        return
    end
    if test "$_p11k_osc" = 633
        set -l _esc (_p11k_escape_633 "$argv[1]")
        printf '%s%s;%s\a%s' $_p11k_mark_e "$_esc" $_p11k_nonce $_p11k_mark_c
    else
        printf '%s' $_p11k_mark_c
    end
end

function _p11k_emit_props
    set -l _cwd (_p11k_escape_633 "$PWD")
    printf '%s' $_p11k_mark_rich
    if test -n "$_p11k_nonce"
        printf '%s%s;%s\a' $_p11k_mark_p "$_cwd" $_p11k_nonce
    else
        printf '%s%s\a' $_p11k_mark_p "$_cwd"
    end
    if test -n "$_p11k_prompt_text"
        set -l _prompt (_p11k_escape_633 "$_p11k_prompt_text")
        printf '%s%s\a' $_p11k_mark_prompt "$_prompt"
    end
    printf '%s' $_p11k_mark_iswindows
end

function _p11k_emit_env
    if test (count $_p11k_env_vars) -eq 0
        return
    end
    set -l _start "EnvSingleStart;1;$_p11k_nonce"
    set -l _end "EnvSingleEnd;$_p11k_nonce"
    printf '\e]633;%s\a' $_start
    for _key in $_p11k_env_vars
        if set -q $_key
            set -l _value $$_key
            set -l _esc (_p11k_escape_633 "$_value")
            printf '\e]633;EnvSingleEntry;%s;%s;%s\a' $_key "$_esc" $_p11k_nonce
        end
    end
    printf '\e]633;%s\a' $_end
end

# Remember the size that belonged to the last prompt after a command. A later size change can
# then only mean a resize while the prompt was visible, where the prompt is redrawn in place.
function _p11k_postexec --on-event fish_postexec
    set -l _status $status
    set -g _p11k_after_command 1
    if test "$_p11k_cmd_started" = 1
        set -g _p11k_cmd_started 0
        if test "$_p11k_markers" = 1
            printf '%s%s\a' $_p11k_mark_d $_status
        end
    end
end

printf 'e\t1\n' >> $P11K_ANNOUNCE

function _p11k_read_ack
    set -l _expected $argv[1]
    set -l _wait 0
    # Allow about five seconds on a loaded machine; normal prompts leave as soon as the ack is readable.
    while test $_wait -lt 1000
        if test -f "$P11K_ACK"
            set -l _ack
            while read -l _line
                set -a _ack $_line
            end < "$P11K_ACK"
            if test (count $_ack) -ge 9
                if test "$_ack[7]" = "$_expected"
                    rm -f "$P11K_ACK"
                    set -g _p11k_rows $_ack[1]
                    set -g _p11k_input $_ack[3]
                    set -g _p11k_left $_ack[4]
                    set -g _p11k_right $_ack[5]
                    set -g _p11k_indent $_ack[6]
                    set -g _p11k_fold $_ack[2]
                    set -g _p11k_transient $_ack[8]
                    set -g _p11k_prompt_text $_ack[9]
                    set -g _p11k_markers 1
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
    set -l _p11k_status $status
    set -l _p11k_pipes $pipestatus
    set -l _p11k_ran $_p11k_after_command
    set -l _p11k_duration ''
    if test "$_p11k_ran" = 1
        set _p11k_duration $CMD_DURATION
        set -g _p11k_last_status $_p11k_status
        set -g _p11k_last_pipes $_p11k_pipes
        set -g _p11k_last_duration $_p11k_duration
    else if test "$_p11k_gen" -gt 0
        set _p11k_status $_p11k_last_status
        set _p11k_pipes $_p11k_last_pipes
        set _p11k_duration $_p11k_last_duration
    else
        set _p11k_status 0
        set _p11k_pipes
        set _p11k_duration ''
    end
    if test "$argv[1]" = "--final-rendering"
        if test "$_p11k_markers" = 1; and test "$_p11k_fold" = 1; and test -n "$_p11k_transient"
            printf '%s%s%s' $_p11k_mark_a "$_p11k_transient" $_p11k_mark_b
        end
        return
    end
    set -e P11K_ENGINE
    # fish 4.9 passes terminal width and height to the prompt functions as argv. Prefer the
    # arguments so a resize is detected even when the command ran under a different size; fall
    # back to the terminal size for versions that do not pass them.
    set -l _cols
    set -l _rows
    if test (count $argv) -ge 2; and string match -qr '^[0-9]+$' -- $argv[1] $argv[2]
        set _cols $argv[1]
        set _rows $argv[2]
    else
        set -l _size (stty size | string split ' ')
        if test (count $_size) -ge 2; and string match -qr '^[0-9]+$' -- $_size[1] $_size[2]
            set _rows $_size[1]
            set _cols $_size[2]
        end
    end
    set -l _resized 0
    set -l _old_cols "$_p11k_last_cols"
    set -l _old_rows "$_p11k_last_rows"
    if test "$_cols" != "$_p11k_last_cols"; or test "$_rows" != "$_p11k_last_rows"
        set _resized 1
    end
    set -g _p11k_last_cols $_cols
    set -g _p11k_last_rows $_rows
    set -l _redraw 0
    # After a command the prompt must go through a fresh ack even if the terminal was resized
    # while the command ran: the prompt-visible redraw path reprints the old ack and would skip
    # the header repaint and properties at the new size.
    if test $_resized -eq 1; and test $_p11k_prompted -eq 1; and test "$_p11k_after_command" != 1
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
        # The engine paints the header, so a resize redraw prints no reserved rows. Fish's
        # screen reset leaves the cursor above the input at an offset that depends on the
        # previous prompt height and the wrapped input segments. Move it by the row difference
        # the reset did not apply. `_hard` counts the hard line breaks fish introduced when the
        # prompt height last changed: those segments stay separate when the input reflows,
        # while the rest of the input moves between the old and new wrap count.
        if test -n "$_cols"
            set -l _buffer (commandline)
            set -l _cursor (commandline -C)
            set -l _before (string sub -l $_cursor -- "$_buffer")
            set -f _prefix (math (string length --visible -- "$_old_left") + (string length --visible -- "$_before"))
        end
        if not set -q _p11k_model_rows
            set -g _p11k_model_rows $_p11k_rows
        end
        set -l _old_wrap (math "floor(($_prefix - 1) / $_old_cols)")
        set -l _new_wrap (math "floor(($_prefix - 1) / $_cols)")
        set -l _prev $_p11k_model_rows
        set -g _p11k_model_rows 0
        set -l _k (math "min($_old_wrap, $_hard)")
        set -l _projected (math "$_k * ceil($_old_cols / $_cols) + floor(($_prefix - $_k * $_old_cols - 1) / $_cols)")
        set -l _delta (math "$_prev + $_old_wrap - $_projected")
        if test $_prev -gt 0
            set -g _hard (math "max($_new_wrap - $_old_wrap, 0)")
        else
            set -g _hard 0
        end
        if test $_delta -lt 0
            printf '\e[%sA' (math "0 - $_delta")
        else if test $_delta -gt 0
            printf '\e[%sB' $_delta
        end
        # The engine repaints the header and its A for a prompt-visible redraw; fish adds the
        # command-start B for the input row. A continuation resize also reaches this branch while
        # the engine is Running (its signal is ignored), so B moves the command start/decoration
        # to the continuation line; prompt start and navigation stay at the first prompt line.
        printf '\e]1337;p11k;p;%s\a%s' "$_p11k_gen" "$_old_left"
        if test "$_p11k_markers" = 1
            printf '%s' $_p11k_mark_b
        end
        return
    end
    set -g _p11k_markers 0
    set -g _p11k_prompt_text ''
    set -g _p11k_after_command 0
    # Snapshot the exported shell environment before announcing the prompt. The engine reads it
    # when it handles `h`; writing it first guarantees the file belongs to this generation. A
    # shell builtin cannot preserve arbitrary bytes and NUL separators, so use `env` from PATH.
    if set -q P11K_ENV; and test -n "$P11K_ENV"
        if command env -0 > "$P11K_ENV"
            printf 'P11K_ENV_GENERATION=%s\0' (math $_p11k_gen + 1) >> "$P11K_ENV"
        end
    end
    if set -q P11K_STATE; and test -n "$P11K_STATE"
        set -l _p11k_first 0
        if test "$_p11k_gen" = 0
            set _p11k_first 1
        end
        set -l _p11k_generation (math $_p11k_gen + 1)
        set -l _p11k_pipes_text (string join ' ' -- $_p11k_pipes)
        # `jobs` prints a notice to stderr when there are no jobs; count one line per job.
        set -l _p11k_jobs (jobs 2>/dev/null | count)
        set -l _p11k_history (count $history)
        printf 'GENERATION=%s\0PWD=%s\0EXIT_STATUS=%s\0PIPESTATUS=%s\0FIRST_PROMPT=%s\0DURATION_MS=%s\0BACKGROUND_JOBS=%s\0HISTORY_NUMBER=%s\0KEYMAP=%s\0OVERWRITE=%s\0REGION=%s\0PER_DIRECTORY_HISTORY=%s\0' \
            "$_p11k_generation" "$PWD" "$_p11k_status" "$_p11k_pipes_text" "$_p11k_first" "$_p11k_duration" "$_p11k_jobs" "$_p11k_history" main 0 0 '' > "$P11K_STATE"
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
    set -g _p11k_model_rows $_p11k_rows
    set -g _hard 0
    set -l _left '❯ '
    set -l _right ''
    if test "$_p11k_input" = 1
        set _left "$_p11k_left"
        set _right "$_p11k_right"
    end
    if test "$_p11k_osc" = 633; and test "$_p11k_markers" = 1
        _p11k_emit_props
        _p11k_emit_env
    end
    printf '\r'
    if test "$_p11k_rows" -gt 0
        printf '\n%.0s' (seq 1 $_p11k_rows)
    end
    if test $_acked -eq 1
        printf '\e]1337;p11k;p;%s\a%s' "$_p11k_gen" "$_left"
        if test "$_p11k_markers" = 1
            printf '%s' $_p11k_mark_b
        end
    else
        printf '%s' "$_left"
    end
end

function fish_right_prompt
    if test "$argv[1]" = "--final-rendering"
        return
    end
    if test "$_p11k_input" = 1; and test -n "$_p11k_right"
        if test "$_p11k_osc" = 633; and test "$_p11k_markers" = 1
            printf '%s%s%s' $_p11k_mark_h "$_p11k_right" $_p11k_mark_i
        else
            printf '%s' "$_p11k_right"
        end
        if test "$_p11k_indent" -gt 0
            string repeat -n $_p11k_indent ' '
        end
    end
end

# Fish disables its own WINCH repaint for some terminals. Repaint once on the same signal when
# that handler leaves the prompt untouched, so native and supplementary paths never both run.
function _p11k_winch --on-signal WINCH
    if test "$fish_handle_reflow" = 0
        commandline -f repaint
    end
end
