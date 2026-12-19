use super::*;

#[test]
fn prompt_states_follow_requests_input_and_signals() {
    let mut refresh = PromptRefresh::new();
    assert_eq!(refresh.state, PromptState::Running);

    refresh.begin_request(2, Path::new("/tmp"));
    refresh.record_ack(2, Path::new("/tmp"), Some(rendered(2)));
    assert_eq!(refresh.state, PromptState::Running);

    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    assert_eq!(refresh.state, PromptState::Prompt);

    refresh.input(b"a");
    assert_eq!(refresh.state, PromptState::Typing);

    refresh.input(&csi("24;1R"));
    assert_eq!(refresh.state, PromptState::Typing);

    assert_eq!(refresh.signal(2), SignalAction::Refresh);
    assert_eq!(refresh.state, PromptState::Typing);

    refresh.input(b"\r");
    assert_eq!(refresh.state, PromptState::Running);
}

#[test]
fn bracketed_newlines_stay_editable_and_enter_submits() {
    let mut refresh = acknowledged(Path::new("/tmp"), 2);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));

    // A newline inside a bracketed paste is text; the prompt stays editable.
    refresh.input(b"\x1b[200~x\ny\x1b[201~");
    assert_ne!(refresh.state, PromptState::Running);
    refresh.input(b"b\r");
    assert_eq!(refresh.state, PromptState::Running);
    // Enter sent to a running command is not a new command start.
    refresh.input(b"\r");

    refresh.begin_request(3, Path::new("/tmp"));
    refresh.record_ack(3, Path::new("/tmp"), Some(rendered(2)));
    assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
    refresh.input(b"\r");
    assert_eq!(refresh.state, PromptState::Running);
}

#[test]
fn signals_take_pending_headers_and_refresh_the_last_generation() {
    let mut refresh = acknowledged(Path::new("/tmp"), 2);
    assert_eq!(refresh.signal(1), SignalAction::Ignore);
    assert_eq!(refresh.state, PromptState::Running);
    assert_eq!(refresh.signal(3), SignalAction::Ignore);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    assert_eq!(refresh.state, PromptState::Prompt);
    assert_eq!(refresh.signal(2), SignalAction::Refresh);
}

#[test]
fn signals_while_running_do_not_enable_refresh() {
    let cwd = Path::new("/tmp");
    let mut refresh = acknowledged(cwd, 2);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));

    refresh.input(b"\r");
    assert_eq!(refresh.state, PromptState::Running);
    assert_eq!(refresh.signal(2), SignalAction::Ignore);
    assert_eq!(refresh.state, PromptState::Running);
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Skipped
    );

    refresh.begin_request(3, cwd);
    refresh.record_ack(3, cwd, Some(rendered(2)));
    assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
    assert_eq!(refresh.state, PromptState::Prompt);
}

#[test]
fn a_same_height_re_request_stays_visible_for_in_place_refresh() {
    let cwd = Path::new("/tmp");
    let mut refresh = acknowledged(cwd, 2);
    refresh.set_shell_events(true);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.record_paint(&rendered(2));

    // bash + ble.sh re-requests its prompt while the first one is already drawn and does not
    // print another prompt signal. The ack reserves the same rows, so in-place refresh stays
    // safe and the async header can repaint while the user types.
    refresh.begin_request(3, cwd);
    refresh.record_ack(3, cwd, Some(rendered(2)));
    assert!(refresh.at_prompt());
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Painted(rendered(2))
    );
    assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
}

#[test]
fn a_taller_re_request_waits_for_the_prompt_signal() {
    let cwd = Path::new("/tmp");
    let mut refresh = acknowledged(cwd, 2);
    refresh.set_shell_events(true);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.record_paint(&rendered(2));

    refresh.begin_request(3, cwd);
    refresh.record_ack(3, cwd, Some(rendered(4)));
    assert!(!refresh.at_prompt());
    assert_eq!(
        refresh.refresh(|_| Some(rendered(4))),
        RefreshOutcome::Skipped
    );
    assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(4)));
    assert!(refresh.at_prompt());
}

#[test]
fn a_fallback_re_request_waits_for_the_prompt_signal() {
    let cwd = Path::new("/tmp");
    let mut refresh = acknowledged(cwd, 2);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.record_paint(&rendered(2));
    // Plain bash on the PS0 fallback does not report command submission, so the engine cannot
    // tell a re-request from a new prompt and must wait for the prompt signal.
    refresh.begin_request(3, cwd);
    refresh.record_ack(3, cwd, Some(rendered(2)));
    assert!(!refresh.at_prompt());
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Skipped
    );
    assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
    assert_eq!(refresh.state, PromptState::Prompt);
}

#[test]
fn a_re_request_while_typing_keeps_the_typing_phase() {
    let cwd = Path::new("/tmp");
    let mut refresh = acknowledged(cwd, 2);
    refresh.set_shell_events(true);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.record_paint(&rendered(2));
    refresh.input(b"abc");
    assert_eq!(refresh.state, PromptState::Typing);

    refresh.begin_request(3, cwd);
    refresh.record_ack(3, cwd, Some(rendered(2)));
    assert_eq!(refresh.state, PromptState::Typing);
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Painted(rendered(2))
    );
}

#[test]
fn a_new_prompt_signal_clears_typing() {
    let mut refresh = acknowledged(Path::new("/tmp"), 2);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.input(b"a");
    assert_eq!(refresh.state, PromptState::Typing);

    refresh.begin_request(3, Path::new("/tmp"));
    refresh.record_ack(3, Path::new("/tmp"), Some(rendered(2)));
    assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
    assert_eq!(refresh.state, PromptState::Prompt);
}

#[test]
fn refresh_repaints_only_at_the_prompt_with_the_same_row_count() {
    let cwd = Path::new("/tmp");
    let mut refresh = acknowledged(cwd, 2);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));

    let outcome = refresh.refresh(|path| {
        assert_eq!(path, cwd);
        Some(rendered(2))
    });
    assert_eq!(outcome, RefreshOutcome::Painted(rendered(2)));

    let outcome = refresh.refresh(|_| Some(rendered(3)));
    assert_eq!(
        outcome,
        RefreshOutcome::NeedsHandshake {
            current_rows: 2,
            rendered_rows: 3,
        }
    );

    refresh.input(b"\r");
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Skipped
    );
}

#[test]
fn rows_to_clear_accounts_for_a_height_change() {
    let mut refresh = PromptRefresh::new();
    refresh.record_paint(&rendered(4));
    assert_eq!(refresh.rows_to_clear(100, 4), 0);
    // A shorter header covers one row less than the old one did; remove that row.
    assert_eq!(refresh.rows_to_clear(100, 3), 1);
    refresh.record_paint(&rendered(3));
    // A taller header covers more rows than the old one did; remove nothing.
    assert_eq!(refresh.rows_to_clear(100, 4), 0);
}

#[test]
fn refresh_if_changed_skips_an_identical_header_and_paints_changes() {
    let cwd = Path::new("/tmp");
    let mut refresh = PromptRefresh::new();
    refresh.begin_request(2, cwd);
    refresh.record_ack(2, cwd, Some(rendered_with(2, 2)));
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered_with(2, 2)));
    refresh.record_paint(&rendered_with(2, 2));

    // Same header rows, content and geometry: the async/timer path does not write again.
    assert_eq!(
        refresh.refresh_if_changed(|_| Some(rendered_with(2, 2))),
        RefreshOutcome::Unchanged
    );
    // A shell redraw still paints unconditionally; the screen may have been cleared.
    assert_eq!(
        refresh.refresh(|_| Some(rendered_with(2, 2))),
        RefreshOutcome::Painted(rendered_with(2, 2))
    );
    // Changed header content at the same row count paints.
    assert_eq!(
        refresh.refresh_if_changed(|_| Some(rendered_with(2, 1))),
        RefreshOutcome::Painted(rendered_with(2, 1))
    );
    refresh.record_paint(&rendered_with(2, 1));
    // Same content at different geometry paints; reflow depends on the geometry.
    let mut resized = rendered_with(2, 1);
    resized.columns = 80;
    assert_eq!(
        refresh.refresh_if_changed(|_| Some(resized.clone())),
        RefreshOutcome::Painted(resized)
    );
}

#[test]
fn refresh_may_paint_fewer_rows_but_needs_a_handshake_to_grow() {
    let mut refresh = acknowledged(Path::new("/tmp"), 4);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(4)));

    assert_eq!(
        refresh.refresh(|_| Some(rendered(3))),
        RefreshOutcome::Painted(rendered(3))
    );
    // The ack still reserved four rows; growing back within that reservation needs no new
    // handshake.
    assert_eq!(
        refresh.refresh(|_| Some(rendered(4))),
        RefreshOutcome::Painted(rendered(4))
    );
    assert_eq!(
        refresh.refresh(|_| Some(rendered(5))),
        RefreshOutcome::NeedsHandshake {
            current_rows: 4,
            rendered_rows: 5,
        }
    );
}

#[test]
fn failed_acks_drop_cached_headers() {
    let mut refresh = acknowledged(Path::new("/tmp"), 2);
    refresh.ack_failed();
    assert_eq!(refresh.signal(2), SignalAction::Ignore);
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Skipped
    );
}

#[test]
fn the_previous_prompt_directory_advances_from_the_command_event() {
    let mut refresh = PromptRefresh::new();
    refresh.set_shell_events(true);
    assert_eq!(refresh.last_prompt_cwd(), None);
    refresh.begin_request(2, Path::new("/work"));
    refresh.record_ack(2, Path::new("/work"), Some(rendered(2)));
    assert_eq!(refresh.last_prompt_cwd(), None);

    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    // Enter alone no longer advances the directory for event-reporting shells.
    refresh.input(b"\r");
    assert_eq!(refresh.last_prompt_cwd(), None);
    refresh.record_command_submitted(2);
    assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/work")));
    // A stale command event must not advance the next prompt.
    refresh.record_command_submitted(2);
    refresh.begin_request(3, Path::new("/other"));
    refresh.record_ack(3, Path::new("/other"), Some(rendered(2)));
    assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/work")));
    refresh.record_command_submitted(2);
    assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/work")));
}

#[test]
fn a_re_request_or_redraw_before_the_command_event_leaves_the_previous_directory_alone() {
    let mut refresh = PromptRefresh::new();
    refresh.set_shell_events(true);
    refresh.begin_request(2, Path::new("/work"));
    refresh.record_ack(2, Path::new("/work"), Some(rendered(2)));
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    // bash + ble.sh re-requests its first prompt before any command; pwsh F12 does too.
    refresh.begin_request(3, Path::new("/work"));
    refresh.record_ack(3, Path::new("/work"), Some(rendered(2)));
    assert_eq!(refresh.last_prompt_cwd(), None);
    assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
    refresh.input(b"\r");
    assert_eq!(refresh.last_prompt_cwd(), None);
    refresh.record_command_submitted(3);
    assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/work")));
}

#[test]
fn ctrl_c_records_the_interrupted_prompt_directory() {
    let mut refresh = acknowledged(Path::new("/work"), 2);
    refresh.set_shell_events(true);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.input(b"abc");
    refresh.input(&[0x03]);
    assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/work")));
    assert_eq!(refresh.state, PromptState::Typing);
}

#[test]
fn a_failed_ack_records_the_fallback_prompt_directory_on_line_finish() {
    let mut refresh = PromptRefresh::new();
    refresh.begin_request(2, Path::new("/fallback"));
    refresh.ack_failed();
    assert_eq!(refresh.last_prompt_cwd(), None);
    // A redraw/re-request before the fallback line finishes must not advance it.
    refresh.begin_request(3, Path::new("/fallback"));
    assert_eq!(refresh.last_prompt_cwd(), None);
    // Plain-bash fallback: Enter has no signal, so the phase is still Running.
    refresh.input(b"\r");
    assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/fallback")));

    // Event-reporting shells record the fallback directory from the command event instead.
    let mut refresh = PromptRefresh::new();
    refresh.set_shell_events(true);
    refresh.begin_request(2, Path::new("/fallback"));
    refresh.ack_failed();
    refresh.input(b"\r");
    assert_eq!(refresh.last_prompt_cwd(), None);
    refresh.record_command_submitted(2);
    assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/fallback")));
}

#[test]
fn typeahead_enter_records_the_fallback_directory_and_stays_running() {
    let mut refresh = PromptRefresh::new();
    refresh.begin_request(2, Path::new("/typeahead"));
    refresh.record_ack(2, Path::new("/typeahead"), Some(rendered(2)));
    // Plain bash has no preexec event; Enter before the prompt signal records the directory
    // and submits the command. The signal still paints the reserved header, but the command
    // is already running, so results and timers must not paint over its output.
    refresh.input(b"\r");
    assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/typeahead")));
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    assert_eq!(refresh.state, PromptState::Running);
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Skipped
    );
}

#[test]
fn a_future_command_start_is_consumed_by_its_prompt_request() {
    let mut refresh = acknowledged(Path::new("/prev"), 2);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.record_paint(&rendered(2));
    // The PS0 fallback marker can overtake the next announce event; remember it by
    // generation, keep the new prompt out of the editable phase, and advance `same-dir` to that
    // prompt's directory.
    refresh.record_command_started(3);
    refresh.begin_request(3, Path::new("/next"));
    assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/next")));
    refresh.record_ack(3, Path::new("/next"), Some(rendered(2)));
    assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
    assert_eq!(refresh.state, PromptState::Running);
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Skipped
    );
}

#[test]
fn a_stale_command_start_is_ignored_by_the_next_prompt() {
    let cwd = Path::new("/work");
    let mut refresh = acknowledged(cwd, 2);
    refresh.set_shell_events(true);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.record_paint(&rendered(2));
    refresh.record_command_submitted(2);
    refresh.begin_request(3, cwd);
    refresh.record_ack(3, cwd, Some(rendered(2)));
    // A marker for the old generation that arrives after the new announce must not submit
    // the new prompt.
    refresh.record_command_started(2);
    assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
    assert_eq!(refresh.state, PromptState::Prompt);
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Painted(rendered(2))
    );
}

#[test]
fn enter_during_a_visible_re_request_keeps_the_next_signal_running() {
    let cwd = Path::new("/work");
    let mut refresh = acknowledged(cwd, 2);
    refresh.set_shell_events(true);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.record_paint(&rendered(2));
    refresh.begin_request(3, cwd);
    refresh.record_ack(3, cwd, Some(rendered(2)));
    assert!(refresh.at_prompt());
    refresh.input(b"x");
    assert_eq!(refresh.state, PromptState::Typing);
    refresh.input(b"\r");
    assert_eq!(refresh.state, PromptState::Running);
    assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
    assert_eq!(refresh.state, PromptState::Running);
    assert_eq!(
        refresh.refresh(|_| Some(rendered(3))),
        RefreshOutcome::Skipped
    );
}

#[test]
fn ctrl_c_blocks_in_place_refresh_until_the_next_prompt() {
    let cwd = Path::new("/work");
    let mut refresh = acknowledged(cwd, 2);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.record_paint(&rendered(2));
    refresh.input(b"abc");
    refresh.input(&[0x03]);
    assert_eq!(refresh.state, PromptState::Typing);
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Skipped
    );
    refresh.begin_request(3, cwd);
    refresh.record_ack(3, cwd, Some(rendered(2)));
    assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
    refresh.record_paint(&rendered(2));
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Painted(rendered(2))
    );
}

#[test]
fn a_command_event_leaves_the_editable_phase() {
    let cwd = Path::new("/work");
    let mut refresh = acknowledged(cwd, 2);
    refresh.set_shell_events(true);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.record_paint(&rendered(2));
    refresh.input(b"echo one");
    assert_eq!(refresh.state, PromptState::Typing);
    // Ctrl-O and custom accept bindings never send an Enter byte; the c event is the
    // authoritative submission signal.
    refresh.record_command_submitted(2);
    assert_eq!(refresh.state, PromptState::Running);
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Skipped
    );
}

#[test]
fn a_command_event_before_the_signal_paints_but_stays_running() {
    let cwd = Path::new("/work");
    let mut refresh = acknowledged(cwd, 2);
    refresh.set_shell_events(true);
    refresh.record_command_submitted(2);
    assert_eq!(refresh.state, PromptState::Running);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    assert_eq!(refresh.state, PromptState::Running);
    assert_eq!(
        refresh.refresh(|_| Some(rendered(2))),
        RefreshOutcome::Skipped
    );
}
