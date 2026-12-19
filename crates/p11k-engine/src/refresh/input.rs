//! Input classification for prompt lifecycle tracking.

use crate::escape::{BEL, ESC};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InputEffect {
    None,
    Typing,
    Enter,
    Interrupt,
}

enum InputMode {
    Ground,
    Escape,
    Csi(Vec<u8>),
    Osc { escaped: bool },
    Paste { matched: u8 },
}

pub(super) struct InputTracker {
    mode: InputMode,
}

impl InputTracker {
    pub(super) fn new() -> Self {
        Self {
            mode: InputMode::Ground,
        }
    }

    /// Classify one input byte. The parser spans reads, so split replies and split bracketed
    /// paste markers are not mistaken for typing. Bracketed paste content stays inside the paste
    /// even when it contains a newline.
    pub(super) fn feed(&mut self, byte: u8) -> InputEffect {
        match &mut self.mode {
            InputMode::Ground => {
                if byte == ESC {
                    self.mode = InputMode::Escape;
                    InputEffect::None
                } else if byte == b'\r' || byte == b'\n' {
                    InputEffect::Enter
                } else if byte == 0x03 {
                    InputEffect::Interrupt
                } else {
                    InputEffect::Typing
                }
            }
            InputMode::Escape => match byte {
                b'[' => {
                    self.mode = InputMode::Csi(Vec::new());
                    InputEffect::None
                }
                b']' => {
                    self.mode = InputMode::Osc { escaped: false };
                    InputEffect::None
                }
                ESC => InputEffect::Typing,
                b'\r' | b'\n' => {
                    self.mode = InputMode::Ground;
                    InputEffect::Enter
                }
                0x03 => {
                    self.mode = InputMode::Ground;
                    InputEffect::Interrupt
                }
                _ => {
                    self.mode = InputMode::Ground;
                    InputEffect::Typing
                }
            },
            InputMode::Csi(params) => {
                if byte == ESC || byte < 0x20 || byte == 0x7f {
                    self.mode = InputMode::Ground;
                    return if byte == 0x03 {
                        InputEffect::Interrupt
                    } else if byte == b'\r' || byte == b'\n' {
                        InputEffect::Enter
                    } else {
                        InputEffect::Typing
                    };
                }
                if (0x40..=0x7e).contains(&byte) {
                    let params = std::mem::take(params);
                    self.mode = InputMode::Ground;
                    if byte == b'~' && params == b"200" {
                        self.mode = InputMode::Paste { matched: 0 };
                        InputEffect::Typing
                    } else if (byte == b'~' && params == b"201") || csi_is_reply(&params, byte) {
                        InputEffect::None
                    } else {
                        InputEffect::Typing
                    }
                } else if params.len() < 32 {
                    params.push(byte);
                    InputEffect::None
                } else {
                    self.mode = InputMode::Ground;
                    InputEffect::Typing
                }
            }
            InputMode::Osc { escaped } => {
                let done = byte == BEL || (*escaped && byte == b'\\');
                if done {
                    self.mode = InputMode::Ground;
                    InputEffect::None
                } else if byte == b'\r' || byte == b'\n' {
                    self.mode = InputMode::Ground;
                    InputEffect::Enter
                } else if *escaped || byte < 0x20 || byte == 0x7f {
                    if byte == ESC {
                        *escaped = true;
                        InputEffect::None
                    } else {
                        self.mode = InputMode::Ground;
                        InputEffect::Typing
                    }
                } else {
                    *escaped = byte == ESC;
                    InputEffect::None
                }
            }
            InputMode::Paste { matched } => {
                if *matched == 0 {
                    if byte == ESC {
                        *matched = 1;
                        InputEffect::None
                    } else {
                        InputEffect::Typing
                    }
                } else if *matched == 1 {
                    if byte == b'[' {
                        *matched = 2;
                        InputEffect::None
                    } else {
                        *matched = if byte == ESC { 1 } else { 0 };
                        InputEffect::Typing
                    }
                } else {
                    let expected = b"201~"[usize::from(*matched - 2)];
                    if byte == expected {
                        *matched += 1;
                        if *matched == 6 {
                            self.mode = InputMode::Ground;
                        }
                        InputEffect::None
                    } else {
                        *matched = if byte == ESC { 1 } else { 0 };
                        InputEffect::Typing
                    }
                }
            }
        }
    }
}

fn csi_is_reply(params: &[u8], final_byte: u8) -> bool {
    match final_byte {
        b'R' => params
            .iter()
            .all(|byte| byte.is_ascii_digit() || *byte == b';'),
        b'c' => {
            let params = params
                .strip_prefix(b">")
                .or_else(|| params.strip_prefix(b"?"))
                .unwrap_or(params);
            params
                .iter()
                .all(|byte| byte.is_ascii_digit() || *byte == b';')
        }
        b'I' | b'O' => params.is_empty(),
        b'u' => {
            params.first() == Some(&b'?')
                && params[1..]
                    .iter()
                    .all(|byte| byte.is_ascii_digit() || *byte == b';' || *byte == b'?')
        }
        _ => false,
    }
}
