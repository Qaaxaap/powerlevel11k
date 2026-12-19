use super::*;

#[test]
fn a_worker_spawn_failure_hides_the_segment_and_clears_the_deadline() {
    let mut runtime = AsyncRuntime::new().expect("runtime");
    runtime.spawn_worker = fail_spawn;
    let behavior: Arc<dyn AsyncSegmentBehavior> = Arc::new(KeepBehavior {
        attempts: AtomicU64::new(0),
    });
    let id = behavior_id(&behavior);
    let context = RenderContext::new("/work", crate::shell::Shell::Zsh, 80, 24);
    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    wait_until(
        || {
            runtime.apply_completions();
            runtime.cache().view(id, AsyncTarget::Header).state == Some(AsyncState::Failed)
        },
        Duration::from_secs(2),
    );
    let header = runtime.cache().view(id, AsyncTarget::Header);
    assert_eq!(header.state, Some(AsyncState::Failed));
    assert!(runtime.next_timeout(true).is_none());
    assert!(!runtime.fire_due(&context));
}

#[test]
fn two_behaviors_run_on_independent_workers() {
    let mut runtime = AsyncRuntime::new().expect("runtime");
    let gate = Arc::new(GateBehavior {
        started: AtomicBool::new(false),
        release: AtomicBool::new(false),
        gate: true,
    });
    let fast = Arc::new(GateBehavior {
        started: AtomicBool::new(false),
        release: AtomicBool::new(true),
        gate: false,
    });
    let gate_behavior: Arc<dyn AsyncSegmentBehavior> = gate.clone();
    let fast_behavior: Arc<dyn AsyncSegmentBehavior> = fast.clone();
    let gate_id = behavior_id(&gate_behavior);
    let fast_id = behavior_id(&fast_behavior);
    let context = RenderContext::new("/work", crate::shell::Shell::Zsh, 80, 24);
    runtime.plan_behaviors(
        vec![
            (gate_id, gate_behavior.clone()),
            (fast_id, fast_behavior.clone()),
        ],
        &context,
    );
    wait_until(
        || gate.started.load(Ordering::SeqCst),
        Duration::from_secs(2),
    );
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(fast_id, AsyncTarget::Header)).as_deref() == Some("fast")
        },
        Duration::from_secs(2),
    );
    let gate_view = runtime.cache().view(gate_id, AsyncTarget::Header);
    assert_eq!(
        gate_view.state,
        Some(AsyncState::Pending),
        "the blocked behavior finished too early"
    );
    gate.release.store(true, Ordering::SeqCst);
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(gate_id, AsyncTarget::Header)).as_deref() == Some("gate")
        },
        Duration::from_secs(2),
    );
}

#[test]
fn idle_workers_exit_are_reaped_and_respawn_for_timers_and_prompts() {
    let mut runtime = AsyncRuntime::new().expect("runtime");
    runtime.idle_timeout = Duration::from_millis(25);
    let concrete = Arc::new(TtlBehavior {
        ttl: Duration::from_millis(80),
        attempts: AtomicU64::new(0),
    });
    let behavior: Arc<dyn AsyncSegmentBehavior> = concrete.clone();
    let id = behavior_id(&behavior);
    let context = RenderContext::new("/work", crate::shell::Shell::Zsh, 80, 24);
    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(id, AsyncTarget::Header)).as_deref() == Some("tick#1@/work")
        },
        Duration::from_secs(2),
    );
    let exited = |runtime: &AsyncRuntime| {
        runtime
            .slots
            .get(&id)
            .and_then(|slot| slot.worker.as_ref())
            .is_some_and(WorkerHandle::is_exited)
    };
    wait_until(|| exited(&runtime), Duration::from_secs(2));
    runtime.reap_exited_workers();
    assert!(
        runtime
            .slots
            .get(&id)
            .and_then(|slot| slot.worker.as_ref())
            .is_none(),
        "an exited idle worker was not reaped"
    );

    // The TTL timer fires after the worker exited; the job must start a fresh worker.
    thread::sleep(Duration::from_millis(100));
    assert!(
        runtime.fire_due(&context),
        "the due timer did not start a job"
    );
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(id, AsyncTarget::Header)).as_deref() == Some("tick#2@/work")
        },
        Duration::from_secs(2),
    );
    assert_eq!(concrete.attempts.load(Ordering::SeqCst), 2);

    // A prompt plan after another idle exit also spawns a fresh worker.
    wait_until(|| exited(&runtime), Duration::from_secs(2));
    runtime.reap_exited_workers();
    thread::sleep(Duration::from_millis(100));
    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(id, AsyncTarget::Header)).as_deref() == Some("tick#3@/work")
        },
        Duration::from_secs(2),
    );
    assert_eq!(concrete.attempts.load(Ordering::SeqCst), 3);
}

#[test]
fn shutdown_cancels_and_joins_a_running_worker() {
    let started = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicBool::new(false));
    let behavior: Arc<dyn AsyncSegmentBehavior> = Arc::new(JoinBehavior {
        started: Arc::clone(&started),
        finished: Arc::clone(&finished),
    });
    let id = behavior_id(&behavior);
    let context = RenderContext::new("/work", crate::shell::Shell::Zsh, 80, 24);
    let mut runtime = AsyncRuntime::new().expect("runtime");
    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    wait_until(|| started.load(Ordering::SeqCst), Duration::from_secs(2));
    assert!(!finished.load(Ordering::SeqCst));
    drop(runtime);
    assert!(
        finished.load(Ordering::SeqCst),
        "runtime shutdown returned before joining the worker"
    );
}

struct StuckBehavior {
    started: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
}

impl AsyncSegmentBehavior for StuckBehavior {
    fn key(&self, context: &RenderContext) -> AsyncKey {
        AsyncKey::new(context.cwd.display().to_string())
    }

    fn refresh(&self, _: &RenderContext, _: Option<&AsyncEntry>) -> Refresh {
        Refresh::Run
    }

    fn compute(&self, _: &RenderContext, _: &CancelToken) -> Result<Option<SegmentOutput>> {
        self.started.store(true, Ordering::SeqCst);
        while !self.release.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(2));
        }
        self.finished.store(true, Ordering::SeqCst);
        anyhow::bail!("released")
    }

    fn render(&self, _: &RenderContext, view: AsyncView<'_>) -> Result<Option<SegmentOutput>> {
        Ok(view.completed.cloned())
    }
}

#[test]
fn bounded_shutdown_detaches_a_worker_inside_compute() {
    let started = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicBool::new(false));
    let behavior: Arc<dyn AsyncSegmentBehavior> = Arc::new(StuckBehavior {
        started: Arc::clone(&started),
        release: Arc::clone(&release),
        finished: Arc::clone(&finished),
    });
    let id = behavior_id(&behavior);
    let context = RenderContext::new("/work", crate::shell::Shell::Zsh, 80, 24);
    let mut runtime = AsyncRuntime::new().expect("runtime");
    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    wait_until(|| started.load(Ordering::SeqCst), Duration::from_secs(2));
    let before = Instant::now();
    runtime.shutdown_with_grace(Duration::from_millis(40));
    assert!(
        before.elapsed() < Duration::from_secs(1),
        "bounded shutdown waited too long for a stuck worker"
    );
    assert!(
        !finished.load(Ordering::SeqCst),
        "the stuck worker should still be in compute"
    );
    release.store(true, Ordering::SeqCst);
    wait_until(|| finished.load(Ordering::SeqCst), Duration::from_secs(2));
    drop(runtime);
}
