//! p11k engine.

mod app;
mod async_runtime;
mod cli;
pub mod config;
pub mod env;
mod escape;
pub mod i18n;
pub mod icons;
mod logging;
mod paths;
mod pipe;
pub mod prompt_state;
mod protocol;
mod pty;
mod refresh;
pub mod render;
pub mod segments;
mod session;
pub mod shell;
mod terminal;
mod terminal_state;

pub use app::{run, run_main};
