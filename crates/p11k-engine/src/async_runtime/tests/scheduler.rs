use super::*;

#[test]
fn a_key_change_cancels_the_old_computation_and_drops_its_result() {
    let mut runtime = AsyncRuntime::new().expect("runtime");
    let concrete = BlockingBehavior::new(true);
    let behavior: Arc<dyn AsyncSegmentBehavior> = concrete.clone();
    let id = behavior_id(&behavior);
    let slow = RenderContext::new("/slow", crate::shell::Shell::Zsh, 80, 24);
    let fast = RenderContext::new("/fast", crate::shell::Shell::Zsh, 80, 24);

    runtime.plan_behaviors(vec![(id, behavior.clone())], &slow);
    wait_until(
        || concrete.started.load(Ordering::SeqCst),
        Duration::from_secs(2),
    );
    // A pending entry has no completed value in either view; the header sees Pending while
    // the input view stays empty.
    let header = runtime.cache().view(id, AsyncTarget::Header);
    assert_eq!(header.state, Some(AsyncState::Pending));
    assert!(header.completed.is_none());
    let input = runtime.cache().view(id, AsyncTarget::Input);
    assert_eq!(input.state, None);
    assert!(input.completed.is_none());

    runtime.plan_behaviors(vec![(id, behavior.clone())], &fast);
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(id, AsyncTarget::Header))
                .is_some_and(|value| value == "done@/fast")
        },
        Duration::from_secs(2),
    );
    assert!(
        concrete.cancel_seen.load(Ordering::SeqCst),
        "the old computation was not cancelled when the key changed"
    );
    let header = runtime.cache().view(id, AsyncTarget::Header);
    assert_eq!(header.state, Some(AsyncState::Ready));
    assert_eq!(text(header).as_deref(), Some("done@/fast"));
    let input = runtime.cache().view(id, AsyncTarget::Input);
    assert_eq!(input.state, None);
    assert_eq!(text(input).as_deref(), Some("done@/fast"));
    // `Run` returned after a result does not schedule an immediate retry or a timer.
    assert!(runtime.next_timeout(true).is_none());
}

#[test]
fn a_failed_result_is_hidden_in_both_views() {
    let mut runtime = AsyncRuntime::new().expect("runtime");
    let behavior: Arc<dyn AsyncSegmentBehavior> = Arc::new(FailBehavior);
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
    assert!(header.completed.is_none());
    let input = runtime.cache().view(id, AsyncTarget::Input);
    assert_eq!(input.state, None);
    assert!(input.completed.is_none());
}

#[test]
fn a_ttl_schedules_a_deadline_and_fires_a_new_computation() {
    let mut runtime = AsyncRuntime::new().expect("runtime");
    let concrete = Arc::new(TtlBehavior {
        ttl: Duration::from_millis(500),
        attempts: AtomicU64::new(0),
    });
    let behavior: Arc<dyn AsyncSegmentBehavior> = concrete.clone();
    let id = behavior_id(&behavior);
    let context = RenderContext::new("/work", crate::shell::Shell::Zsh, 80, 24);

    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(id, AsyncTarget::Header))
                .is_some_and(|value| value == "tick#1@/work")
        },
        Duration::from_secs(2),
    );
    assert!(
        runtime.next_timeout(true).is_some(),
        "the TTL did not schedule a deadline"
    );
    assert!(runtime.next_timeout(false).is_none());
    assert!(!runtime.fire_due(&context), "the deadline fired too early");

    thread::sleep(Duration::from_millis(600));
    assert!(runtime.fire_due(&context), "the deadline did not fire");
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(id, AsyncTarget::Header))
                .is_some_and(|value| value == "tick#2@/work")
        },
        Duration::from_secs(2),
    );
    assert_eq!(concrete.attempts.load(Ordering::SeqCst), 2);
}

#[test]
fn pending_refresh_keeps_the_completed_result_until_failure_clears_it() {
    let mut runtime = AsyncRuntime::new().expect("runtime");
    let behavior: Arc<dyn AsyncSegmentBehavior> = Arc::new(LateFailBehavior {
        attempts: AtomicU64::new(0),
    });
    let id = behavior_id(&behavior);
    let context = RenderContext::new("/work", crate::shell::Shell::Zsh, 80, 24);
    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(id, AsyncTarget::Input)).as_deref() == Some("first")
        },
        Duration::from_secs(2),
    );
    // A second plan starts a refresh for the same key; the old completed result stays
    // available to the input-row view while the attempt is pending.
    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    let header = runtime.cache().view(id, AsyncTarget::Header);
    assert_eq!(header.state, Some(AsyncState::Pending));
    assert_eq!(text(header).as_deref(), Some("first"));
    let input = runtime.cache().view(id, AsyncTarget::Input);
    assert_eq!(input.state, None);
    assert_eq!(text(input).as_deref(), Some("first"));
    wait_until(
        || {
            runtime.apply_completions();
            runtime.cache().view(id, AsyncTarget::Header).state == Some(AsyncState::Failed)
        },
        Duration::from_secs(2),
    );
    assert!(runtime.cache().failed(id));
    assert!(
        runtime
            .cache()
            .view(id, AsyncTarget::Input)
            .completed
            .is_none()
    );
}

#[cfg(not(feature = "test-segments"))]
#[test]
fn a_config_with_a_test_segment_is_rejected_without_the_feature() {
    use crate::config::raw::ThemeFile;
    let theme: ThemeFile = toml::from_str(
        r#"
                version = 1
                [layout]
                left = [[{ segment = "__test_async" }]]
                right = []
                [segments.__test_async.behavior]
                text = "x"
            "#,
    )
    .expect("theme parses");
    assert!(theme.compile().is_err());
}

#[cfg(feature = "test-segments")]
#[test]
fn shared_layout_instances_share_a_behavior_and_overrides_are_separate() {
    use crate::config::raw::ThemeFile;
    let shared: ThemeFile = toml::from_str(
        r#"
                version = 1
                [layout]
                left = [[{ segment = "__test_async" }]]
                right = []
                [layout.input]
                left = [[{ segment = "__test_async" }]]
                right = []
                [segments.__test_async.behavior]
                text = "shared"
            "#,
    )
    .expect("shared theme parses");
    let shared = shared.compile().expect("shared theme compiles");
    assert_eq!(async_behaviors(&shared).len(), 1);

    let overridden: ThemeFile = toml::from_str(
        r#"
                version = 1
                [layout]
                left = [[{ segment = "__test_async" }]]
                right = []
                [layout.input]
                left = [[{ segment = "__test_async", behavior = { text = "override" } }]]
                right = []
                [segments.__test_async.behavior]
                text = "shared"
            "#,
    )
    .expect("overridden theme parses");
    let overridden = overridden.compile().expect("overridden theme compiles");
    assert_eq!(async_behaviors(&overridden).len(), 2);
}

#[test]
fn a_past_deadline_during_planning_runs_immediately() {
    let mut runtime = AsyncRuntime::new().expect("runtime");
    let behavior: Arc<dyn AsyncSegmentBehavior> = Arc::new(PastDeadlineBehavior {
        attempts: AtomicU64::new(0),
    });
    let id = behavior_id(&behavior);
    let context = RenderContext::new("/work", crate::shell::Shell::Zsh, 80, 24);
    // The first plan has no cached entry and runs normally; the cached result then makes
    // `refresh` return a past deadline, which a second plan must start immediately.
    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(id, AsyncTarget::Header)).as_deref() == Some("past#1")
        },
        Duration::from_secs(2),
    );
    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(id, AsyncTarget::Header)).as_deref() == Some("past#2")
        },
        Duration::from_secs(2),
    );
}

#[test]
fn a_keep_policy_does_not_recompute_or_schedule_a_deadline() {
    let mut runtime = AsyncRuntime::new().expect("runtime");
    let concrete = Arc::new(KeepBehavior {
        attempts: AtomicU64::new(0),
    });
    let behavior: Arc<dyn AsyncSegmentBehavior> = concrete.clone();
    let id = behavior_id(&behavior);
    let context = RenderContext::new("/work", crate::shell::Shell::Zsh, 80, 24);
    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    wait_until(
        || {
            runtime.apply_completions();
            runtime.cache().view(id, AsyncTarget::Header).state == Some(AsyncState::Ready)
        },
        Duration::from_secs(2),
    );
    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    assert!(runtime.next_timeout(true).is_none());
    assert!(!runtime.fire_due(&context));
    thread::sleep(Duration::from_millis(25));
    assert_eq!(concrete.attempts.load(Ordering::SeqCst), 1);
}

#[test]
fn a_timer_replans_the_key_before_computing() {
    let mut runtime = AsyncRuntime::new().expect("runtime");
    let version = Arc::new(AtomicU64::new(0));
    let concrete = Arc::new(KeyedTimerBehavior {
        ttl: Duration::from_millis(25),
        version: Arc::clone(&version),
        attempts: AtomicU64::new(0),
    });
    let behavior: Arc<dyn AsyncSegmentBehavior> = concrete.clone();
    let id = behavior_id(&behavior);
    let context = RenderContext::new("/work", crate::shell::Shell::Zsh, 80, 24);
    runtime.plan_behaviors(vec![(id, behavior.clone())], &context);
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(id, AsyncTarget::Header)).as_deref() == Some("k0#1")
        },
        Duration::from_secs(2),
    );
    thread::sleep(Duration::from_millis(40));
    // An input changed while the prompt was idle; the deadline replans the key rather than
    // computing the stale one.
    version.store(1, Ordering::SeqCst);
    assert!(runtime.fire_due(&context), "the deadline did not fire");
    wait_until(
        || {
            runtime.apply_completions();
            text(runtime.cache().view(id, AsyncTarget::Header)).as_deref() == Some("k1#2")
        },
        Duration::from_secs(2),
    );
}

#[test]
fn a_compute_panic_becomes_a_failed_result() {
    let mut runtime = AsyncRuntime::new().expect("runtime");
    let behavior: Arc<dyn AsyncSegmentBehavior> = Arc::new(PanicBehavior);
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
    assert!(runtime.cache().failed(id));
}
