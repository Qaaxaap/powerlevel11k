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
pub(crate) use paint::{delete_reflowed_rows, delete_reflowed_rows_from_top, paint_header};
pub(crate) use transient::prompt as transient_prompt;
