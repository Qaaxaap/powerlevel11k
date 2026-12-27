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

pub(crate) use header::{RenderedPrompt, marker_only_prompt, render_prompt};
pub(crate) use paint::{paint_header, remove_reflowed_rows, remove_reflowed_rows_for_refresh};
pub(crate) use transient::prompt as transient_prompt;
