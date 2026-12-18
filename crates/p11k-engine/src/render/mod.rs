//! Rendering the prompt: header rows and input-line pieces.

mod ansi;
mod geometry;
mod header;
mod item;
mod paint;
mod presentation;
mod prompt;
mod row;
mod template;
mod transient;
mod width;

pub(crate) use header::{RenderedPrompt, render_prompt};
pub(crate) use paint::{paint_header, remove_reflowed_rows, write_output_start};
pub(crate) use transient::prompt as transient_prompt;
