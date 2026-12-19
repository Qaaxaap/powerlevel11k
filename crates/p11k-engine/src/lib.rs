//! p11k engine.

mod app;
mod async_runtime;
mod cli;
pub mod config;
mod escape;
mod i18n;
pub mod icons;
mod logging;
mod paths;
mod pipe;
mod protocol;
mod pty;
mod refresh;
pub mod render;
pub mod segments;
mod session;
pub mod shell;
mod terminal;

pub use app::{run, run_main};
