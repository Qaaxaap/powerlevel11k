//! The prompt-ready signal and the static header.
//!
//! The zsh template prints a blank row, the prompt, then the zero-width signal. The engine
//! strips the signal from the byte stream and paints the header over the blank row.

use std::io::Write;
use std::path::Path;

use unicode_width::UnicodeWidthChar;

/// `ESC ] 1337 ; p11k ; p BEL`. The terminal ignores the unknown OSC; the engine uses it.
pub const PROMPT_SIGNAL: &[u8] = b"\x1b]1337;p11k;p\x07";

/// Streams pty output while removing [`PROMPT_SIGNAL`] and counting its occurrences.
pub struct PromptSignal {
    pending: Vec<u8>,
    signals: usize,
}

impl PromptSignal {
    pub fn new() -> Self {
        Self {
            pending: Vec::new(),
            signals: 0,
        }
    }

    /// Returns the bytes that should reach the terminal. A signal split across reads is held
    /// until it is complete.
    pub fn push(&mut self, input: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(input.len());
        for &byte in input {
            if byte == PROMPT_SIGNAL[self.pending.len()] {
                self.pending.push(byte);
                if self.pending.len() == PROMPT_SIGNAL.len() {
                    self.pending.clear();
                    self.signals += 1;
                }
            } else {
                out.extend_from_slice(&self.pending);
                self.pending.clear();
                if byte == PROMPT_SIGNAL[0] {
                    self.pending.push(byte);
                } else {
                    out.push(byte);
                }
            }
        }
        out
    }

    /// Number of complete signals seen since the last call.
    pub fn take_signals(&mut self) -> usize {
        std::mem::take(&mut self.signals)
    }
}

/// Paint one cwd row above the cursor, then restore the cursor to the prompt.
pub fn paint(stdout: &mut impl Write, cwd: &Path, cols: u16) -> std::io::Result<()> {
    let text = cwd.to_string_lossy().replace(['\n', '\r', '\x1b'], "?");
    let text = truncate(&text, cols.saturating_sub(1) as usize);
    write!(stdout, "\x1b7\x1b[1A\x1b[2K{text}\x1b8")
}

fn truncate(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut width = 0;
    for ch in text.chars() {
        let cell = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + cell > max {
            break;
        }
        out.push(ch);
        width += cell;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwards_bytes_around_the_signal() {
        let mut scanner = PromptSignal::new();
        let out = scanner.push(b"a\x1b]1337;p11k;p\x07b");
        assert_eq!(out, b"ab");
        assert_eq!(scanner.take_signals(), 1);
    }

    #[test]
    fn handles_a_split_signal() {
        let mut scanner = PromptSignal::new();
        assert!(scanner.push(b"\x1b]13").is_empty());
        assert_eq!(scanner.push(b"37;p11k;p\x07b"), b"b");
        assert_eq!(scanner.take_signals(), 1);
    }

    #[test]
    fn counts_repeated_signals() {
        let mut scanner = PromptSignal::new();
        let out = scanner.push(b"\x1b]1337;p11k;p\x07x\x1b]1337;p11k;p\x07");
        assert_eq!(out, b"x");
        assert_eq!(scanner.take_signals(), 2);
    }

    #[test]
    fn truncates_to_the_terminal_width() {
        assert_eq!(truncate("abcdef", 3), "abc");
        assert_eq!(truncate("a界b", 3), "a界");
        assert_eq!(truncate("abc", 0), "");
    }
}
