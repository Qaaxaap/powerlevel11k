//! Per-user paths shared by the engine.

use std::path::PathBuf;

/// The state directory: `$XDG_STATE_HOME` when set and absolute (on every platform, so tests and
/// users can redirect it), otherwise `dirs::state_dir()` on Linux and
/// `~/Library/Application Support` on macOS.
///
/// `dirs::state_dir()` is `None` on macOS, where the platform convention for application data is
/// `~/Library/Application Support`. The engine still honors `XDG_STATE_HOME` there so the same
/// environment override works on both platforms.
pub(crate) fn state_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        if let Some(xdg) = std::env::var_os("XDG_STATE_HOME") {
            let path = PathBuf::from(xdg);
            if path.is_absolute() {
                return Some(path);
            }
        }
        dirs::data_dir().or_else(|| dirs::home_dir().map(|home| home.join(".local").join("state")))
    }
    #[cfg(not(target_os = "macos"))]
    {
        dirs::state_dir()
    }
}
