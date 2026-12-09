//! Rendering the prompt: header rows and input-line pieces.

mod paint;
mod text;

pub use paint::paint;
pub(crate) use text::text_line;
