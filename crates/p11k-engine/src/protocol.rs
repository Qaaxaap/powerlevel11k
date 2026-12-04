//! The prompt-ready signal shared with the shell.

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

impl Default for PromptSignal {
    fn default() -> Self {
        Self::new()
    }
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
}
