//! Prompt-time environment snapshots.
//!
//! The engine runs as a long-lived process, so its own environment only reflects what the
//! shell exported when p11k started. A shell that exports, changes or unsets a variable later
//! must report the new environment at each prompt; otherwise `{env:VAR}` and segments that read
//! the shell environment would keep answering from the startup state. The shell writes a
//! snapshot file for the current prompt before it announces the prompt, and the engine parses it
//! when it handles that announcement.
//!
//! The snapshot is the full exported environment as bytes. Values may contain `=`, newlines and
//! non-UTF-8 bytes; only NUL is impossible in a Unix environment entry. The wire format is a
//! sequence of `KEY=VALUE\0` entries. An empty file is not a valid snapshot: the shell normally
//! exports at least one variable, and a zero-length file means the shell did not finish writing
//! it. The reader uses that distinction to fall back to the engine-start environment.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// Upper bound for a snapshot file. Real environments are far smaller; the cap keeps a damaged
/// or hostile session file from allocating without bound in the event loop.
const MAX_SNAPSHOT_BYTES: usize = 16 * 1024 * 1024;

/// The shell writes its snapshot generation into the same NUL-terminated stream. The reader
/// removes this entry from the environment map and keeps it as snapshot metadata.
const ENV_GENERATION_KEY: &[u8] = b"P11K_ENV_GENERATION";

/// A malformed snapshot. The error carries only a byte offset and a reason, never an entry or a
/// value, because the value may contain secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// The input does not end with the NUL that terminates the last entry.
    MissingTrailingNul,
    /// An entry between NUL bytes is empty, which `KEY=VALUE\0` cannot produce.
    EmptyEntry { offset: usize },
    /// An entry has no `=`.
    MissingEquals { offset: usize },
    /// An entry starts with `=`, which gives an empty variable name.
    EmptyKey { offset: usize },
}

impl fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingTrailingNul => write!(formatter, "the snapshot is not NUL-terminated"),
            Self::EmptyEntry { offset } => {
                write!(
                    formatter,
                    "the snapshot has an empty entry at byte {offset}"
                )
            }
            Self::MissingEquals { offset } => {
                write!(formatter, "the snapshot entry at byte {offset} has no '='")
            }
            Self::EmptyKey { offset } => {
                write!(
                    formatter,
                    "the snapshot entry at byte {offset} has an empty name"
                )
            }
        }
    }
}

impl std::error::Error for ParseError {}

/// Why a snapshot file could not be used.
#[derive(Debug)]
pub enum LoadError {
    /// The file could not be opened or read.
    Io(std::io::Error),
    /// The file exists but is empty. The engine precreates the snapshot file with mode 0600, so
    /// an empty file means the shell did not write one for this prompt.
    Empty,
    /// The file exceeds the reader limit.
    TooLarge { limit: usize },
    /// The file content is not a valid `KEY=VALUE\0` sequence.
    Malformed(ParseError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "cannot read the snapshot: {error}"),
            Self::Empty => write!(formatter, "the snapshot file is empty"),
            Self::TooLarge { limit } => {
                write!(formatter, "the snapshot exceeds {limit} bytes")
            }
            Self::Malformed(error) => write!(formatter, "the snapshot is malformed: {error}"),
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Empty | Self::TooLarge { .. } | Self::Malformed(_) => None,
        }
    }
}

/// An immutable, shareable view of one exported environment.
///
/// Keys and values are stored as Unix bytes. Lookups by `&str` cover the ordinary ASCII
/// variable names; [`Self::get_bytes`] accepts arbitrary keys. A value that is not valid UTF-8
/// is available through [`Self::get`] and converted lossily through [`Self::get_lossy`].
#[derive(Clone, Default, PartialEq, Eq)]
pub struct EnvironmentSnapshot {
    vars: BTreeMap<Vec<u8>, Vec<u8>>,
    generation: Option<u64>,
}

impl EnvironmentSnapshot {
    /// The snapshot taken when the engine process started. It is captured once and shared by
    /// every caller; later changes to the process environment do not affect it.
    pub(crate) fn engine_static() -> Arc<Self> {
        static ENGINE_STATIC: OnceLock<Arc<EnvironmentSnapshot>> = OnceLock::new();
        Arc::clone(ENGINE_STATIC.get_or_init(|| Arc::new(Self::from_process())))
    }

    /// Capture the current process environment.
    fn from_process() -> Self {
        let mut vars = BTreeMap::new();
        for (key, value) in std::env::vars_os() {
            let key = key.into_vec();
            if key.is_empty() {
                continue;
            }
            vars.insert(key, value.into_vec());
        }
        Self {
            vars,
            generation: None,
        }
    }

    /// Parse the `KEY=VALUE\0` format written by the shell. An empty input is a valid empty map
    /// here; [`Self::read_file`] treats an empty file as [`LoadError::Empty`] because the shell
    /// always exports at least one variable and the engine precreates the file empty.
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, ParseError> {
        let mut vars = BTreeMap::new();
        let mut generation = None;
        if bytes.is_empty() {
            return Ok(Self { vars, generation });
        }
        if bytes.last() != Some(&0) {
            return Err(ParseError::MissingTrailingNul);
        }
        let mut offset = 0usize;
        for entry in bytes[..bytes.len() - 1].split(|byte| *byte == 0) {
            let entry_offset = offset;
            offset += entry.len() + 1;
            if entry.is_empty() {
                return Err(ParseError::EmptyEntry {
                    offset: entry_offset,
                });
            }
            let Some(equals) = entry.iter().position(|byte| *byte == b'=') else {
                return Err(ParseError::MissingEquals {
                    offset: entry_offset,
                });
            };
            if equals == 0 {
                return Err(ParseError::EmptyKey {
                    offset: entry_offset,
                });
            }
            let key = &entry[..equals];
            let value = &entry[equals + 1..];
            if key == ENV_GENERATION_KEY {
                generation = std::str::from_utf8(value)
                    .ok()
                    .and_then(|text| text.parse().ok());
            } else {
                vars.insert(key.to_vec(), value.to_vec());
            }
        }
        Ok(Self { vars, generation })
    }

    /// Return a copy with selected fields of `other` replacing or adding the same key here.
    pub(crate) fn overlay_fields(&self, other: &Self, fields: &[&str]) -> Self {
        let mut vars = self.vars.clone();
        for field in fields {
            if let Some(value) = other.get(field) {
                vars.insert(field.as_bytes().to_vec(), value.as_bytes().to_vec());
            }
        }
        Self {
            vars,
            generation: self.generation,
        }
    }

    /// Whether the snapshot contains no variables at all.
    pub(crate) fn is_empty(&self) -> bool {
        self.vars.is_empty()
    }

    /// The prompt generation this snapshot belongs to, when the shell reported one.
    pub(crate) fn generation(&self) -> Option<u64> {
        self.generation
    }

    /// Read and parse a snapshot file. Read errors, an empty file, an oversized file and
    /// malformed content are distinct so the caller can log the reason without exposing values.
    pub(crate) fn read_file(path: &Path) -> Result<Self, LoadError> {
        let file = std::fs::File::open(path).map_err(LoadError::Io)?;
        let mut bytes = Vec::new();
        file.take((MAX_SNAPSHOT_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(LoadError::Io)?;
        if bytes.len() > MAX_SNAPSHOT_BYTES {
            return Err(LoadError::TooLarge {
                limit: MAX_SNAPSHOT_BYTES,
            });
        }
        if bytes.is_empty() {
            return Err(LoadError::Empty);
        }
        Self::parse(&bytes).map_err(LoadError::Malformed)
    }

    /// Look up an ordinary variable name. An absent variable and a variable whose value is not
    /// UTF-8 are both `None` here; use [`Self::get_lossy`] for display text.
    pub fn get(&self, name: &str) -> Option<&OsStr> {
        self.get_bytes(name.as_bytes())
    }

    /// Look up a variable by its raw name bytes.
    fn get_bytes(&self, name: &[u8]) -> Option<&OsStr> {
        self.vars.get(name).map(|value| OsStr::from_bytes(value))
    }

    /// Look up a variable whose value is valid UTF-8.
    #[cfg(test)]
    pub(crate) fn get_str(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(OsStr::to_str)
    }

    /// Look up a variable and convert its value lossily for terminal text. Non-UTF-8 bytes become
    /// U+FFFD, matching the template behavior before the prompt-time channel existed.
    pub fn get_lossy(&self, name: &str) -> Option<Cow<'_, str>> {
        self.get(name).map(|value| value.to_string_lossy())
    }
}

impl fmt::Debug for EnvironmentSnapshot {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print keys or values: a Debug log of the context must not leak the environment.
        formatter
            .debug_struct("EnvironmentSnapshot")
            .field("len", &self.vars.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "p11k-env-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn parses_values_with_equals_newlines_and_bytes() {
        let mut bytes = b"A=1\0B=x=y\0C=line1\nline2\0".to_vec();
        bytes.extend_from_slice(b"RAW=\xff\xfe\0");
        bytes.extend_from_slice(b"\xffKEY=v\0");
        let snapshot = EnvironmentSnapshot::parse(&bytes).expect("parse");
        assert_eq!(snapshot.get_str("A"), Some("1"));
        assert_eq!(snapshot.get_str("B"), Some("x=y"));
        assert_eq!(snapshot.get_str("C"), Some("line1\nline2"));
        assert_eq!(snapshot.get_str("RAW"), None);
        assert_eq!(
            snapshot.get_bytes(b"RAW"),
            Some(OsStr::from_bytes(b"\xff\xfe"))
        );
        assert_eq!(
            snapshot.get_lossy("RAW").as_deref(),
            Some("\u{fffd}\u{fffd}")
        );
        assert_eq!(snapshot.get_bytes(b"\xffKEY"), Some(OsStr::new("v")));
        assert_eq!(snapshot.get("MISSING"), None);
    }

    #[test]
    fn parses_generation_metadata_without_exposing_it_as_a_variable() {
        let snapshot =
            EnvironmentSnapshot::parse(b"P11K_ENV_GENERATION=7\0A=1\0").expect("snapshot");
        assert_eq!(snapshot.generation(), Some(7));
        assert_eq!(snapshot.get("P11K_ENV_GENERATION"), None);
        assert_eq!(snapshot.get_lossy("A").as_deref(), Some("1"));
        let missing = EnvironmentSnapshot::parse(b"A=1\0").expect("snapshot");
        assert_eq!(missing.generation(), None);
        let invalid = EnvironmentSnapshot::parse(b"P11K_ENV_GENERATION=x\0").expect("snapshot");
        assert_eq!(invalid.generation(), None);
    }

    #[test]
    fn empty_input_is_an_empty_snapshot() {
        let snapshot = EnvironmentSnapshot::parse(b"").expect("parse");
        assert_eq!(snapshot.get("A"), None);
    }

    #[test]
    fn malformed_input_is_rejected_with_an_offset() {
        assert_eq!(
            EnvironmentSnapshot::parse(b"A=1").unwrap_err(),
            ParseError::MissingTrailingNul
        );
        assert_eq!(
            EnvironmentSnapshot::parse(b"A=1\0\0").unwrap_err(),
            ParseError::EmptyEntry { offset: 4 }
        );
        assert_eq!(
            EnvironmentSnapshot::parse(b"BROKEN\0").unwrap_err(),
            ParseError::MissingEquals { offset: 0 }
        );
        assert_eq!(
            EnvironmentSnapshot::parse(b"=value\0").unwrap_err(),
            ParseError::EmptyKey { offset: 0 }
        );
        assert_eq!(
            EnvironmentSnapshot::parse(b"A=1\0BROKEN\0").unwrap_err(),
            ParseError::MissingEquals { offset: 4 }
        );
    }

    #[test]
    fn lookup_helpers_distinguish_missing_and_non_utf8() {
        let mut bytes = b"TEXT=".to_vec();
        bytes.extend("café".as_bytes());
        bytes.extend_from_slice(b"\0RAW=\xff\0EMPTY=\0");
        let snapshot = EnvironmentSnapshot::parse(&bytes).unwrap();
        assert_eq!(snapshot.get_str("TEXT"), Some("café"));
        assert_eq!(snapshot.get_lossy("TEXT").as_deref(), Some("café"));
        assert_eq!(snapshot.get_str("RAW"), None);
        assert_eq!(snapshot.get_lossy("RAW").as_deref(), Some("\u{fffd}"));
        assert_eq!(snapshot.get_str("EMPTY"), Some(""));
        assert_eq!(snapshot.get_str("MISSING"), None);
        assert_eq!(snapshot.get("EMPTY"), Some(OsStr::new("")));
        assert_eq!(snapshot.get("MISSING"), None);
    }

    #[test]
    fn read_file_reports_missing_empty_malformed_and_large_files() {
        let dir = temp_dir("read");
        let missing = dir.join("missing");
        assert!(matches!(
            EnvironmentSnapshot::read_file(&missing),
            Err(LoadError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound
        ));

        let empty = dir.join("empty");
        std::fs::write(&empty, b"").unwrap();
        assert!(matches!(
            EnvironmentSnapshot::read_file(&empty),
            Err(LoadError::Empty)
        ));

        let malformed = dir.join("malformed");
        std::fs::write(&malformed, b"NO-EQUALS\0").unwrap();
        assert!(matches!(
            EnvironmentSnapshot::read_file(&malformed),
            Err(LoadError::Malformed(ParseError::MissingEquals { .. }))
        ));

        let valid = dir.join("valid");
        std::fs::write(&valid, b"A=1\0B=2\0").unwrap();
        let snapshot = EnvironmentSnapshot::read_file(&valid).expect("valid snapshot");
        assert_eq!(snapshot.get_str("A"), Some("1"));

        // A directory is an I/O error rather than an empty snapshot.
        assert!(matches!(
            EnvironmentSnapshot::read_file(&dir),
            Err(LoadError::Io(_))
        ));

        let large = dir.join("large");
        std::fs::write(&large, vec![b'A'; MAX_SNAPSHOT_BYTES + 1]).unwrap();
        assert!(matches!(
            EnvironmentSnapshot::read_file(&large),
            Err(LoadError::TooLarge { .. })
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn debug_output_does_not_leak_values_or_names() {
        let snapshot =
            EnvironmentSnapshot::parse(b"SECRET_NAME=super-secret-value\0").expect("parse");
        let rendered = format!("{snapshot:?}");
        assert!(!rendered.contains("super-secret-value"));
        assert!(!rendered.contains("SECRET_NAME"));
        assert!(rendered.contains("len: 1"));
    }

    #[test]
    fn engine_static_reads_the_process_environment() {
        let snapshot = EnvironmentSnapshot::engine_static();
        assert!(snapshot.get("PATH").is_some());
        assert!(Arc::ptr_eq(
            &snapshot,
            &EnvironmentSnapshot::engine_static()
        ));
    }
}
