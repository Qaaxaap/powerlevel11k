//! Rendering the prompt: header rows and input-line pieces.

mod ansi;
mod escape;
mod geometry;
mod header;
mod item;
mod paint;
mod presentation;
mod prompt;
mod row;
mod template;
mod width;

pub(crate) use header::{RenderedPrompt, render_prompt};
pub(crate) use paint::paint_header;
