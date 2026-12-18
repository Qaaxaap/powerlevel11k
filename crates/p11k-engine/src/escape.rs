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
pub(crate) const PROMPT_START: &str = "\x1b]133;A;redraw=0\x07";

/// OSC 133;C marks the start of command output. Terminals that track shell integration stop looking
/// for a prompt at this row: while the command runs or its output is on screen, the row above is
/// history and is reflowed normally on resize, not treated as a live prompt.
pub(crate) const OUTPUT_START: &str = "\x1b]133;C\x07";
