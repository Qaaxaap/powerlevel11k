//! Terminal escape constants shared by the renderer and the prompt encoder.

pub(crate) const ESC: u8 = 0x1b;
pub(crate) const BEL: u8 = 0x07;
pub(crate) const CSI: &str = "\x1b[";
pub(crate) const SAVE_CURSOR: &str = "\x1b7";
pub(crate) const RESTORE_CURSOR: &str = "\x1b8";
pub(crate) const ERASE_LINE: &str = "\x1b[2K";
pub(crate) const RESET_SGR: &str = "\x1b[0m";
