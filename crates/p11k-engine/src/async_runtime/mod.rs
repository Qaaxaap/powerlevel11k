//! Asynchronous segment execution.
//!
//! Each asynchronous behavior instance owns one lazily-created worker thread. The worker runs at
//! most one computation at a time and keeps only the newest pending request, so a burst of prompts
//! cannot create a burst of threads or duplicate work. The main event loop owns the cache, refresh
//! deadlines and repaint decisions; workers only compute and report.
//!
//! Workers are created lazily and reused while a behavior is active. A worker with no pending job
//! exits after [`worker::IDLE_WORKER_TIMEOUT`], wakes the engine, and is reaped and joined; the
//! next job starts a fresh worker. Shutdown cancels pending jobs, closes workers and waits a
//! bounded grace for them to return; a worker still blocked after the grace is detached with a
//! warning. Normal exit and SIGTERM call shutdown before `process::exit`; error paths use `Drop`.
//!
//! Cancellation is cooperative: changing the key cancels the previous computation and submits the
//! new one. A computation that ignores cancellation delays the next request for that behavior;
//! shutdown waits only a bounded grace and then detaches the worker. Computations must be bounded,
//! must kill external processes on cancellation, and network calls must carry their own timeouts.
//!
//! The runtime has no hard compute timeout. A worker stuck in a blocking or uninterruptible system
//! call (SSHFS metadata, a stalled network mount, D-state waits) stays pending and keeps the newest
//! queued job waiting; it cannot observe cancellation, and its idle reclamation never starts. Other
//! behaviors and the prompt remain usable because each behavior has its own worker. Segments own
//! the safety boundary: bound the work, isolate calls that can hang in killable subprocesses or
//! clients with timeouts, and kill external children on cancellation. A child must not outlive the
//! engine on normal shutdown; abrupt process death needs platform child-death handling. Normal
//! exit and error-path drops both use the bounded shutdown, so a stuck compute delays exit by at
//! most the grace before the worker is detached.

use std::collections::BTreeMap;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use anyhow::Result;
use rustix::io::Errno;

use crate::pipe::nonblocking_pipe;

use crate::config::compile::CompiledTheme;
use crate::segments::{
    AsyncEntry, AsyncKey, AsyncSegmentBehavior, AsyncState, CancelToken, Refresh, RenderContext,
};

mod cache;
#[cfg(test)]
mod tests;
mod worker;

pub(crate) use cache::{AsyncCache, AsyncTarget, BehaviorId, async_behaviors, behavior_id};
use worker::{IDLE_WORKER_TIMEOUT, Job, SpawnWorker, WorkerHandle, WorkerResult};

/// Time granted to cooperative workers to finish during shutdown before they are detached.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

struct Slot {
    behavior: Arc<dyn AsyncSegmentBehavior>,
    worker: Option<WorkerHandle>,
    key: Option<AsyncKey>,
    context: Option<RenderContext>,
    next_job: u64,
    job: Option<u64>,
    cancel: Option<CancelToken>,
    deadline: Option<Instant>,
}

pub(crate) struct AsyncRuntime {
    cache: AsyncCache,
    slots: BTreeMap<BehaviorId, Slot>,
    results_tx: Sender<WorkerResult>,
    results_rx: Receiver<WorkerResult>,
    wake_read: OwnedFd,
    wake_write: Arc<OwnedFd>,
    spawn_worker: SpawnWorker,
    idle_timeout: Duration,
}

impl AsyncRuntime {
    pub(crate) fn new() -> Result<Self> {
        let (wake_read, wake_write) = nonblocking_pipe()?;
        let (results_tx, results_rx) = mpsc::channel();
        Ok(Self {
            cache: AsyncCache::default(),
            slots: BTreeMap::new(),
            results_tx,
            results_rx,
            wake_read,
            wake_write: Arc::new(wake_write),
            spawn_worker: WorkerHandle::spawn,
            idle_timeout: IDLE_WORKER_TIMEOUT,
        })
    }

    pub(crate) fn cache(&self) -> &AsyncCache {
        &self.cache
    }

    pub(crate) fn wake_fd(&self) -> &OwnedFd {
        &self.wake_read
    }

    pub(crate) fn drain_wake(&self) -> Result<()> {
        let mut buffer = [0u8; 64];
        loop {
            match rustix::io::read(&self.wake_read, &mut buffer) {
                Ok(0) => return Ok(()),
                Ok(_) => {}
                Err(Errno::AGAIN) => return Ok(()),
                Err(Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// Refresh the plan for the current prompt. Called before rendering so the first paint sees
    /// pending/loading states. A new key invalidates the cache and cancels the old computation;
    /// `refresh` decides whether an existing key recomputes, waits for a deadline, or stays.
    pub(crate) fn plan(&mut self, theme: &CompiledTheme, context: &RenderContext) {
        let behaviors = async_behaviors(theme);
        self.plan_behaviors(behaviors, context);
    }

    fn plan_behaviors(
        &mut self,
        behaviors: Vec<(BehaviorId, Arc<dyn AsyncSegmentBehavior>)>,
        context: &RenderContext,
    ) {
        let now = Instant::now();
        for (id, behavior) in behaviors {
            let key = behavior.key(context);
            self.slots.entry(id).or_insert_with(|| Slot {
                behavior: Arc::clone(&behavior),
                worker: None,
                key: None,
                context: None,
                next_job: 0,
                job: None,
                cancel: None,
                deadline: None,
            });

            if let Some(slot) = self.slots.get_mut(&id) {
                slot.context = Some(context.clone());
            }
            let key_changed = self
                .slots
                .get(&id)
                .and_then(|slot| slot.key.as_ref())
                .is_none_or(|current| current != &key);
            if key_changed {
                if let Some(slot) = self.slots.get_mut(&id) {
                    if let Some(cancel) = slot.cancel.take() {
                        cancel.cancel();
                    }
                    slot.key = Some(key.clone());
                    slot.context = Some(context.clone());
                    slot.job = None;
                    slot.deadline = None;
                }
                let _ = self.start_job(id, key, context);
                continue;
            }

            let pending = self.slots.get(&id).is_some_and(|slot| slot.job.is_some());
            if pending {
                if let Some(slot) = self.slots.get_mut(&id) {
                    slot.context = Some(context.clone());
                }
                continue;
            }

            let refresh = {
                let slot = self
                    .slots
                    .get(&id)
                    .expect("slot was created for every async behavior");
                let cached = self.cache.entry(id);
                if cached.is_none() {
                    Refresh::Run
                } else {
                    slot.behavior.refresh(context, cached)
                }
            };
            match refresh {
                Refresh::Keep => {
                    if let Some(slot) = self.slots.get_mut(&id) {
                        slot.deadline = None;
                    }
                }
                Refresh::Run => {
                    let _ = self.start_job(id, key, context);
                }
                Refresh::RunAt(deadline) if deadline <= now => {
                    let _ = self.start_job(id, key, context);
                }
                Refresh::RunAt(deadline) => {
                    if let Some(slot) = self.slots.get_mut(&id) {
                        slot.deadline = Some(deadline);
                    }
                }
            }
        }
    }

    /// Re-plan behaviors whose refresh deadline has arrived. Only called while the prompt is
    /// idle, so a timer never computes against a directory that a running command is changing.
    ///
    /// A due behavior recomputes its key with the current context. A changed key invalidates the
    /// cache and starts a new computation; an unchanged key asks `refresh` again, which may start
    /// now, schedule another deadline, or keep the result. Returns true when the cache changed
    /// and the caller should repaint.
    pub(crate) fn fire_due(&mut self, context: &RenderContext) -> bool {
        let now = Instant::now();
        let due: Vec<BehaviorId> = self
            .slots
            .iter()
            .filter(|(_, slot)| {
                slot.job.is_none()
                    && slot.deadline.is_some_and(|deadline| deadline <= now)
                    && slot.key.is_some()
            })
            .map(|(id, _)| *id)
            .collect();
        let mut changed = false;
        for id in due {
            let (behavior, old_key) = {
                let Some(slot) = self.slots.get(&id) else {
                    continue;
                };
                (Arc::clone(&slot.behavior), slot.key.clone())
            };
            let key = behavior.key(context);
            let key_changed = old_key.as_ref() != Some(&key);
            if key_changed {
                if let Some(slot) = self.slots.get_mut(&id) {
                    if let Some(cancel) = slot.cancel.take() {
                        cancel.cancel();
                    }
                    slot.key = Some(key.clone());
                    slot.context = Some(context.clone());
                    slot.job = None;
                    slot.deadline = None;
                }
                changed |= self.start_job(id, key, context);
                continue;
            }
            if let Some(slot) = self.slots.get_mut(&id) {
                slot.context = Some(context.clone());
            }
            let refresh = {
                let cached = self.cache.entry(id);
                if cached.is_none() {
                    Refresh::Run
                } else {
                    behavior.refresh(context, cached)
                }
            };
            match refresh {
                Refresh::Keep => {
                    if let Some(slot) = self.slots.get_mut(&id) {
                        slot.deadline = None;
                    }
                }
                Refresh::Run => changed |= self.start_job(id, key, context),
                Refresh::RunAt(deadline) if deadline <= now => {
                    changed |= self.start_job(id, key, context);
                }
                Refresh::RunAt(deadline) => {
                    if let Some(slot) = self.slots.get_mut(&id) {
                        slot.deadline = Some(deadline);
                    }
                }
            }
        }
        changed
    }

    /// Time until the next deadline when the prompt is idle. The event loop passes this as the
    /// poll timeout; while a command runs, timers wait for the next prompt.
    pub(crate) fn next_timeout(&self, at_prompt: bool) -> Option<Duration> {
        if !at_prompt {
            return None;
        }
        let now = Instant::now();
        self.slots
            .values()
            .filter_map(|slot| slot.deadline)
            .map(|deadline| deadline.saturating_duration_since(now))
            .min()
    }

    /// Reap workers that exited after their idle timeout. An idle exit wakes the event loop, so
    /// this normally runs soon after the thread ends; it also joins a worker that already exited
    /// before a new job reuses the slot.
    pub(crate) fn reap_exited_workers(&mut self) {
        let exited: Vec<BehaviorId> = self
            .slots
            .iter()
            .filter_map(|(id, slot)| {
                slot.worker
                    .as_ref()
                    .is_some_and(WorkerHandle::is_exited)
                    .then_some(*id)
            })
            .collect();
        for id in exited {
            self.reap_worker(id);
        }
    }

    fn reap_worker(&mut self, id: BehaviorId) {
        let exited = self
            .slots
            .get(&id)
            .is_some_and(|slot| slot.worker.as_ref().is_some_and(WorkerHandle::is_exited));
        if exited
            && let Some(slot) = self.slots.get_mut(&id)
            && let Some(worker) = slot.worker.take()
        {
            worker.shutdown();
        }
    }

    /// Submit a job for `key`, returning true when the visible cache changed. A worker that
    /// cannot start is treated as a failed computation; its deadline is cleared so a timer cannot
    /// spin on an unstartable worker.
    fn start_job(&mut self, id: BehaviorId, key: AsyncKey, context: &RenderContext) -> bool {
        let behavior = match self.slots.get(&id) {
            Some(slot) => Arc::clone(&slot.behavior),
            None => return false,
        };
        if let Some(slot) = self.slots.get_mut(&id) {
            slot.deadline = None;
        }
        let job_id = {
            let slot = self.slots.get_mut(&id).expect("slot exists");
            slot.next_job = slot.next_job.wrapping_add(1).max(1);
            let job_id = slot.next_job;
            if let Some(old) = slot.cancel.replace(CancelToken::new()) {
                old.cancel();
            }
            slot.job = Some(job_id);
            slot.key = Some(key.clone());
            slot.context = Some(context.clone());
            slot.deadline = None;
            job_id
        };
        self.cache.set_pending(id, key.clone());
        let cancel = self
            .slots
            .get(&id)
            .and_then(|slot| slot.cancel.clone())
            .expect("a cancellation token was installed");
        let mut job = Job {
            id: job_id,
            key,
            context: context.clone(),
            cancel,
        };
        loop {
            self.reap_worker(id);
            let worker_missing = self
                .slots
                .get(&id)
                .is_some_and(|slot| slot.worker.is_none());
            if worker_missing {
                match (self.spawn_worker)(
                    id,
                    Arc::clone(&behavior),
                    self.results_tx.clone(),
                    Arc::clone(&self.wake_write),
                    self.idle_timeout,
                ) {
                    Ok(worker) => {
                        if let Some(slot) = self.slots.get_mut(&id) {
                            slot.worker = Some(worker);
                        }
                    }
                    Err(error) => {
                        log::warn!("async segment worker failed to start: {error:#}");
                        if let Some(slot) = self.slots.get_mut(&id) {
                            slot.job = None;
                            slot.cancel = None;
                            slot.deadline = None;
                        }
                        self.cache.set_failed(id, job.key.clone());
                        return true;
                    }
                }
            }
            let submitted = {
                let slot = self.slots.get(&id).expect("slot exists");
                slot.worker
                    .as_ref()
                    .expect("a worker was ensured above")
                    .submit(job)
            };
            match submitted {
                Ok(()) => return true,
                Err(returned) => {
                    // The worker exited between the check and the submit. Join it and retry on a
                    // fresh worker with the same job id and cancellation token.
                    job = returned;
                    if let Some(slot) = self.slots.get_mut(&id)
                        && let Some(worker) = slot.worker.take()
                    {
                        worker.shutdown();
                    }
                }
            }
        }
    }

    /// Drain completed computations and apply the ones whose job is still current. Returns true
    /// when the visible cache changed and the caller should repaint.
    pub(crate) fn apply_completions(&mut self) -> bool {
        let mut changed = false;
        while let Ok(completion) = self.results_rx.try_recv() {
            changed |= self.apply_completion(completion);
        }
        changed
    }

    fn apply_completion(&mut self, completion: WorkerResult) -> bool {
        let WorkerResult {
            behavior,
            job,
            key,
            result,
        } = completion;
        let current = self
            .slots
            .get(&behavior)
            .is_some_and(|slot| slot.job == Some(job) && slot.key.as_ref() == Some(&key));
        if !current {
            return false;
        }
        let now = Instant::now();
        let entry = match result {
            Ok(output) => AsyncEntry {
                state: AsyncState::Ready,
                completed_hidden: output.is_none(),
                completed: output,
                completed_at: Some(now),
            },
            Err(error) => {
                log::warn!("async segment {:x} failed: {error:#}", behavior.0);
                AsyncEntry {
                    state: AsyncState::Failed,
                    completed: None,
                    completed_hidden: false,
                    completed_at: Some(now),
                }
            }
        };
        let refresh = {
            let slot = self.slots.get_mut(&behavior).expect("current slot exists");
            slot.job = None;
            slot.cancel = None;
            slot.context
                .as_ref()
                .map(|context| slot.behavior.refresh(context, Some(&entry)))
                .unwrap_or(Refresh::Keep)
        };
        self.cache.set(behavior, key, entry);
        if let Some(slot) = self.slots.get_mut(&behavior) {
            slot.deadline = match refresh {
                Refresh::RunAt(deadline) if deadline > now => Some(deadline),
                _ => None,
            };
        }
        true
    }

    /// Cancel pending jobs, close every worker and wait up to [`SHUTDOWN_GRACE`] for them to
    /// leave their loop. Consumes the runtime so no later plan can observe a shut-down slot; a
    /// worker still inside a blocking compute after the grace is detached with a warning.
    pub(crate) fn shutdown(self) {
        self.shutdown_with_grace(SHUTDOWN_GRACE);
    }

    pub(crate) fn shutdown_with_grace(mut self, grace: Duration) {
        self.shutdown_inner(grace);
    }

    fn shutdown_inner(&mut self, grace: Duration) {
        for slot in self.slots.values_mut() {
            if let Some(cancel) = slot.cancel.take() {
                cancel.cancel();
            }
            slot.job = None;
            slot.deadline = None;
            if let Some(worker) = &slot.worker {
                worker.close();
            }
        }
        let deadline = Instant::now() + grace;
        for slot in self.slots.values_mut() {
            if let Some(worker) = slot.worker.take()
                && !worker.finish_until(deadline)
            {
                log::warn!("async segment worker did not exit within {grace:?}; detaching it");
            }
        }
    }
}

impl Drop for AsyncRuntime {
    fn drop(&mut self) {
        // Test and error paths drop the runtime without calling `shutdown` first. Normal exit
        // calls `shutdown` explicitly before `process::exit`.
        self.shutdown_inner(SHUTDOWN_GRACE);
    }
}
