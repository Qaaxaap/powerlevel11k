//! Test-only asynchronous segments. Compiled only with the `test-segments` feature and hidden
//! from the public configuration schema. They exist to exercise the engine's async runtime,
//! cache, cancellation, loading, failure and timer paths without a real data source.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use schemars::{JsonSchema, Schema};
use serde::Deserialize;

use super::{
    AsyncEntry, AsyncKey, AsyncSegmentBehavior, AsyncState, AsyncView, Behavior, CancelToken,
    InputRow, Refresh, Registration, RenderContext, Segment, SegmentOutput, SegmentSpan,
};

fn default_text() -> String {
    "ASYNC".to_owned()
}

/// Sleep in short slices so a superseded computation stops promptly. A segment that ignores
/// cancellation only delays its own next request; this helper keeps the test segments honest.
fn sleep_or_cancel(delay: Duration, cancel: &CancelToken) -> Result<()> {
    let deadline = Instant::now() + delay;
    loop {
        if cancel.is_cancelled() {
            bail!("cancelled");
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(());
        }
        thread::sleep((deadline - now).min(Duration::from_millis(10)));
    }
}

/// Wait for `P11K_TEST_ASYNC_GATE` when a test wants to hold the result until it has observed
/// the loading state. This is a test-only barrier; cancellation still stops the wait.
fn wait_for_gate(context: &RenderContext, cancel: &CancelToken) -> Result<()> {
    let Some(gate) = context
        .env
        .get("P11K_TEST_ASYNC_GATE")
        .filter(|value| !value.is_empty())
    else {
        return Ok(());
    };
    let gate = std::path::PathBuf::from(gate);
    loop {
        if cancel.is_cancelled() {
            bail!("cancelled");
        }
        if gate.exists() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn output_text(text: String) -> SegmentOutput {
    SegmentOutput {
        spans: vec![SegmentSpan {
            text,
            role: None,
            icon: None,
        }],
        states: Vec::new(),
        variables: BTreeMap::new(),
        icon: None,
        placeholder: false,
    }
}

// `__test_async`: delayed success with an optional loading header.

pub struct TestAsync;

static TEST_ASYNC: TestAsync = TestAsync;

inventory::submit! {
    Registration { segment: &TEST_ASYNC }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct TestAsyncBehavior {
    /// Delay before the result is available.
    #[serde(default)]
    #[schemars(range(min = 0))]
    delay_ms: u64,
    /// Text placed before `@<cwd>` in the result.
    #[serde(default = "default_text")]
    text: String,
    /// Header text while the first result is pending; the input row never shows it.
    #[serde(default)]
    loading: Option<String>,
    /// Environment variable named in the key and in the result. Used to verify that the key and
    /// the worker computation both see the prompt-time snapshot instead of the startup process
    /// environment.
    #[serde(default)]
    env: Option<String>,
}

impl Segment for TestAsync {
    fn name(&self) -> &'static str {
        "__test_async"
    }

    fn states(&self) -> &'static [&'static str] {
        &[]
    }

    fn roles(&self) -> &'static [&'static str] {
        &[]
    }

    fn variables(&self) -> &'static [&'static str] {
        &[]
    }

    fn input_row(&self) -> InputRow {
        InputRow::Snapshot
    }

    fn behavior_schema(&self) -> Schema {
        schemars::schema_for!(TestAsyncBehavior)
    }

    fn parse_behavior(&self, value: Option<&serde_json::Value>) -> Result<Behavior> {
        let behavior = match value {
            Some(value) => serde_json::from_value::<TestAsyncBehavior>(value.clone())?,
            None => TestAsyncBehavior {
                delay_ms: 0,
                text: default_text(),
                loading: None,
                env: None,
            },
        };
        Ok(Behavior::Async(Arc::new(TestAsyncCompiler {
            delay: Duration::from_millis(behavior.delay_ms),
            text: behavior.text,
            loading: behavior.loading,
            env: behavior.env,
        })))
    }
}

struct TestAsyncCompiler {
    delay: Duration,
    text: String,
    loading: Option<String>,
    env: Option<String>,
}

impl TestAsyncCompiler {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        let mut key = format!(
            "__test_async:{}:{}:{}:{:?}",
            context.cwd.display(),
            self.text,
            self.delay.as_millis(),
            self.loading
        );
        if let Some(name) = &self.env {
            key.push_str(&format!(
                ":env={}={}",
                name,
                context.env.get_lossy(name).unwrap_or_default()
            ));
        }
        AsyncKey::new(key)
    }
}

impl AsyncSegmentBehavior for TestAsyncCompiler {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        self.key(context)
    }

    fn refresh(&self, _: &RenderContext, _: Option<&AsyncEntry>) -> Refresh {
        Refresh::Run
    }

    fn compute(
        &self,
        context: &RenderContext,
        cancel: &CancelToken,
    ) -> Result<Option<SegmentOutput>> {
        wait_for_gate(context, cancel)?;
        sleep_or_cancel(self.delay, cancel)?;
        let mut text = format!("{}@{}", self.text, context.cwd.display());
        if let Some(name) = &self.env {
            text.push_str(&format!(
                "|{}={}",
                name,
                context.env.get_lossy(name).unwrap_or_default()
            ));
        }
        Ok(Some(output_text(text)))
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        if view.state == Some(AsyncState::Pending)
            && view.completed.is_none()
            && let Some(loading) = &self.loading
        {
            return Ok(Some(output_text(loading.clone())));
        }
        Ok(view.completed.cloned())
    }
}

// `__test_async_fail`: every computation fails; the segment must stay hidden.

pub struct TestAsyncFail;

static TEST_ASYNC_FAIL: TestAsyncFail = TestAsyncFail;

inventory::submit! {
    Registration { segment: &TEST_ASYNC_FAIL }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct TestAsyncFailBehavior {
    #[serde(default)]
    #[schemars(range(min = 0))]
    delay_ms: u64,
}

impl Segment for TestAsyncFail {
    fn name(&self) -> &'static str {
        "__test_async_fail"
    }

    fn states(&self) -> &'static [&'static str] {
        &[]
    }

    fn roles(&self) -> &'static [&'static str] {
        &[]
    }

    fn variables(&self) -> &'static [&'static str] {
        &[]
    }

    fn input_row(&self) -> InputRow {
        InputRow::Snapshot
    }

    fn behavior_schema(&self) -> Schema {
        schemars::schema_for!(TestAsyncFailBehavior)
    }

    fn parse_behavior(&self, value: Option<&serde_json::Value>) -> Result<Behavior> {
        let behavior = match value {
            Some(value) => serde_json::from_value::<TestAsyncFailBehavior>(value.clone())?,
            None => TestAsyncFailBehavior { delay_ms: 0 },
        };
        Ok(Behavior::Async(Arc::new(TestAsyncFailCompiler {
            delay: Duration::from_millis(behavior.delay_ms),
        })))
    }
}

struct TestAsyncFailCompiler {
    delay: Duration,
}

impl AsyncSegmentBehavior for TestAsyncFailCompiler {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(format!(
            "__test_async_fail:{}:{}",
            context.cwd.display(),
            self.delay.as_millis()
        ))
    }

    fn refresh(&self, _: &RenderContext, _: Option<&AsyncEntry>) -> Refresh {
        Refresh::Run
    }

    fn compute(&self, _: &RenderContext, cancel: &CancelToken) -> Result<Option<SegmentOutput>> {
        sleep_or_cancel(self.delay, cancel)?;
        bail!("__test_async_fail: requested failure")
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        // The engine must hide a failed entry before calling render. Returning visible text only
        // for a Failed view makes a missing engine-side skip observable; while Pending there is
        // no output, so nothing leaks into the prompt-time input snapshot.
        if view.state == Some(AsyncState::Failed) {
            Ok(Some(output_text("FAILED-TEXT".to_owned())))
        } else {
            Ok(None)
        }
    }
}

// `__test_async_ttl`: recomputes on every prompt and on a TTL timer; the output contains an
// attempt number so tests can see whether a computation actually ran.

pub struct TestAsyncTtl;

static TEST_ASYNC_TTL: TestAsyncTtl = TestAsyncTtl;

inventory::submit! {
    Registration { segment: &TEST_ASYNC_TTL }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct TestAsyncTtlBehavior {
    #[serde(default)]
    #[schemars(range(min = 0))]
    delay_ms: u64,
    /// Minimum time between completed computations; the engine wakes for the refresh.
    #[serde(default = "default_ttl")]
    #[schemars(range(min = 0))]
    ttl_ms: u64,
    #[serde(default = "default_text")]
    text: String,
}

fn default_ttl() -> u64 {
    1_000
}

impl Segment for TestAsyncTtl {
    fn name(&self) -> &'static str {
        "__test_async_ttl"
    }

    fn states(&self) -> &'static [&'static str] {
        &[]
    }

    fn roles(&self) -> &'static [&'static str] {
        &[]
    }

    fn variables(&self) -> &'static [&'static str] {
        &[]
    }

    fn input_row(&self) -> InputRow {
        InputRow::Snapshot
    }

    fn behavior_schema(&self) -> Schema {
        schemars::schema_for!(TestAsyncTtlBehavior)
    }

    fn parse_behavior(&self, value: Option<&serde_json::Value>) -> Result<Behavior> {
        let behavior = match value {
            Some(value) => serde_json::from_value::<TestAsyncTtlBehavior>(value.clone())?,
            None => TestAsyncTtlBehavior {
                delay_ms: 0,
                ttl_ms: default_ttl(),
                text: default_text(),
            },
        };
        Ok(Behavior::Async(Arc::new(TestAsyncTtlCompiler {
            delay: Duration::from_millis(behavior.delay_ms),
            ttl: Duration::from_millis(behavior.ttl_ms),
            text: behavior.text,
            attempts: AtomicU64::new(0),
        })))
    }
}

struct TestAsyncTtlCompiler {
    delay: Duration,
    ttl: Duration,
    text: String,
    attempts: AtomicU64,
}

impl AsyncSegmentBehavior for TestAsyncTtlCompiler {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(format!(
            "__test_async_ttl:{}:{}:{}:{}",
            context.cwd.display(),
            self.text,
            self.delay.as_millis(),
            self.ttl.as_millis()
        ))
    }

    fn refresh(&self, _: &RenderContext, cached: Option<&AsyncEntry>) -> Refresh {
        let Some(entry) = cached else {
            return Refresh::Run;
        };
        if entry.state != AsyncState::Ready || entry.completed.is_none() {
            return Refresh::Run;
        }
        let Some(completed_at) = entry.completed_at else {
            return Refresh::Run;
        };
        let Some(deadline) = completed_at.checked_add(self.ttl) else {
            return Refresh::Run;
        };
        if deadline > Instant::now() {
            Refresh::RunAt(deadline)
        } else {
            Refresh::Run
        }
    }

    fn compute(
        &self,
        context: &RenderContext,
        cancel: &CancelToken,
    ) -> Result<Option<SegmentOutput>> {
        wait_for_gate(context, cancel)?;
        sleep_or_cancel(self.delay, cancel)?;
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(Some(output_text(format!(
            "{}#{attempt}@{}",
            self.text,
            context.cwd.display()
        ))))
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}

// `__test_async_recover`: fails the first attempts, then succeeds; used to verify a hidden
// failure is retried on the next prompt.

pub struct TestAsyncRecover;

static TEST_ASYNC_RECOVER: TestAsyncRecover = TestAsyncRecover;

inventory::submit! {
    Registration { segment: &TEST_ASYNC_RECOVER }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct TestAsyncRecoverBehavior {
    #[serde(default)]
    #[schemars(range(min = 0))]
    delay_ms: u64,
    #[serde(default = "default_one")]
    #[schemars(range(min = 1))]
    fail_first: u64,
    #[serde(default = "default_recover")]
    text: String,
}

fn default_one() -> u64 {
    1
}

fn default_recover() -> String {
    "RECOVER".to_owned()
}

impl Segment for TestAsyncRecover {
    fn name(&self) -> &'static str {
        "__test_async_recover"
    }

    fn states(&self) -> &'static [&'static str] {
        &[]
    }

    fn roles(&self) -> &'static [&'static str] {
        &[]
    }

    fn variables(&self) -> &'static [&'static str] {
        &[]
    }

    fn input_row(&self) -> InputRow {
        InputRow::Snapshot
    }

    fn behavior_schema(&self) -> Schema {
        schemars::schema_for!(TestAsyncRecoverBehavior)
    }

    fn parse_behavior(&self, value: Option<&serde_json::Value>) -> Result<Behavior> {
        let behavior = match value {
            Some(value) => serde_json::from_value::<TestAsyncRecoverBehavior>(value.clone())?,
            None => TestAsyncRecoverBehavior {
                delay_ms: 0,
                fail_first: default_one(),
                text: default_recover(),
            },
        };
        Ok(Behavior::Async(Arc::new(TestAsyncRecoverCompiler {
            delay: Duration::from_millis(behavior.delay_ms),
            fail_first: behavior.fail_first,
            text: behavior.text,
            attempts: AtomicU64::new(0),
        })))
    }
}

struct TestAsyncRecoverCompiler {
    delay: Duration,
    fail_first: u64,
    text: String,
    attempts: AtomicU64,
}

impl AsyncSegmentBehavior for TestAsyncRecoverCompiler {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(format!(
            "__test_async_recover:{}:{}:{}:{}",
            context.cwd.display(),
            self.text,
            self.delay.as_millis(),
            self.fail_first
        ))
    }

    fn refresh(&self, _: &RenderContext, _: Option<&AsyncEntry>) -> Refresh {
        Refresh::Run
    }

    fn compute(
        &self,
        context: &RenderContext,
        cancel: &CancelToken,
    ) -> Result<Option<SegmentOutput>> {
        wait_for_gate(context, cancel)?;
        sleep_or_cancel(self.delay, cancel)?;
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        if attempt <= self.fail_first {
            bail!("__test_async_recover: attempt {attempt} fails");
        }
        Ok(Some(output_text(format!(
            "{}#{attempt}@{}",
            self.text,
            context.cwd.display()
        ))))
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}

// `__test_async_late_fail`: succeeds first, then fails; used to verify a failed refresh clears the
// previous completed result and hides the segment.

pub struct TestAsyncLateFail;

static TEST_ASYNC_LATE_FAIL: TestAsyncLateFail = TestAsyncLateFail;

inventory::submit! {
    Registration { segment: &TEST_ASYNC_LATE_FAIL }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct TestAsyncLateFailBehavior {
    #[serde(default)]
    #[schemars(range(min = 0))]
    delay_ms: u64,
    #[serde(default = "default_one")]
    #[schemars(range(min = 1))]
    succeed_first: u64,
    #[serde(default = "default_once")]
    text: String,
}

fn default_once() -> String {
    "ONCE".to_owned()
}

impl Segment for TestAsyncLateFail {
    fn name(&self) -> &'static str {
        "__test_async_late_fail"
    }

    fn states(&self) -> &'static [&'static str] {
        &[]
    }

    fn roles(&self) -> &'static [&'static str] {
        &[]
    }

    fn variables(&self) -> &'static [&'static str] {
        &[]
    }

    fn input_row(&self) -> InputRow {
        InputRow::Snapshot
    }

    fn behavior_schema(&self) -> Schema {
        schemars::schema_for!(TestAsyncLateFailBehavior)
    }

    fn parse_behavior(&self, value: Option<&serde_json::Value>) -> Result<Behavior> {
        let behavior = match value {
            Some(value) => serde_json::from_value::<TestAsyncLateFailBehavior>(value.clone())?,
            None => TestAsyncLateFailBehavior {
                delay_ms: 0,
                succeed_first: default_one(),
                text: default_once(),
            },
        };
        Ok(Behavior::Async(Arc::new(TestAsyncLateFailCompiler {
            delay: Duration::from_millis(behavior.delay_ms),
            succeed_first: behavior.succeed_first,
            text: behavior.text,
            attempts: AtomicU64::new(0),
        })))
    }
}

struct TestAsyncLateFailCompiler {
    delay: Duration,
    succeed_first: u64,
    text: String,
    attempts: AtomicU64,
}

impl AsyncSegmentBehavior for TestAsyncLateFailCompiler {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(format!(
            "__test_async_late_fail:{}:{}:{}:{}",
            context.cwd.display(),
            self.text,
            self.delay.as_millis(),
            self.succeed_first
        ))
    }

    fn refresh(&self, _: &RenderContext, _: Option<&AsyncEntry>) -> Refresh {
        Refresh::Run
    }

    fn compute(
        &self,
        context: &RenderContext,
        cancel: &CancelToken,
    ) -> Result<Option<SegmentOutput>> {
        wait_for_gate(context, cancel)?;
        sleep_or_cancel(self.delay, cancel)?;
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        if attempt > self.succeed_first {
            bail!("__test_async_late_fail: attempt {attempt} fails");
        }
        Ok(Some(output_text(format!(
            "{}#{attempt}@{}",
            self.text,
            context.cwd.display()
        ))))
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}
