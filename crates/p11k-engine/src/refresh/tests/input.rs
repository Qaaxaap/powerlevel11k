use super::*;

#[test]
fn terminal_replies_are_not_user_typing() {
    let mut refresh = acknowledged(Path::new("/tmp"), 2);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));

    for reply in [
        csi("24;1R"),
        csi("1;1R"),
        csi("?1;2c"),
        csi(">0;2c"),
        csi("I"),
        csi("O"),
        csi("?1u"),
        osc("11;rgb:0000/0000/0000"),
    ] {
        refresh.input(&reply);
        assert_eq!(refresh.state, PromptState::Prompt, "reply {reply:?}");
    }

    let split = csi("24;1R");
    refresh.input(&split[..3]);
    refresh.input(&split[3..]);
    assert_eq!(refresh.state, PromptState::Prompt);

    let mut batch = csi("24;1R");
    batch.extend(csi("?1;2c"));
    refresh.input(&batch);
    assert_eq!(refresh.state, PromptState::Prompt);

    refresh.input(&csi("A"));
    assert_eq!(refresh.state, PromptState::Typing);
}

#[test]
fn bracketed_paste_newlines_are_text_not_enter() {
    let mut refresh = acknowledged(Path::new("/tmp"), 2);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));

    let start = csi("200~");
    refresh.input(&start[..2]);
    assert_eq!(refresh.state, PromptState::Prompt);
    refresh.input(&start[2..]);
    assert_eq!(refresh.state, PromptState::Typing);

    refresh.input(b"line1\nline2");
    assert_eq!(refresh.state, PromptState::Typing);

    let end = csi("201~");
    refresh.input(&end[..3]);
    assert_eq!(refresh.state, PromptState::Typing);
    refresh.input(&end[3..]);
    assert_eq!(refresh.state, PromptState::Typing);

    refresh.input(b"\r");
    assert_eq!(refresh.state, PromptState::Running);
}

#[test]
fn esc_then_ctrl_c_is_an_interrupt() {
    let mut refresh = acknowledged(Path::new("/work"), 2);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.input(&[ESC]);
    refresh.input(&[0x03]);
    assert_eq!(refresh.last_prompt_cwd(), Some(Path::new("/work")));
    assert_eq!(refresh.state, PromptState::Typing);
}

#[test]
fn control_after_escape_aborts_to_enter() {
    let mut refresh = acknowledged(Path::new("/tmp"), 2);
    assert_eq!(refresh.signal(2), SignalAction::Paint(rendered(2)));
    refresh.input(b"a");
    refresh.input(&[ESC]);
    assert_eq!(refresh.state, PromptState::Typing);
    refresh.input(b"\r");
    assert_eq!(refresh.state, PromptState::Running);

    refresh.begin_request(3, Path::new("/tmp"));
    refresh.record_ack(3, Path::new("/tmp"), Some(rendered(2)));
    assert_eq!(refresh.signal(3), SignalAction::Paint(rendered(2)));
    refresh.input(&[ESC, b'[', b'1', b'\r']);
    assert_eq!(refresh.state, PromptState::Running);

    refresh.begin_request(4, Path::new("/tmp"));
    refresh.record_ack(4, Path::new("/tmp"), Some(rendered(2)));
    assert_eq!(refresh.signal(4), SignalAction::Paint(rendered(2)));
    refresh.input(&[ESC, b']', b'x', b'\r']);
    assert_eq!(refresh.state, PromptState::Running);
}
