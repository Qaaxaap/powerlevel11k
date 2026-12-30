//! Segment registry and rendering interface.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use anyhow::Result;
use schemars::Schema;

use crate::config::raw::{IconSpec, VcsRemoteIcon};
use crate::env::EnvironmentSnapshot;
use crate::prompt_state::PromptState;
use crate::shell::Shell;

pub mod context;
pub mod dir;
pub mod text;
pub mod time;
pub mod vcs;

#[cfg(feature = "test-segments")]
pub mod test_async;
#[cfg(feature = "test-segments")]
pub mod test_prompt_state;

/// Everything a segment may read for one prompt. An owned snapshot so the same context can be
/// moved to a background worker for an asynchronous segment.
#[derive(Clone, Debug)]
pub struct RenderContext {
    pub cwd: PathBuf,
    pub shell: Shell,
    pub columns: u16,
    pub rows: u16,
    /// The environment exported by the shell for the current prompt. The shell reports it
    /// before announcing the prompt; when no report is available the engine-start snapshot is
    /// used as the fallback. `{env:VAR}` and prompt-time segments read this field.
    pub env: Arc<EnvironmentSnapshot>,
    /// The environment inherited when the engine started. Segments that need a value that
    /// cannot change during the session (for example `SSH_CONNECTION`) read this field instead
    /// of `env`.
    pub env_static: Arc<EnvironmentSnapshot>,
    /// The shell state reported for this prompt. An empty state is used when the shell did not
    /// write a state snapshot.
    pub prompt_state: Arc<PromptState>,
}

impl RenderContext {
    /// Build a context whose prompt environment is the engine-start snapshot. Existing callers
    /// and unit tests that have no shell report get the startup environment for both fields.
    pub fn new(cwd: impl Into<PathBuf>, shell: Shell, columns: u16, rows: u16) -> Self {
        let env = EnvironmentSnapshot::engine_static();
        Self::with_env(cwd, shell, columns, rows, Arc::clone(&env), env)
    }

    /// Build a context from an explicit prompt-time snapshot and the engine-start snapshot.
    pub fn with_env(
        cwd: impl Into<PathBuf>,
        shell: Shell,
        columns: u16,
        rows: u16,
        env: Arc<EnvironmentSnapshot>,
        env_static: Arc<EnvironmentSnapshot>,
    ) -> Self {
        Self {
            cwd: cwd.into(),
            shell,
            columns,
            rows,
            env,
            env_static,
            prompt_state: Arc::new(PromptState::empty()),
        }
    }

    /// Attach the prompt state snapshot read for this prompt.
    pub fn with_prompt_state(mut self, state: Arc<PromptState>) -> Self {
        self.prompt_state = state;
        self
    }

    /// The logical working directory reported by the shell, falling back to the physical cwd
    /// when the shell did not report one.
    pub fn logical_cwd(&self) -> PathBuf {
        self.prompt_state.cwd().unwrap_or_else(|| self.cwd.clone())
    }
}

/// One run of text with an optional role and an optional leading icon. The icon is a name or
/// custom spec resolved by the renderer with the theme and icon mode; segments never bake glyphs
/// into cached output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentSpan {
    pub text: String,
    pub role: Option<&'static str>,
    pub icon: Option<IconSpec>,
}

/// What a segment contributes to the prompt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SegmentOutput {
    /// Spans in visual order. An empty list hides the content.
    pub spans: Vec<SegmentSpan>,
    /// Active states, most specific first. The compiled renderer tries them in this order.
    pub states: Vec<Cow<'static, str>>,
    /// Values for the variables this segment declares. A missing value expands to an
    /// empty string, as specified by the template model.
    pub variables: BTreeMap<&'static str, String>,
    /// Default visual icon. A configured presentation icon overrides it.
    pub icon: Option<IconSpec>,
    /// When true, the renderer uses `spans` and `icon` even when `content` is configured. The
    /// VCS loading placeholder uses it so a custom content template cannot hide the loading text.
    pub placeholder: bool,
    /// When true, the renderer uses `spans` instead of a non-empty configured content template.
    /// An explicitly empty configured template still hides the segment. The `context` segment
    /// uses this when `default-user` shortens the local context to the user name.
    pub override_content: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputRow {
    Yes,
    Snapshot,
    No,
}

/// A segment implementation, registered once.
pub trait Segment: Sync {
    fn name(&self) -> &'static str;

    fn states(&self) -> &'static [&'static str];

    fn roles(&self) -> &'static [&'static str];

    fn variables(&self) -> &'static [&'static str];

    fn input_row(&self) -> InputRow;

    /// The JSON Schema for `[segments.<name>.behavior]`.
    fn behavior_schema(&self) -> Schema;

    /// Parse the `[segments.<name>.behavior]` table.
    fn parse_behavior(&self, value: Option<&serde_json::Value>) -> Result<Behavior>;

    /// Parse a behavior with the theme context it needs for icon validation and VCS remote-icon
    /// selection. Segments without theme references keep using [`Segment::parse_behavior`].
    fn parse_behavior_with_context(
        &self,
        value: Option<&serde_json::Value>,
        _context: &BehaviorContext<'_>,
    ) -> Result<Behavior> {
        self.parse_behavior(value)
    }
}

/// Theme-level inputs available while validating a segment behavior.
pub struct BehaviorContext<'a> {
    /// Built-in icon aliases plus custom `[icons]` names.
    pub known_icons: &'a BTreeSet<String>,
    /// The resolved `vcs-remote-icons` table: the built-in p10k map when the key was absent, or
    /// the user's array.
    pub vcs_remote_icons: &'a [VcsRemoteIcon],
}

/// The compiled, per-prompt part of a synchronous segment.
pub trait SegmentBehavior: Send + Sync {
    /// Render the segment from the prompt context. The engine calls this while painting a prompt
    /// and on in-place header refreshes; it must be cheap and non-blocking.
    fn render(&self, context: &RenderContext) -> Result<Option<SegmentOutput>>;

    /// Deadline at which this segment may produce different output and the header should be
    /// re-rendered. Only header instances participate; an input-row instance never drives a
    /// timer because repainting the input row would disturb the shell's editable buffer.
    fn next_refresh(&self, _context: &RenderContext) -> Option<Instant> {
        None
    }
}

/// A compiled behavior. Synchronous segments compute during rendering; asynchronous segments
/// compute on a worker and render from the engine-owned cache.
#[derive(Clone)]
pub enum Behavior {
    /// A synchronous behavior that renders during the prompt paint.
    Sync(Arc<dyn SegmentBehavior>),
    /// An asynchronous behavior that computes on a worker and renders from the engine cache.
    Async(Arc<dyn AsyncSegmentBehavior>),
}

impl Behavior {
    pub(crate) fn next_refresh(&self, context: &RenderContext) -> Option<Instant> {
        match self {
            Self::Sync(behavior) => behavior.next_refresh(context),
            Self::Async(_) => None,
        }
    }

    /// The synchronous behavior, if this is a synchronous segment.
    pub fn as_sync(&self) -> Option<&Arc<dyn SegmentBehavior>> {
        match self {
            Self::Sync(behavior) => Some(behavior),
            Self::Async(_) => None,
        }
    }

    /// The asynchronous behavior, if this is an asynchronous segment.
    pub fn as_async(&self) -> Option<&Arc<dyn AsyncSegmentBehavior>> {
        match self {
            Self::Async(behavior) => Some(behavior),
            Self::Sync(_) => None,
        }
    }
}

/// Identifies one computation for an asynchronous behavior. The behavior builds it from the
/// prompt context and its configuration; equal keys mean the cached result still applies.
///
/// The key is currently an opaque string owned by the behavior. The behavior must make equal
/// computations produce equal strings (for example by separating fields unambiguously) and may
/// include any input that changes the result. A structured key helper can be added if several
/// segments need the same composition.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AsyncKey(String);

impl AsyncKey {
    /// Build a key from a string. The behavior is responsible for the encoding.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Borrow the key string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for AsyncKey {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for AsyncKey {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// Cancellation flag passed to an asynchronous computation. The engine sets it when the key is
/// superseded or the engine shuts down; computations check it between blocking steps. Rust threads
/// cannot be interrupted safely, and a thread blocked in a system call cannot observe the flag at
/// all; computations must be bounded, must kill external child processes when cancelled, and
/// network calls need their own timeouts.
#[derive(Clone, Debug, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    /// Create a fresh token that is not cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Mark the current computation as cancelled. The token is shared with the worker; a compute
    /// that is already running observes this through [`CancelToken::is_cancelled`].
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// Whether this computation has been cancelled. Check it between blocking steps and kill any
    /// external child process when it becomes true.
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsyncState {
    /// A computation for the current key is in flight.
    Pending,
    /// The current key has a completed result.
    Ready,
    /// The last computation for the current key failed. The engine hides the segment and does not
    /// call `render`; a later refresh may retry.
    Failed,
}

#[derive(Clone, Debug)]
pub struct AsyncEntry {
    pub state: AsyncState,
    /// Last completed result for the current key; retained while a refresh is pending.
    pub completed: Option<SegmentOutput>,
    /// The last completed computation produced no visible output. This is distinct from "no
    /// result yet": a hidden result stays hidden while its key refreshes, instead of flashing a
    /// loading placeholder.
    pub completed_hidden: bool,
    /// When the last computation for this entry finished, including a failure. TTL policies use
    /// this time; it is also retained while a refresh is pending.
    pub completed_at: Option<Instant>,
}

/// What an asynchronous segment's `render` sees.
///
/// The header view exposes `Pending` and the last completed output, so a segment can draw a
/// loading state or keep showing the previous result while a refresh is pending. The input-row
/// view exposes only the last completed result: it is empty before the first result and never
/// shows loading. A failed entry is hidden by the engine and `render` is not called at all.
#[derive(Clone, Copy, Debug, Default)]
pub struct AsyncView<'a> {
    /// Current entry state, or `None` when there is no entry for the key yet or the view is the
    /// input-row view (which carries only the last completed result).
    pub state: Option<AsyncState>,
    /// Last completed output. It is retained while a refresh is pending and cleared on failure.
    pub completed: Option<&'a SegmentOutput>,
    /// The last completed result was hidden (no output), as opposed to no result existing yet.
    /// Behaviors use this to keep a known-hidden segment hidden while a refresh is pending.
    pub completed_hidden: bool,
}

/// What the engine should do for an asynchronous behavior.
///
/// The engine calls `refresh` when planning a prompt and again after a computation finishes, to
/// decide whether another result should be scheduled. `Keep` leaves the cached result alone.
/// `Run` starts a computation when planning; after a result, `Run` schedules no timer and the next
/// prompt re-evaluates it. `RunAt` registers a deadline; when it arrives while the prompt is idle,
/// the engine re-plans the behavior (key and `refresh` are evaluated again) and either starts the
/// computation or registers another deadline. A deadline in the past is treated as `Run`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refresh {
    /// No computation is due; keep the cached result and schedule no timer.
    Keep,
    /// Start a computation when planning; after a result, wait for the next prompt.
    Run,
    /// Re-plan this behavior at the deadline while the prompt is idle.
    RunAt(Instant),
}

/// The compiled, per-prompt part of an asynchronous segment. The engine owns the result cache and
/// worker threads; the behavior supplies the key, refresh policy, computation and rendering.
///
/// `key`, `refresh` and `render` run on the engine's main thread and must be cheap and
/// non-blocking. `compute` runs on the behavior's worker and may overlap them; shared mutable
/// state must be synchronized. A panic in `compute` is caught and becomes a failed result; a panic
/// in a main-thread callback is a bug and is not caught.
///
/// The key must include every input that can change between prompts (cwd, declared environment
/// values, file mtimes and similar). Terminal width and height are presentation inputs and must
/// not affect the key, `refresh` or `compute`; formatting and truncation belong to rendering.
///
/// The engine puts no hard timeout on `compute` and cannot interrupt a worker stuck in a blocking
/// or uninterruptible system call, such as SSHFS metadata or a stalled network mount. A worker
/// blocked that way keeps its behavior pending and the newest queued job waiting; the cancel token
/// is observed only after the call returns. The behavior owns this boundary: bound the work, run
/// external commands in killable child processes with timeouts, use network clients with their
/// own timeouts, and avoid calls that can block indefinitely on a hung mount. Kill external child
/// processes on cancellation and make sure they do not outlive the engine; normal shutdown waits a
/// bounded grace for the worker to do that, and abrupt process death still needs platform
/// child-death handling where available.
pub trait AsyncSegmentBehavior: Send + Sync {
    /// Key of the computation for this prompt. Include every input that affects the result and the
    /// behavior configuration. Key changes invalidate the cached result and cancel old work.
    fn key(&self, context: &RenderContext) -> AsyncKey;

    /// Decide whether this prompt needs a new computation. `cached` is the entry for the same key
    /// when one exists; a changed key has no entry and the engine always runs it. Also called
    /// after a computation finishes to schedule the next check; it receives the context from the
    /// last plan (including a timer re-plan), and must not depend on terminal dimensions.
    fn refresh(&self, context: &RenderContext, cached: Option<&AsyncEntry>) -> Refresh;

    /// Compute the result on the behavior's worker. Must be cancellable and bounded; see
    /// [`CancelToken`]. The engine has no hard timeout and cannot interrupt a thread stuck in a
    /// blocking or uninterruptible system call (SSHFS metadata, a stalled network mount, D-state
    /// waits); that call keeps this behavior pending until it returns. Shutdown waits a bounded
    /// grace for cooperative cancellation before detaching the worker; kill external children on
    /// cancellation so they do not outlive the engine. A panic is caught and treated as a failed
    /// computation.
    fn compute(
        &self,
        context: &RenderContext,
        cancel: &CancelToken,
    ) -> Result<Option<SegmentOutput>>;

    /// Render from the cache view. The header view may expose `Pending` with the previous
    /// completed output for a loading state; the input-row view carries only the last completed
    /// result. Failed entries are hidden by the engine before this is called.
    fn render(&self, context: &RenderContext, view: AsyncView<'_>)
    -> Result<Option<SegmentOutput>>;
}

pub struct Registration {
    pub segment: &'static dyn Segment,
}

inventory::collect!(Registration);

/// All registered segments, keyed by name. The map is built once.
pub fn registry() -> &'static BTreeMap<&'static str, &'static dyn Segment> {
    static REGISTRY: OnceLock<BTreeMap<&'static str, &'static dyn Segment>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut segments = BTreeMap::new();
        for registration in inventory::iter::<Registration> {
            let name = registration.segment.name();
            assert!(
                segments.insert(name, registration.segment).is_none(),
                "duplicate segment {name}"
            );
        }
        segments
    })
}

/// Names of the internal test segments. The registry contains them only with the
/// `test-segments` feature; tests use this list as the expected set so adding a segment does not
/// require repeating its name in every assertion. Keep it in sync with `segments::test_async`.
#[cfg(test)]
pub(crate) const TEST_SEGMENT_NAMES: &[&str] = &[
    "__test_async",
    "__test_async_fail",
    "__test_async_late_fail",
    "__test_async_recover",
    "__test_async_ttl",
    "__test_prompt_state",
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[test]
    fn registered_names_are_unique() {
        let registry = registry();
        assert!(registry.contains_key("dir"));
        assert!(registry.contains_key("text"));
    }

    #[cfg(feature = "test-segments")]
    #[test]
    fn test_segments_register_only_with_the_feature() {
        let registered: std::collections::BTreeSet<&str> = registry()
            .keys()
            .copied()
            .filter(|name| name.starts_with("__"))
            .collect();
        let expected: std::collections::BTreeSet<&str> =
            TEST_SEGMENT_NAMES.iter().copied().collect();
        assert_eq!(
            registered, expected,
            "the registered test segments must match TEST_SEGMENT_NAMES"
        );
    }

    #[cfg(not(feature = "test-segments"))]
    #[test]
    fn test_segments_are_absent_without_the_feature() {
        let test_names: Vec<&str> = registry()
            .keys()
            .copied()
            .filter(|name| name.starts_with("__"))
            .collect();
        assert!(
            test_names.is_empty(),
            "test segments must not be registered without the feature: {test_names:?}"
        );
    }

    #[test]
    fn output_keeps_span_roles_and_state_order() {
        let output = SegmentOutput {
            spans: vec![
                SegmentSpan {
                    text: "plain".to_owned(),
                    role: None,
                    icon: None,
                },
                SegmentSpan {
                    text: "anchor".to_owned(),
                    role: Some("ANCHOR"),
                    icon: None,
                },
            ],
            states: vec![
                Cow::Borrowed("WORK"),
                Cow::Owned("WORK_NOT_WRITABLE".to_owned()),
            ],
            variables: BTreeMap::from([("cwd", "/tmp".to_owned())]),
            icon: None,
            placeholder: false,
            override_content: false,
        };
        assert_eq!(output.spans[0].role, None);
        assert_eq!(output.spans[1].role, Some("ANCHOR"));
        assert_eq!(output.states[0], "WORK");
        assert_eq!(output.states[1], "WORK_NOT_WRITABLE");
        assert!(matches!(output.states[0], Cow::Borrowed(_)));
        assert!(matches!(output.states[1], Cow::Owned(_)));
        assert_eq!(output.variables["cwd"], "/tmp");
    }

    #[test]
    fn context_keeps_physical_cwd_and_uses_logical_cwd_from_prompt_state() {
        let state = PromptState::parse(b"PWD=/logical\0").expect("valid state");
        let context =
            RenderContext::new("/physical", Shell::Zsh, 80, 24).with_prompt_state(Arc::new(state));
        assert_eq!(context.cwd.as_path(), std::path::Path::new("/physical"));
        assert_eq!(
            context.logical_cwd().as_path(),
            std::path::Path::new("/logical")
        );
        assert_eq!(
            RenderContext::new("/physical", Shell::Zsh, 80, 24)
                .logical_cwd()
                .as_path(),
            std::path::Path::new("/physical")
        );
    }

    #[test]
    fn text_behavior_contributes_nothing() {
        let behavior = crate::segments::text::Text
            .parse_behavior(None)
            .expect("default behavior");
        let sync = behavior.as_sync().expect("text is synchronous");
        assert!(
            sync.render(&RenderContext::new("/", crate::shell::Shell::Bash, 80, 24))
                .expect("text renders")
                .is_none()
        );
    }
}
