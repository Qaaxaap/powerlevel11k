//! Terminal escape constants shared by the renderer and the prompt encoder.

pub(crate) const ESC: u8 = 0x1b;
pub(crate) const BEL: u8 = 0x07;
pub(crate) const CSI: &str = "\x1b[";
pub(crate) const SAVE_CURSOR: &str = "\x1b7";
pub(crate) const RESTORE_CURSOR: &str = "\x1b8";
pub(crate) const ERASE_LINE: &str = "\x1b[2K";
pub(crate) const RESET_SGR: &str = "\x1b[0m";

/// OSC 133;A starts the shell prompt. The `redraw=0` parameter tells terminals that implement the
/// shell-redraw protocol (kitty, Ghostty, ...) not to clear the prompt on resize: the engine and
/// the shell repaint it themselves, so the terminal should reflow it like ordinary history.
/// `paint_header` writes it on the first header row on every paint, because a pwsh F12 redraw or a
/// Ctrl-L refresh can move or erase the previous row. Terminals without the extension ignore the
/// parameter.
const PROMPT_START_133: &str = "\x1b]133;A;redraw=0\x07";

/// VS Code/VSCodium's own prompt-start marker. OS 633 is a parallel protocol with the same
/// lifecycle as FinalTerm's 133 plus extra command-line and property sequences; it is selected
/// when the terminal is a VS Code family terminal.
const PROMPT_START_633: &str = "\x1b]633;A\x07";

/// Which shell-integration marker protocol the current terminal understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarkerProtocol {
    FinalTerm,
    VsCode,
}

impl MarkerProtocol {
    /// Resolve the protocol from the environment. `P11K_OSC` is an explicit override used for
    /// tests and for a user who has to force one protocol. Otherwise an explicit `TERM_PROGRAM`
    /// wins: `vscode`/`vscodium` select 633, any other terminal selects 133 even when VS Code
    /// variables leaked into it. Only when `TERM_PROGRAM` is absent do VS Code's own variables
    /// select 633.
    pub(crate) fn detect() -> Self {
        let explicit = std::env::var("P11K_OSC").ok();
        let term = std::env::var("TERM_PROGRAM").ok();
        let vscode_env = [
            "VSCODE_PID",
            "VSCODE_IPC_HOOK_CLI",
            "VSCODE_CWD",
            "VSCODE_GIT_IPC_HANDLE",
        ]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
        Self::from_context(explicit.as_deref(), term.as_deref(), vscode_env)
    }

    fn from_context(explicit: Option<&str>, term_program: Option<&str>, vscode_env: bool) -> Self {
        match explicit {
            Some("633") => return Self::VsCode,
            Some("133") => return Self::FinalTerm,
            _ => {}
        }
        match term_program {
            Some("vscode" | "vscodium") => Self::VsCode,
            Some(_) => Self::FinalTerm,
            None => {
                if vscode_env {
                    Self::VsCode
                } else {
                    Self::FinalTerm
                }
            }
        }
    }

    pub(crate) fn prompt_start(self) -> &'static str {
        match self {
            Self::FinalTerm => PROMPT_START_133,
            Self::VsCode => PROMPT_START_633,
        }
    }

    pub(crate) fn env_value(self) -> &'static str {
        match self {
            Self::FinalTerm => "133",
            Self::VsCode => "633",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MarkerProtocol;

    #[test]
    fn the_marker_protocol_prefers_an_explicit_override_then_vscode() {
        assert_eq!(
            MarkerProtocol::from_context(Some("633"), None, false),
            MarkerProtocol::VsCode
        );
        assert_eq!(
            MarkerProtocol::from_context(Some("133"), Some("vscode"), true),
            MarkerProtocol::FinalTerm
        );
        assert_eq!(
            MarkerProtocol::from_context(None, Some("vscode"), false),
            MarkerProtocol::VsCode
        );
        assert_eq!(
            MarkerProtocol::from_context(None, Some("vscodium"), false),
            MarkerProtocol::VsCode
        );
        assert_eq!(
            MarkerProtocol::from_context(None, None, true),
            MarkerProtocol::VsCode
        );
        assert_eq!(
            MarkerProtocol::from_context(None, Some("kitty"), false),
            MarkerProtocol::FinalTerm
        );
        // An explicit non-VS Code TERM_PROGRAM wins over inherited VS Code variables, e.g. a
        // kitty window launched from a VS Code terminal.
        assert_eq!(
            MarkerProtocol::from_context(None, Some("kitty"), true),
            MarkerProtocol::FinalTerm
        );
        assert_eq!(
            MarkerProtocol::from_context(None, Some(""), true),
            MarkerProtocol::FinalTerm
        );
    }
}
