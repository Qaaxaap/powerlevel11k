//! Real-terminal setup and terminal size.

use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};

use crate::i18n;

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

/// zsh consults terminfo when it redraws the prompt. An empty or `dumb` terminal has no usable
/// entry, so the prompt may be painted in the wrong place. The shell still starts; this is a
/// warning, not a reason to exit.
///
/// bash will be exempt once it is supported: readline does not need terminfo.
pub(crate) fn warn_on_degraded_terminal() {
    let term = std::env::var("TERM").ok();
    let usable = term
        .as_deref()
        .is_some_and(|value| !value.is_empty() && !value.eq_ignore_ascii_case("dumb"));
    if !usable {
        let name = term
            .as_deref()
            .filter(|value| !value.is_empty())
            .unwrap_or("unset");
        eprintln!(
            "p11k: {}",
            i18n::t_args("engine-terminal-degraded", &[("term", name)])
        );
    }
}
