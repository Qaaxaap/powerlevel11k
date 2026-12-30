use super::*;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::segments::{
    AsyncEntry, AsyncKey, AsyncSegmentBehavior, AsyncState, AsyncView, CancelToken, Refresh,
    RenderContext, SegmentOutput, SegmentSpan,
};

mod scheduler;
mod worker;

fn output(text: &str) -> Option<SegmentOutput> {
    Some(SegmentOutput {
        spans: vec![SegmentSpan {
            text: text.to_owned(),
            role: None,
            icon: None,
        }],
        states: Vec::new(),
        variables: BTreeMap::new(),
        icon: None,
        placeholder: false,
        override_content: false,
    })
}

fn text(view: AsyncView<'_>) -> Option<String> {
    view.completed
        .map(|output| output.spans.iter().map(|span| span.text.as_str()).collect())
}

fn no_cancel(delay: Duration, cancel: &CancelToken) -> Result<()> {
    let deadline = Instant::now() + delay;
    while Instant::now() < deadline {
        if cancel.is_cancelled() {
            anyhow::bail!("cancelled");
        }
        thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

/// Blocks on the slow key until cancelled; every other key completes after a short delay.
struct BlockingBehavior {
    started: AtomicBool,
    cancel_seen: AtomicBool,
    slow: bool,
}

impl BlockingBehavior {
    fn new(slow: bool) -> Arc<Self> {
        Arc::new(Self {
            started: AtomicBool::new(false),
            cancel_seen: AtomicBool::new(false),
            slow,
        })
    }
}

impl AsyncSegmentBehavior for BlockingBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(context.cwd.display().to_string())
    }

    fn refresh(&self, _: &RenderContext, _: Option<&AsyncEntry>) -> Refresh {
        Refresh::Run
    }

    fn compute(
        &self,
        context: &RenderContext,
        cancel: &CancelToken,
    ) -> Result<Option<SegmentOutput>> {
        if self.slow && context.cwd.ends_with("/slow") {
            self.started.store(true, Ordering::SeqCst);
            while !cancel.is_cancelled() {
                thread::sleep(Duration::from_millis(2));
            }
            self.cancel_seen.store(true, Ordering::SeqCst);
            anyhow::bail!("cancelled");
        }
        no_cancel(Duration::from_millis(10), cancel)?;
        Ok(output(&format!("done@{}", context.cwd.display())))
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}

struct FailBehavior;

impl AsyncSegmentBehavior for FailBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(context.cwd.display().to_string())
    }

    fn refresh(&self, _: &RenderContext, _: Option<&AsyncEntry>) -> Refresh {
        Refresh::Run
    }

    fn compute(&self, _: &RenderContext, _: &CancelToken) -> Result<Option<SegmentOutput>> {
        anyhow::bail!("required failure")
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}

struct TtlBehavior {
    ttl: Duration,
    attempts: AtomicU64,
}

impl TtlBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(context.cwd.display().to_string())
    }
}

impl AsyncSegmentBehavior for TtlBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        self.key(context)
    }

    fn refresh(&self, _: &RenderContext, cached: Option<&AsyncEntry>) -> Refresh {
        let Some(entry) = cached else {
            return Refresh::Run;
        };
        let Some(completed_at) = entry.completed_at else {
            return Refresh::Run;
        };
        let deadline = completed_at + self.ttl;
        if deadline > Instant::now() {
            Refresh::RunAt(deadline)
        } else {
            Refresh::Run
        }
    }

    fn compute(&self, context: &RenderContext, _: &CancelToken) -> Result<Option<SegmentOutput>> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(output(&format!("tick#{attempt}@{}", context.cwd.display())))
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}

fn wait_until(mut predicate: impl FnMut() -> bool, timeout: Duration) {
    let start = Instant::now();
    while !predicate() {
        assert!(
            start.elapsed() < timeout,
            "condition was not met within {timeout:?}"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

struct PanicBehavior;

impl AsyncSegmentBehavior for PanicBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(context.cwd.display().to_string())
    }

    fn refresh(&self, _: &RenderContext, _: Option<&AsyncEntry>) -> Refresh {
        Refresh::Run
    }

    fn compute(&self, _: &RenderContext, _: &CancelToken) -> Result<Option<SegmentOutput>> {
        panic!("injected worker panic")
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}

struct KeepBehavior {
    attempts: AtomicU64,
}

impl AsyncSegmentBehavior for KeepBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(context.cwd.display().to_string())
    }

    fn refresh(&self, _: &RenderContext, cached: Option<&AsyncEntry>) -> Refresh {
        if cached.is_some() {
            Refresh::Keep
        } else {
            Refresh::Run
        }
    }

    fn compute(&self, _: &RenderContext, _: &CancelToken) -> Result<Option<SegmentOutput>> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(output(&format!("keep#{attempt}")))
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}

/// Timer behavior whose key includes an external version; changing the version while idle
/// must invalidate the cached result when the deadline is replanned.
struct KeyedTimerBehavior {
    ttl: Duration,
    version: Arc<AtomicU64>,
    attempts: AtomicU64,
}

impl AsyncSegmentBehavior for KeyedTimerBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(format!(
            "{}#{}",
            context.cwd.display(),
            self.version.load(Ordering::SeqCst)
        ))
    }

    fn refresh(&self, _: &RenderContext, cached: Option<&AsyncEntry>) -> Refresh {
        let Some(entry) = cached else {
            return Refresh::Run;
        };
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

    fn compute(&self, _: &RenderContext, _: &CancelToken) -> Result<Option<SegmentOutput>> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(output(&format!(
            "k{}#{}",
            self.version.load(Ordering::SeqCst),
            attempt
        )))
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}

struct GateBehavior {
    started: AtomicBool,
    release: AtomicBool,
    gate: bool,
}

impl AsyncSegmentBehavior for GateBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(context.cwd.display().to_string())
    }

    fn refresh(&self, _: &RenderContext, _: Option<&AsyncEntry>) -> Refresh {
        Refresh::Run
    }

    fn compute(&self, _: &RenderContext, cancel: &CancelToken) -> Result<Option<SegmentOutput>> {
        if self.gate {
            self.started.store(true, Ordering::SeqCst);
            while !self.release.load(Ordering::SeqCst) && !cancel.is_cancelled() {
                thread::sleep(Duration::from_millis(2));
            }
            Ok(output("gate"))
        } else {
            no_cancel(Duration::from_millis(5), cancel)?;
            Ok(output("fast"))
        }
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}

struct PastDeadlineBehavior {
    attempts: AtomicU64,
}

impl AsyncSegmentBehavior for PastDeadlineBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(context.cwd.display().to_string())
    }

    fn refresh(&self, _: &RenderContext, _: Option<&AsyncEntry>) -> Refresh {
        Refresh::RunAt(Instant::now() - Duration::from_secs(1))
    }

    fn compute(&self, _: &RenderContext, _: &CancelToken) -> Result<Option<SegmentOutput>> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(output(&format!("past#{attempt}")))
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}

struct JoinBehavior {
    started: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
}

impl AsyncSegmentBehavior for JoinBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(context.cwd.display().to_string())
    }

    fn refresh(&self, _: &RenderContext, _: Option<&AsyncEntry>) -> Refresh {
        Refresh::Run
    }

    fn compute(&self, _: &RenderContext, cancel: &CancelToken) -> Result<Option<SegmentOutput>> {
        self.started.store(true, Ordering::SeqCst);
        while !cancel.is_cancelled() {
            thread::sleep(Duration::from_millis(2));
        }
        // Leave a visible gap after cancellation so a runtime that drops without joining
        // returns before this flag is set.
        thread::sleep(Duration::from_millis(40));
        self.finished.store(true, Ordering::SeqCst);
        anyhow::bail!("cancelled")
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}

fn fail_spawn(
    _: BehaviorId,
    _: Arc<dyn AsyncSegmentBehavior>,
    _: Sender<WorkerResult>,
    _: Arc<OwnedFd>,
    _: Duration,
) -> Result<WorkerHandle> {
    anyhow::bail!("injected worker spawn failure")
}

struct LateFailBehavior {
    attempts: AtomicU64,
}

impl AsyncSegmentBehavior for LateFailBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(context.cwd.display().to_string())
    }

    fn refresh(&self, _: &RenderContext, _: Option<&AsyncEntry>) -> Refresh {
        Refresh::Run
    }

    fn compute(&self, _: &RenderContext, _: &CancelToken) -> Result<Option<SegmentOutput>> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        if attempt == 1 {
            Ok(output("first"))
        } else {
            anyhow::bail!("late failure")
        }
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}
