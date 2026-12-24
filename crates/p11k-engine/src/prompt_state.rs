//! Prompt-time shell state snapshots.
//!
//! The shell writes a small `KEY=VALUE\0` snapshot before it announces each prompt. The values
//! are not part of the exported environment: exit status, command duration, jobs, history and
//! prompt-editing state live in shell variables that may not be exported and must not leak into
//! child processes. The engine reads the state file when it handles the announce for the same
//! generation and exposes it through [`crate::segments::RenderContext`].
//!
//! A missing, empty or malformed file is not fatal. Each prompt falls back to an empty state so
//! the engine can still draw segments that do not depend on shell state.

use std::ffi::OsStr;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::env::{EnvironmentSnapshot, LoadError, ParseError};

/// Upper bound for a state file. The state is small; the cap stops a damaged or hostile session
/// file from allocating without bound in the event loop.
const MAX_STATE_BYTES: usize = 64 * 1024;

/// One prompt-time shell state snapshot.
///
/// Values are stored as bytes so paths keep their exact bytes. The accessors parse only the
/// fields this snapshot owns; unknown fields are ignored so the shell and engine can be upgraded
/// independently during development.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PromptState {
    snapshot: EnvironmentSnapshot,
}

impl PromptState {
    /// An empty state, used when the shell did not write a snapshot for this prompt.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Parse the `FIELD=VALUE\0` wire format. The format is shared with the environment snapshot
    /// parser so both channels reject the same malformed input.
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, ParseError> {
        EnvironmentSnapshot::parse(bytes).map(|snapshot| Self { snapshot })
    }

    /// Read and parse one prompt state file. Empty, oversized and malformed files are separate
    /// errors so the caller can log the reason without exposing values.
    pub(crate) fn read_file(path: &Path) -> Result<Self, LoadError> {
        let file = std::fs::File::open(path).map_err(LoadError::Io)?;
        let mut bytes = Vec::new();
        file.take((MAX_STATE_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(LoadError::Io)?;
        if bytes.len() > MAX_STATE_BYTES {
            return Err(LoadError::TooLarge {
                limit: MAX_STATE_BYTES,
            });
        }
        if bytes.is_empty() {
            return Err(LoadError::Empty);
        }
        Self::parse(&bytes).map_err(LoadError::Malformed)
    }

    /// Return a copy with the editing fields from `edit` overlaid on this prompt state.
    pub fn with_editing(&self, edit: &Self) -> Self {
        Self {
            snapshot: self.snapshot.overlay_fields(
                &edit.snapshot,
                &["KEYMAP", "OVERWRITE", "REGION", "UNWRAPPED"],
            ),
        }
    }

    /// Look up one raw field. Values may contain `=`, newlines and non-UTF-8 bytes.
    pub fn get(&self, field: &str) -> Option<&OsStr> {
        self.snapshot.get(field)
    }

    fn string(&self, field: &str) -> Option<&str> {
        self.get(field)
            .and_then(OsStr::to_str)
            .filter(|value| !value.is_empty())
    }

    /// The logical working directory reported by the shell's `$PWD`.
    pub fn cwd(&self) -> Option<PathBuf> {
        self.get("PWD")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    }

    /// The prompt generation this snapshot was written for. The engine compares it with the
    /// generation of the announce before using the snapshot.
    pub fn generation(&self) -> Option<u64> {
        self.string("GENERATION")?.parse().ok()
    }

    /// The exit status of the previous command. The first prompt reports `0`.
    pub fn exit_status(&self) -> Option<i32> {
        self.string("EXIT_STATUS")?.parse().ok()
    }

    /// The previous pipeline's statuses in order. The field is absent when the shell does not
    /// report pipelines or has no previous pipeline.
    pub fn pipestatus(&self) -> Option<Vec<i32>> {
        let value = self.string("PIPESTATUS")?;
        value
            .split_ascii_whitespace()
            .map(|part| part.parse().ok())
            .collect()
    }

    /// Whether this is the first prompt since the shell started.
    pub fn first_prompt(&self) -> Option<bool> {
        self.boolean("FIRST_PROMPT")
    }

    /// The duration of the previous command in milliseconds. Absent on the first prompt and on
    /// shells that do not report timing.
    pub fn duration_ms(&self) -> Option<u64> {
        self.string("DURATION_MS")?.parse().ok()
    }

    /// The number of background jobs at this prompt.
    pub fn background_jobs(&self) -> Option<u32> {
        self.string("BACKGROUND_JOBS")?.parse().ok()
    }

    /// The shell history number at this prompt.
    pub fn history_number(&self) -> Option<u64> {
        self.string("HISTORY_NUMBER")?.parse().ok()
    }

    /// The shell keymap name, such as `main` or `viins`. Empty when unavailable.
    pub fn keymap(&self) -> Option<&str> {
        self.string("KEYMAP")
    }

    /// Whether overwrite mode is active. Empty when the shell does not report it.
    pub fn overwrite(&self) -> Option<bool> {
        self.boolean("OVERWRITE")
    }

    /// Whether a visual region is active. Empty when the shell does not report it.
    pub fn region(&self) -> Option<&str> {
        self.string("REGION")
    }

    /// Whether the shell confirms the editable input currently occupies one screen row.
    /// Absent when the shell does not report it; only `Some(true)` permits an in-place header
    /// repaint while editing.
    pub fn unwrapped(&self) -> Option<bool> {
        self.boolean("UNWRAPPED")
    }

    /// The per-directory-history mode, `global` or `local`. Empty when unavailable.
    pub fn per_directory_history(&self) -> Option<&str> {
        self.string("PER_DIRECTORY_HISTORY")
    }

    fn boolean(&self, field: &str) -> Option<bool> {
        match self.string(field)? {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        }
    }

    /// Look up a field as lossy text for tests and diagnostics.
    #[cfg(test)]
    pub(crate) fn get_lossy(&self, field: &str) -> Option<std::borrow::Cow<'_, str>> {
        self.get(field).map(|value| value.to_string_lossy())
    }
}

impl fmt::Debug for PromptState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // State values include paths and shell state; do not leak them through Debug logs.
        formatter
            .debug_struct("PromptState")
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "p11k-state-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn state(entries: &[(&str, &str)]) -> PromptState {
        let mut bytes = Vec::new();
        for (key, value) in entries {
            bytes.extend_from_slice(key.as_bytes());
            bytes.push(b'=');
            bytes.extend_from_slice(value.as_bytes());
            bytes.push(0);
        }
        PromptState::parse(&bytes).expect("valid state")
    }

    #[test]
    fn reads_all_fields() {
        let state = state(&[
            ("GENERATION", "5"),
            ("PWD", "/work/a=b\nc"),
            ("EXIT_STATUS", "7"),
            ("PIPESTATUS", "1 0 2"),
            ("FIRST_PROMPT", "0"),
            ("DURATION_MS", "125"),
            ("BACKGROUND_JOBS", "3"),
            ("HISTORY_NUMBER", "42"),
            ("KEYMAP", "vicmd"),
            ("OVERWRITE", "1"),
            ("REGION", "1"),
            ("PER_DIRECTORY_HISTORY", "global"),
        ]);
        assert_eq!(state.generation(), Some(5));
        assert_eq!(state.cwd(), Some(PathBuf::from("/work/a=b\nc")));
        assert_eq!(state.exit_status(), Some(7));
        assert_eq!(state.pipestatus(), Some(vec![1, 0, 2]));
        assert_eq!(state.first_prompt(), Some(false));
        assert_eq!(state.duration_ms(), Some(125));
        assert_eq!(state.background_jobs(), Some(3));
        assert_eq!(state.history_number(), Some(42));
        assert_eq!(state.keymap(), Some("vicmd"));
        assert_eq!(state.overwrite(), Some(true));
        assert_eq!(state.region(), Some("1"));
        assert_eq!(state.per_directory_history(), Some("global"));
        assert!(state.get_lossy("PWD").is_some());
    }

    #[test]
    fn keeps_non_utf8_path_bytes() {
        let mut bytes = b"PWD=/tmp/".to_vec();
        bytes.push(0xff);
        bytes.push(0);
        let state = PromptState::parse(&bytes).expect("valid state");
        assert_eq!(
            state.cwd().expect("cwd").as_os_str().as_bytes(),
            b"/tmp/\xff"
        );
        assert_eq!(state.keymap(), None);
    }

    #[test]
    fn invalid_and_missing_fields_are_none() {
        let state = state(&[
            ("EXIT_STATUS", "x"),
            ("PIPESTATUS", "1 x"),
            ("FIRST_PROMPT", "yes"),
            ("DURATION_MS", "-1"),
            ("OVERWRITE", "2"),
        ]);
        assert_eq!(state.exit_status(), None);
        assert_eq!(state.pipestatus(), None);
        assert_eq!(state.first_prompt(), None);
        assert_eq!(state.duration_ms(), None);
        assert_eq!(state.overwrite(), None);
        assert_eq!(state.cwd(), None);
        assert_eq!(state.history_number(), None);
    }

    #[test]
    fn empty_value_is_absent_for_most_fields() {
        let state = state(&[
            ("PWD", ""),
            ("PIPESTATUS", ""),
            ("KEYMAP", ""),
            ("EXIT_STATUS", ""),
        ]);
        assert_eq!(state.cwd(), None);
        assert_eq!(state.pipestatus(), None);
        assert_eq!(state.keymap(), None);
        assert_eq!(state.exit_status(), None);
    }

    #[test]
    fn malformed_input_is_rejected() {
        assert_eq!(
            PromptState::parse(b"PWD=/tmp"),
            Err(ParseError::MissingTrailingNul)
        );
        assert!(PromptState::read_file(Path::new("/nonexistent")).is_err());
    }

    #[test]
    fn missing_or_invalid_generation_is_none() {
        assert_eq!(state(&[("PWD", "/x")]).generation(), None);
        assert_eq!(state(&[("GENERATION", "x")]).generation(), None);
    }

    #[test]
    fn unwrapped_is_a_boolean_and_absent_when_unreported() {
        assert_eq!(state(&[("UNWRAPPED", "1")]).unwrapped(), Some(true));
        assert_eq!(state(&[("UNWRAPPED", "0")]).unwrapped(), Some(false));
        assert_eq!(state(&[("UNWRAPPED", "x")]).unwrapped(), None);
        assert_eq!(state(&[]).unwrapped(), None);
    }

    #[test]
    fn file_reader_handles_empty_oversized_and_valid_files() {
        let dir = temp_dir("reader");
        let empty = dir.join("empty");
        std::fs::write(&empty, b"").unwrap();
        assert!(matches!(
            PromptState::read_file(&empty),
            Err(LoadError::Empty)
        ));

        let large = dir.join("large");
        std::fs::write(&large, vec![b'A'; MAX_STATE_BYTES + 1]).unwrap();
        assert!(matches!(
            PromptState::read_file(&large),
            Err(LoadError::TooLarge { .. })
        ));

        let valid = dir.join("valid");
        std::fs::write(&valid, b"PWD=/x\0EXIT_STATUS=0\0").unwrap();
        let state = PromptState::read_file(&valid).expect("valid file");
        assert_eq!(state.cwd(), Some(PathBuf::from("/x")));
        assert_eq!(state.exit_status(), Some(0));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn debug_does_not_expose_values() {
        let state = state(&[("PWD", "/secret/path")]);
        let debug = format!("{state:?}");
        assert!(!debug.contains("secret"));
    }

    #[test]
    fn editing_overlay_replaces_only_editing_fields() {
        let base = state(&[
            ("GENERATION", "3"),
            ("PWD", "/work"),
            ("EXIT_STATUS", "1"),
            ("KEYMAP", "main"),
            ("OVERWRITE", "0"),
            ("REGION", "0"),
            ("UNWRAPPED", "0"),
        ]);
        let edit = state(&[
            ("GENERATION", "3"),
            ("PWD", "/ignored"),
            ("EXIT_STATUS", "9"),
            ("KEYMAP", "vicmd"),
            ("OVERWRITE", "1"),
            ("REGION", "1"),
            ("UNWRAPPED", "1"),
        ]);
        let merged = base.with_editing(&edit);
        assert_eq!(merged.cwd(), Some(PathBuf::from("/work")));
        assert_eq!(merged.exit_status(), Some(1));
        assert_eq!(merged.keymap(), Some("vicmd"));
        assert_eq!(merged.overwrite(), Some(true));
        assert_eq!(merged.region(), Some("1"));
        assert_eq!(merged.unwrapped(), Some(true));
    }
}
