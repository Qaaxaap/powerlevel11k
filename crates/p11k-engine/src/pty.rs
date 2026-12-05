//! Real-terminal setup and terminal size.

use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};
use termini::{StringCapability, TermInfo};

use crate::i18n;
use crate::shell::{Selection, Shell};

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

/// zsh consults terminfo when it redraws the prompt. A terminal without a usable entry or
/// cursor-addressing capability may paint the prompt in the wrong place. The shell still starts;
/// this is a warning, not a reason to exit.
///
/// bash is exempt: readline does not need terminfo.
pub(crate) fn warn_on_degraded_terminal(selection: &Selection) {
    if matches!(
        selection,
        Selection::Supported {
            shell: Shell::Bash,
            ..
        }
    ) {
        return;
    }
    let term = std::env::var("TERM").ok();
    let usable = term.as_deref().is_some_and(terminal_is_usable);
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

fn terminal_is_usable(term: &str) -> bool {
    if term.is_empty() || term.eq_ignore_ascii_case("dumb") {
        return false;
    }
    TermInfo::from_name(term).is_ok_and(|info| {
        info.raw_string_cap(StringCapability::CursorAddress)
            .is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dumb_is_not_usable() {
        assert!(!terminal_is_usable("dumb"));
    }

    #[test]
    fn a_missing_entry_is_not_usable() {
        assert!(!terminal_is_usable("p11k-no-such-terminal"));
    }
}
