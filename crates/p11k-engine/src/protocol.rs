//! The prompt-ready signal shared with the shell.

use crate::escape::{BEL, ESC};

/// `ESC ] 1337 ; p11k ; p ; <generation> BEL`. The terminal ignores the unknown OSC; the engine
/// uses it to match a header to the prompt that requested it.
const PROMPT_SIGNAL_PREFIX: &[u8] = &[
    ESC, b']', b'1', b'3', b'3', b'7', b';', b'p', b'1', b'1', b'k', b';', b'p', b';',
];
const PROMPT_SIGNAL_END: u8 = BEL;
const MAX_GENERATION_DIGITS: usize = 20;

/// `ESC ] 1337 ; p11k ; c ; <generation> BEL`. The plain-bash PS0 fallback prints this just before a
/// command starts, because it has no preexec hook to write the `c` announce event and prompt
/// parameter expansion is disabled for user text. The engine uses it to leave the editable
/// prompt phase before command output; the marker is removed from the forwarded bytes.
const COMMAND_SIGNAL_PREFIX: &[u8] = &[
    ESC, b']', b'1', b'3', b'3', b'7', b';', b'p', b'1', b'1', b'k', b';', b'c', b';',
];
const SIGNAL_PREFIXES: [&[u8]; 2] = [PROMPT_SIGNAL_PREFIX, COMMAND_SIGNAL_PREFIX];
const SIGNAL_PREFIX_LEN: usize = PROMPT_SIGNAL_PREFIX.len();

/// The prompt shape returned to the shell after a render.
///
/// The wire format is one value per line: header rows, fold flag, whether `layout.input` exists,
/// input-row left, input-row right, right indent, generation, the transient prompt string and the
/// visible prompt text reported as `P;Prompt`, followed by the visible column width of the
/// input-row left prompt.
/// The fold flag tells the shell whether the current prompt folds when the command is submitted.
/// Input strings must not contain a line break.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PromptAck {
    pub(crate) header_rows: usize,
    pub(crate) fold: bool,
    pub(crate) input_row: bool,
    pub(crate) input_left: String,
    pub(crate) input_right: String,
    pub(crate) right_indent: u32,
    pub(crate) generation: u64,
    pub(crate) transient_prompt: String,
    pub(crate) prompt_text: String,
    pub(crate) input_left_columns: usize,
}

impl PromptAck {
    pub(crate) fn encode(&self) -> Result<String, String> {
        for (name, value) in [
            ("input-left", &self.input_left),
            ("input-right", &self.input_right),
            ("transient-prompt", &self.transient_prompt),
            ("prompt-text", &self.prompt_text),
        ] {
            if value.contains(['\n', '\r']) {
                return Err(format!("the prompt {name} contains a line break"));
            }
        }
        Ok(format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
            self.header_rows,
            u8::from(self.fold),
            u8::from(self.input_row),
            self.input_left,
            self.input_right,
            self.right_indent,
            self.generation,
            self.transient_prompt,
            self.prompt_text,
            self.input_left_columns
        ))
    }

    #[cfg(test)]
    pub(crate) fn decode(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        let header_rows = lines
            .next()
            .ok_or_else(|| "prompt ack is empty".to_owned())?
            .parse()
            .map_err(|_| "prompt ack has an invalid header row count".to_owned())?;
        let fold = match lines.next() {
            Some("0") => false,
            Some("1") => true,
            _ => return Err("prompt ack has an invalid fold flag".to_owned()),
        };
        let input_row = match lines.next() {
            Some("0") => false,
            Some("1") => true,
            _ => return Err("prompt ack has an invalid input-row flag".to_owned()),
        };
        let input_left = lines
            .next()
            .ok_or_else(|| "prompt ack has no input-left value".to_owned())?
            .to_owned();
        let input_right = lines
            .next()
            .ok_or_else(|| "prompt ack has no input-right value".to_owned())?
            .to_owned();
        let right_indent = lines
            .next()
            .ok_or_else(|| "prompt ack has no right-indent value".to_owned())?
            .parse()
            .map_err(|_| "prompt ack has an invalid right indent".to_owned())?;
        let generation = lines
            .next()
            .ok_or_else(|| "prompt ack has no generation value".to_owned())?
            .parse()
            .map_err(|_| "prompt ack has an invalid generation".to_owned())?;
        let transient_prompt = lines
            .next()
            .ok_or_else(|| "prompt ack has no transient-prompt value".to_owned())?
            .to_owned();
        let prompt_text = lines
            .next()
            .ok_or_else(|| "prompt ack has no prompt-text value".to_owned())?
            .to_owned();
        let input_left_columns = lines
            .next()
            .ok_or_else(|| "prompt ack has no input-left-columns value".to_owned())?
            .parse()
            .map_err(|_| "prompt ack has an invalid input-left-columns value".to_owned())?;
        if lines.next().is_some() {
            return Err("prompt ack has extra lines".to_owned());
        }
        Ok(Self {
            header_rows,
            fold,
            input_row,
            input_left,
            input_right,
            right_indent,
            generation,
            transient_prompt,
            prompt_text,
            input_left_columns,
        })
    }
}

/// One complete message from the shell on the announce FIFO.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Announcement {
    /// `h\t<generation>`: render the prompt shape and write an ack for this generation.
    Prompt(u64),
    /// `c\t<generation>`: the shell started executing a command from this prompt. Unlike an
    /// Enter read by the engine, this event is emitted by the shell's preexec hook, so typeahead,
    /// multi-line continuations and custom accept widgets cannot fabricate or lose it.
    CommandSubmitted(u64),
    /// `v\t<generation>`: the shell updated the prompt-editing state for this generation. The
    /// engine reads the edit-state snapshot and repaints the header without a new ack.
    Editing(u64),
    /// `e\t<0|1>`: this shell reports command lifecycle events (and therefore prefexec-based
    /// command submission) or not. Bash has no preexec hook without a line editor such as ble.sh.
    ShellEvents(bool),
}

/// Counts complete announce lines from the shell. Unknown lines are ignored so a newer shell can
/// add messages without breaking an older engine.
pub(crate) struct Announcements {
    pending: Vec<u8>,
    events: Vec<Announcement>,
}

impl Announcements {
    pub(crate) fn new() -> Self {
        Self {
            pending: Vec::new(),
            events: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self, input: &[u8]) {
        for &byte in input {
            if byte == b'\n' {
                if let Some(rest) = self.pending.strip_prefix(b"h\t")
                    && let Some(generation) = parse_generation(rest)
                {
                    self.events.push(Announcement::Prompt(generation));
                } else if let Some(rest) = self.pending.strip_prefix(b"c\t")
                    && let Some(generation) = parse_generation(rest)
                {
                    self.events.push(Announcement::CommandSubmitted(generation));
                } else if let Some(rest) = self.pending.strip_prefix(b"v\t")
                    && let Some(generation) = parse_generation(rest)
                {
                    self.events.push(Announcement::Editing(generation));
                } else if self.pending == b"e\t1" {
                    self.events.push(Announcement::ShellEvents(true));
                } else if self.pending == b"e\t0" {
                    self.events.push(Announcement::ShellEvents(false));
                }
                self.pending.clear();
            } else if byte != b'\r' && self.pending.len() < 32 {
                self.pending.push(byte);
            }
        }
    }

    pub(crate) fn take_events(&mut self) -> Vec<Announcement> {
        std::mem::take(&mut self.events)
    }
}

fn parse_generation(rest: &[u8]) -> Option<u64> {
    std::str::from_utf8(rest).ok()?.parse().ok()
}

impl Default for Announcements {
    fn default() -> Self {
        Self::new()
    }
}

/// Streams pty output while removing prompt-ready signals and reporting their generations.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PromptPiece {
    Bytes(Vec<u8>),
    Signal(u64),
    /// The plain-bash PS0 fallback reports that a command for this generation has started.
    CommandStart(u64),
}

pub struct PromptSignal {
    pending: Vec<u8>,
}

impl PromptSignal {
    pub fn new() -> Self {
        Self {
            pending: Vec::new(),
        }
    }

    /// Split one pty read into forwarded bytes and prompt-ready signals, preserving their order.
    /// A signal split across reads is held until it is complete.
    pub(crate) fn push(&mut self, input: &[u8]) -> Vec<PromptPiece> {
        let mut pieces = Vec::new();
        let mut out = Vec::with_capacity(input.len());
        for &byte in input {
            if self.pending.is_empty() {
                if byte == ESC {
                    self.pending.push(byte);
                } else {
                    out.push(byte);
                }
                continue;
            }
            let valid = if self.pending.len() < SIGNAL_PREFIX_LEN {
                SIGNAL_PREFIXES
                    .iter()
                    .any(|prefix| prefix.get(self.pending.len()) == Some(&byte))
            } else if self.pending.len() == SIGNAL_PREFIX_LEN {
                byte.is_ascii_digit()
            } else {
                byte.is_ascii_digit() || byte == PROMPT_SIGNAL_END
            };
            if valid {
                self.pending.push(byte);
                if byte == PROMPT_SIGNAL_END {
                    let command = self.pending.starts_with(COMMAND_SIGNAL_PREFIX);
                    let digits = &self.pending[SIGNAL_PREFIX_LEN..self.pending.len() - 1];
                    if let Ok(text) = std::str::from_utf8(digits)
                        && let Ok(generation) = text.parse::<u64>()
                    {
                        if !out.is_empty() {
                            pieces.push(PromptPiece::Bytes(std::mem::take(&mut out)));
                        }
                        if command {
                            pieces.push(PromptPiece::CommandStart(generation));
                        } else {
                            pieces.push(PromptPiece::Signal(generation));
                        }
                        self.pending.clear();
                        continue;
                    }
                    out.extend_from_slice(&self.pending);
                    self.pending.clear();
                } else if self.pending.len() > SIGNAL_PREFIX_LEN + MAX_GENERATION_DIGITS {
                    out.extend_from_slice(&self.pending);
                    self.pending.clear();
                }
            } else {
                out.extend_from_slice(&self.pending);
                self.pending.clear();
                if byte == ESC {
                    self.pending.push(byte);
                } else {
                    out.push(byte);
                }
            }
        }
        if !out.is_empty() {
            pieces.push(PromptPiece::Bytes(out));
        }
        pieces
    }
}

impl Default for PromptSignal {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(generation: u64) -> Vec<u8> {
        let mut out = PROMPT_SIGNAL_PREFIX.to_vec();
        out.extend_from_slice(generation.to_string().as_bytes());
        out.push(PROMPT_SIGNAL_END);
        out
    }

    #[test]
    fn forwards_bytes_around_the_signal() {
        let mut scanner = PromptSignal::new();
        let mut input = b"a".to_vec();
        input.extend(signal(7));
        input.push(b'b');
        assert_eq!(
            scanner.push(&input),
            vec![
                PromptPiece::Bytes(b"a".to_vec()),
                PromptPiece::Signal(7),
                PromptPiece::Bytes(b"b".to_vec()),
            ]
        );
    }

    fn command_signal(generation: u64) -> Vec<u8> {
        let mut out = COMMAND_SIGNAL_PREFIX.to_vec();
        out.extend_from_slice(generation.to_string().as_bytes());
        out.push(PROMPT_SIGNAL_END);
        out
    }

    #[test]
    fn a_command_start_signal_is_reported_and_removed() {
        let mut scanner = PromptSignal::new();
        let mut input = b"a".to_vec();
        input.extend(command_signal(7));
        input.push(b'b');
        assert_eq!(
            scanner.push(&input),
            vec![
                PromptPiece::Bytes(b"a".to_vec()),
                PromptPiece::CommandStart(7),
                PromptPiece::Bytes(b"b".to_vec()),
            ]
        );
    }

    #[test]
    fn handles_a_split_signal() {
        let mut scanner = PromptSignal::new();
        let signal = signal(7);
        assert!(scanner.push(&signal[..4]).is_empty());
        let mut rest = signal[4..].to_vec();
        rest.push(b'b');
        assert_eq!(
            scanner.push(&rest),
            vec![PromptPiece::Signal(7), PromptPiece::Bytes(b"b".to_vec())]
        );
    }

    #[test]
    fn counts_repeated_signals() {
        let mut scanner = PromptSignal::new();
        let mut input = signal(2);
        input.push(b'x');
        input.extend(signal(3));
        assert_eq!(
            scanner.push(&input),
            vec![
                PromptPiece::Signal(2),
                PromptPiece::Bytes(b"x".to_vec()),
                PromptPiece::Signal(3),
            ]
        );
    }

    #[test]
    fn forwards_a_malformed_candidate() {
        let mut scanner = PromptSignal::new();
        let mut malformed = PROMPT_SIGNAL_PREFIX.to_vec();
        malformed.extend_from_slice(b"x");
        malformed.push(PROMPT_SIGNAL_END);
        assert_eq!(
            scanner.push(&malformed),
            vec![PromptPiece::Bytes(malformed)]
        );
    }

    #[test]
    fn prompt_ack_round_trips() {
        let ack = PromptAck {
            header_rows: 3,
            fold: false,
            input_row: true,
            input_left: "❯ ".to_owned(),
            input_right: "git ".to_owned(),
            right_indent: 1,
            generation: 42,
            transient_prompt: "❯ ".to_owned(),
            prompt_text: "IN>".to_owned(),
            input_left_columns: 2,
        };
        let encoded = ack.encode().expect("ack encodes");
        assert_eq!(encoded, "3\n0\n1\n❯ \ngit \n1\n42\n❯ \nIN>\n2\n");
        assert_eq!(PromptAck::decode(&encoded).expect("ack decodes"), ack);
    }

    #[test]
    fn prompt_ack_rejects_line_breaks_and_bad_fields() {
        let ack = PromptAck {
            header_rows: 1,
            fold: false,
            input_row: true,
            input_left: "a\nb".to_owned(),
            input_right: String::new(),
            right_indent: 0,
            generation: 1,
            transient_prompt: "❯ ".to_owned(),
            prompt_text: String::new(),
            input_left_columns: 0,
        };
        assert!(ack.encode().is_err());
        assert!(PromptAck::decode("1\n0\n1\n\n\n0\n").is_err());
        assert!(PromptAck::decode("1\n2\n1\n\n\n0\n1\n\n").is_err());
        assert!(PromptAck::decode("1\n0\n1\n\n\n0\n1\nextra\n\n\n").is_err());
        assert!(PromptAck::decode("1\n0\n1\n\n\n0\nx\n\n").is_err());
        assert!(
            PromptAck::decode("1\n0\n1\n\n\n0\n1\n\n").is_err(),
            "the prompt-text line is required"
        );
    }

    #[test]
    fn prompt_ack_round_trips_empty_input_strings() {
        let ack = PromptAck {
            header_rows: 2,
            fold: false,
            input_row: false,
            input_left: String::new(),
            input_right: String::new(),
            right_indent: 0,
            generation: 5,
            transient_prompt: String::new(),
            prompt_text: String::new(),
            input_left_columns: 0,
        };
        let encoded = ack.encode().expect("ack encodes");
        assert_eq!(encoded, "2\n0\n0\n\n\n0\n5\n\n\n0\n");
        assert_eq!(PromptAck::decode(&encoded).expect("ack decodes"), ack);
    }

    #[test]
    fn prompt_requests_are_line_delimited_and_unknown_lines_are_ignored() {
        use super::Announcement;
        let mut events = Announcements::new();
        events.push(b"h\t7\nno");
        assert_eq!(events.take_events(), vec![Announcement::Prompt(7)]);
        events.push(b"ise\n");
        assert!(events.take_events().is_empty());
        events.push(b"h\r\nh\t8\n");
        assert_eq!(events.take_events(), vec![Announcement::Prompt(8)]);
        events.push(b"h\t9");
        assert!(events.take_events().is_empty());
        events.push(b"\n");
        assert_eq!(events.take_events(), vec![Announcement::Prompt(9)]);
        events.push(b"c\t10\ne\t1\nh\t11\ne\tx\nc\ty\n");
        assert_eq!(
            events.take_events(),
            vec![
                Announcement::CommandSubmitted(10),
                Announcement::ShellEvents(true),
                Announcement::Prompt(11),
            ]
        );
        events.push(b"v\t12\nv\tx\n");
        assert_eq!(events.take_events(), vec![Announcement::Editing(12)]);
        assert!(events.take_events().is_empty());
    }
}
