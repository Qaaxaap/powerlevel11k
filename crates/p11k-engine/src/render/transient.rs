//! Transient prompt content.
//!
//! A transient prompt is a single-line left prompt that replaces the full prompt after a
//! command is submitted. Until `prompt_char` is implemented, it is a fixed placeholder
//! character. The right side and the input-row segments are not part of it.

/// The fixed placeholder used while `prompt_char` is not implemented.
pub(crate) fn prompt() -> &'static str {
    "❯ "
}
