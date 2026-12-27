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
set -g _p11k_last_status 0
# Header physical rows reserved by the last ack. The resize redraw preserves this value; only an
# explicit geometry failure clears it. Input row counts are recomputed from the command line.
set -g _p11k_model_rows 0
set -g _p11k_model_known 0
set -g _p11k_fish_prompt_rows 0
set -g _p11k_resize_first 0
set -g _p11k_resize_hard_head 0
set -g _p11k_input_hard_head 0
set -g _p11k_resize_gen 0
set -g _p11k_konsole_repaint 0
set -g _p11k_fish_indent_path ''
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

function _p11k_find_fish_indent
    if test -n "$_p11k_fish_indent_path"
        return 0
    end
    set -l _fish (status fish-path 2>/dev/null)
    set -l _sibling (string replace -r '/fish$' '/fish_indent' -- "$_fish")
    if test -x "$_sibling"
        set -g _p11k_fish_indent_path "$_sibling"
        return 0
    end
    set -l _found (command -s fish_indent 2>/dev/null)
    if test -n "$_found"; and test -x "$_found"
        set -g _p11k_fish_indent_path "$_found"
        return 0
    end
    return 1
end

# Print three values: rows before the cursor, pending-wrap flag, and the visible cursor width from
# the prompt start. Hard-newline segments are measured from the command line. Fish adds prompt
# width plus syntax indentation to continuation lines; fish_indent --only-indent supplies the
# same indentation the line editor renders. Returns non-zero when the geometry cannot be read.
function _p11k_cursor_metrics --argument-names _cols _left
    if test -z "$_cols"; or not string match -qr '^[1-9][0-9]*$' -- "$_cols"
        return 1
    end
    # commandline prints the buffer followed by one newline. Keep that newline while splitting
    # into lines and drop the final artificial line after each split so a buffer that really ends
    # in a newline keeps its trailing empty line.
    set -l _raw (commandline | string collect -N)
    or return 1
    set -l _cursor (commandline -C)
    if test -z "$_cursor"; or not string match -qr '^[0-9]+$' -- "$_cursor"
        return 1
    end
    set -l _nl (printf '\n' | string collect -N)
    set -l _orig_lines (string split -- $_nl "$_raw")
    set -e _orig_lines[-1]
    set -l _before (string sub -l $_cursor -- "$_raw" | string collect -N)
    or return 1
    set -l _before_lines (string split -- $_nl "$_before")
    set -e _before_lines[-1]
    if test (count $_before_lines) -lt 1; or test (count $_orig_lines) -lt 1
        return 1
    end
    set -l _cursor_line (math (count $_before_lines) - 1)
    set -l _indented_lines $_orig_lines
    if test (count $_orig_lines) -gt 1
        if not _p11k_find_fish_indent
            return 1
        end
        set -l _indented (printf '%s' "$_raw" | "$_p11k_fish_indent_path" --only-indent 2>/dev/null | string collect -N)
        if test $status -ne 0
            return 1
        end
        set -l _candidate (string split -- $_nl "$_indented")
        set -e _candidate[-1]
        if test (count $_candidate) -ne (count $_orig_lines)
            return 1
        end
        set _indented_lines $_candidate
    end
    set -l _left_width (string length --visible -- "$_left")
    or return 1
    set -l _sum 0
    set -l _i 0
    while test $_i -lt $_cursor_line
        set -l _idx (math $_i + 1)
        set -l _line "$_indented_lines[$_idx]"
        set -l _vis (string length --visible -- "$_line")
        set -l _width (math "$_left_width + $_vis")
        set -l _rows 1
        if test $_width -gt 0
            set _rows (math "ceil($_width / $_cols)")
        end
        set _sum (math "$_sum + $_rows")
        set _i (math $_i + 1)
    end
    set -l _full_idx (math $_cursor_line + 1)
    if test $_full_idx -gt (count $_orig_lines); or test $_full_idx -gt (count $_indented_lines)
        return 1
    end
    set -l _orig_full "$_orig_lines[$_full_idx]"
    set -l _ind_full "$_indented_lines[$_full_idx]"
    set -l _added (math (string length -- "$_ind_full") - (string length -- "$_orig_full"))
    if test $_added -lt 0
        return 1
    end
    set -l _before_current "$_before_lines[-1]"
    set -l _vis (string length --visible -- "$_before_current")
    set -l _prefix (math "$_left_width + $_added + $_vis")
    if test $_prefix -lt 1
        set _prefix 1
    end
    set -l _cursor_rows (math "floor(($_prefix - 1) / $_cols)")
    set -l _rows (math "$_sum + $_cursor_rows")
    set -l _pending 0
    if test $_prefix -gt 0; and test (math "$_prefix % $_cols") -eq 0
        set _pending 1
    end
    printf '%s\n%s\n%s\n' "$_rows" "$_pending" "$_prefix"
end

function _p11k_rows_before_cursor --argument-names _cols _left
    set -l _metrics (_p11k_cursor_metrics $_cols "$_left")
    if test $status -ne 0; or test (count $_metrics) -ne 3
        return 1
    end
    echo $_metrics[1]
end

function _p11k_konsole_pre --argument-names _old_cols _new_cols _old_offset _model_rows _model_known _resize_first _input_hard_head
    # The first redraw after a fresh prompt leaves Konsole splitting the prompt row from the
    # continuation rows; growing then leaves the cursor one row below the prompt row, shrinking
    # splits the prompt row into ceil(old/new) rows.
    set -l _pre $_old_offset
    if test "$_resize_first" = 1
        if test "$_model_known" = 1
            set _pre (math "$_pre + $_model_rows")
        else
            set _pre 0
        end
    else if test "$_input_hard_head" = 1; and test $_pre -gt 0
        set -l _delta 1
        if test -n "$_old_cols"; and test "$_old_cols" -gt 0; and test "$_new_cols" -gt 0; and test "$_new_cols" -lt "$_old_cols"
            set _delta (math "ceil($_old_cols / $_new_cols)")
        end
        set _pre (math "max(0, $_pre - $_delta)")
    end
    echo $_pre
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
        # screen reset moves the prompt by the difference between the cursor's old model row and
        # the terminal-reflowed row. A hard first-row break left by the first prompt-height change
        # reflows as a separate segment; later repaints leave the input soft-wrapped.
        set -l _old_metrics (_p11k_cursor_metrics $_old_cols "$_old_left")
        set -l _old_ok 0
        if test $status -eq 0; and test (count $_old_metrics) -eq 3
            set _old_ok 1
        end
        set -l _new_metrics (_p11k_cursor_metrics $_cols "$_old_left")
        set -l _new_ok 0
        if test $status -eq 0; and test (count $_new_metrics) -eq 3
            set _new_ok 1
        end
        set -l _delta 0
        if test $_old_ok -eq 1; and test $_new_ok -eq 1
            set -l _old_rows $_old_metrics[1]
            set -l _old_prefix $_old_metrics[3]
            set -l _new_rows $_new_metrics[1]
            set -l _prompt_rows $_p11k_fish_prompt_rows
            set -l _reflow_rows $_new_rows
            if test "$_p11k_resize_hard_head" = 1; and test $_old_rows -gt 0
                set -l _rem (math "$_old_prefix - $_old_cols")
                if test $_rem -lt 1
                    set _rem 1
                end
                set _reflow_rows (math "1 + floor(($_rem - 1) / $_cols)")
            end
            set _delta (math "$_prompt_rows + $_old_rows - $_reflow_rows")
            if test "$_p11k_konsole_repaint" = 1
                set -g _p11k_konsole_repaint 0
                set _delta 0
            end
            set -g _p11k_model_known 1
            set -g _p11k_fish_prompt_rows 0
            if test "$_p11k_resize_first" = 1; and test $_new_rows -gt 0
                set -g _p11k_resize_hard_head 1
                set -g _p11k_input_hard_head 1
            else
                set -g _p11k_resize_hard_head 0
                set -g _p11k_input_hard_head 0
            end
            set -g _p11k_resize_first 0
        else
            # Geometry failure: clear the Header row model and tell the engine not to delete
            # rows; only a fresh prompt ack may restore it.
            set -g _p11k_model_rows 0
            set -g _p11k_model_known 0
            set -g _p11k_fish_prompt_rows 0
            set -g _p11k_resize_first 0
            set -g _p11k_resize_hard_head 0
            set -g _p11k_input_hard_head 0
            set -l _reflow 0
            if test "$fish_handle_reflow" = 1
                set _reflow 1
            end
            printf '\e]1337;p11k;r;%s;%s;%s;%s;%s;%s;%s;%s\a' \
                "$_p11k_resize_gen" "$_p11k_gen" "$_cols" "$_rows" 0 "$_reflow" 0 0
        end
        if test $_old_ok -eq 1; and test $_new_ok -eq 1
            set -l _reflow 0
            if test "$fish_handle_reflow" = 1
                set _reflow 1
            end
            printf '\e]1337;p11k;r;%s;%s;%s;%s;%s;%s;%s;%s\a' \
                "$_p11k_resize_gen" "$_p11k_gen" "$_cols" "$_rows" 0 "$_reflow" 0 1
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
    if test $_acked -eq 1
        set -g _p11k_model_rows $_p11k_rows
        set -g _p11k_model_known 1
    else
        set -g _p11k_model_rows 0
        set -g _p11k_model_known 0
    end
    set -g _p11k_fish_prompt_rows $_p11k_rows
    set -g _p11k_resize_first 1
    set -g _p11k_resize_hard_head 0
    set -g _p11k_input_hard_head 0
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

# Record the resize generation and geometry for the engine. When fish disables its own WINCH
# reflow the handler emits a prompt marker at the prompt row without repainting the prompt or
# input; the engine then performs only a guarded header refresh. With fish_handle_reflow=1 the
# native fish handler still calls commandline -f repaint; this handler only notifies the engine.
function _p11k_winch --on-signal WINCH
    if test "$_p11k_gen" -lt 1; or test "$_p11k_prompted" != 1
        return
    end
    if test "$_p11k_cmd_started" = 1; or test "$_p11k_after_command" = 1
        return
    end
    set -g _p11k_resize_gen (math $_p11k_resize_gen + 1)
    set -l _size (stty size 2>/dev/null | string split ' ')
    set -l _rows 0
    set -l _cols 0
    if test (count $_size) -ge 2; and string match -qr '^[0-9]+$' -- $_size[1] $_size[2]
        set _rows $_size[1]
        set _cols $_size[2]
    end
    set -l _left '❯ '
    if test "$_p11k_input" = 1
        set _left "$_p11k_left"
    end
    set -l _reflow 0
    if test "$fish_handle_reflow" = 1
        set _reflow 1
    end
    set -l _offset 0
    set -l _pending 0
    set -l _known 0
    if test $_cols -gt 0; and test $_rows -gt 0
        set -l _metrics (_p11k_cursor_metrics $_cols "$_left")
        if test $status -eq 0; and test (count $_metrics) -eq 3
            set _known 1
            set _offset $_metrics[1]
            set _pending $_metrics[2]
        end
    end
    # Konsole reflows completed lines but leaves the active wrapped input row on its first row.
    # Move the cursor down by the rows fish's commandline repaint moves up so the repaint starts
    # at the reflowed prompt row, then let the repaint redraw the input.
    if test $_reflow = 0; and test $_known = 1; and set -q KONSOLE_VERSION
        set -l _old_offset 0
        if test -n "$_p11k_last_cols"; and test "$_p11k_last_cols" -gt 0
            set -l _old_metrics (_p11k_cursor_metrics $_p11k_last_cols "$_left")
            if test $status -eq 0; and test (count $_old_metrics) -eq 3
                set _old_offset $_old_metrics[1]
            end
        end
        set -l _pre (_p11k_konsole_pre "$_p11k_last_cols" "$_cols" "$_old_offset" "$_p11k_model_rows" "$_p11k_model_known" "$_p11k_resize_first" "$_p11k_input_hard_head")
        if test $_pre -gt 0
            printf '\e[%sB' $_pre
        end
        set -g _p11k_konsole_repaint 1
        commandline -f repaint
        return
    end
    if test $_reflow = 0; and test $_known = 1
        if test $_offset -gt 0
            printf '\e[%sA' $_offset
        end
        printf '\e]1337;p11k;r;%s;%s;%s;%s;%s;%s;%s;%s\a\e]1337;p11k;p;%s\a' \
            "$_p11k_resize_gen" "$_p11k_gen" "$_cols" "$_rows" "$_offset" "$_reflow" "$_pending" "$_known" "$_p11k_gen"
        if test $_offset -gt 0
            printf '\e[%sB' $_offset
        end
    else
        printf '\e]1337;p11k;r;%s;%s;%s;%s;%s;%s;%s;%s\a' \
            "$_p11k_resize_gen" "$_p11k_gen" "$_cols" "$_rows" "$_offset" "$_reflow" "$_pending" "$_known"
    end
end
