//! Real-terminal setup and terminal size.

use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};

pub(crate) struct RawMode {
    stdin: std::io::Stdin,
    orig: Termios,
}

impl RawMode {
    pub(crate) fn enter(stdin: std::io::Stdin) -> std::io::Result<Self> {
        let orig = tcgetattr(&stdin)?;
        let mut raw = orig.clone();
        raw.make_raw();
        tcsetattr(&stdin, OptionalActions::Now, &raw)?;
        Ok(Self { stdin, orig })
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = tcsetattr(&self.stdin, OptionalActions::Now, &self.orig);
    }
}

pub(crate) fn tty_size() -> Option<(u16, u16)> {
    let size = tcgetwinsize(std::io::stdout()).ok()?;
    (size.ws_col > 0 && size.ws_row > 0).then_some((size.ws_row, size.ws_col))
}
