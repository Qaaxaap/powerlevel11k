//! p11k engine.

mod app;
mod cli;
pub mod config;
mod i18n;
pub mod icons;
mod logging;
mod protocol;
mod pty;
pub mod render;
pub mod segments;
mod session;
pub mod shell;
mod terminal;

pub use app::{run, run_main};
