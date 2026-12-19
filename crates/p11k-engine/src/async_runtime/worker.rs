//! Per-behavior worker threads and their idle-exit and shutdown protocol.

use std::os::fd::OwnedFd;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use rustix::io::Errno;

use super::cache::BehaviorId;
use crate::segments::{AsyncKey, AsyncSegmentBehavior, CancelToken, RenderContext, SegmentOutput};

pub(super) struct Job {
    pub(super) id: u64,
    pub(super) key: AsyncKey,
    pub(super) context: RenderContext,
    pub(super) cancel: CancelToken,
}

/// How long a worker with no pending job stays alive. The next job starts a fresh worker.
pub(super) const IDLE_WORKER_TIMEOUT: Duration = Duration::from_secs(30);

struct WorkerShared {
    latest: Option<Job>,
    closed: bool,
    exited: bool,
}

pub(super) struct WorkerHandle {
    shared: Arc<(Mutex<WorkerShared>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    pub(super) fn spawn(
        id: BehaviorId,
        behavior: Arc<dyn AsyncSegmentBehavior>,
        results: Sender<WorkerResult>,
        wake: Arc<OwnedFd>,
        idle_timeout: Duration,
    ) -> Result<Self> {
        debug_assert!(idle_timeout > Duration::ZERO);
        let shared = Arc::new((
            Mutex::new(WorkerShared {
                latest: None,
                closed: false,
                exited: false,
            }),
            Condvar::new(),
        ));
        let worker_shared = Arc::clone(&shared);
        let name = format!("p11k-async-{:x}", id.0);
        let thread = thread::Builder::new()
            .name(name)
            .spawn(move || worker_loop(worker_shared, behavior, results, wake, idle_timeout))
            .context("cannot start async segment worker")?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// Submit a job. Returns the job back when the worker has already exited; the caller reaps it
    /// and starts a fresh worker.
    pub(super) fn submit(&self, job: Job) -> std::result::Result<(), Job> {
        let (lock, ready) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        if state.closed || state.exited {
            return Err(job);
        }
        if let Some(old) = state.latest.replace(job) {
            old.cancel.cancel();
        }
        ready.notify_one();
        Ok(())
    }

    pub(super) fn is_exited(&self) -> bool {
        if self.thread.as_ref().is_some_and(JoinHandle::is_finished) {
            return true;
        }
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .exited
    }

    pub(super) fn close(&self) {
        let (lock, ready) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        state.closed = true;
        if let Some(job) = state.latest.take() {
            job.cancel.cancel();
        }
        ready.notify_all();
    }

    /// Wait until the worker has left its loop or the deadline passes. `close` must be called
    /// first; a worker stuck in `compute` ignores the close until the call returns.
    fn wait_exited_until(&self, deadline: Instant) -> bool {
        let (lock, ready) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        loop {
            if state.exited || self.thread.as_ref().is_some_and(JoinHandle::is_finished) {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, _) = ready
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .unwrap_or_else(|poison| poison.into_inner());
            state = next;
        }
    }

    /// Join a worker that was already closed once it leaves its loop. Returns false when the
    /// deadline passes first; the handle is then dropped and the thread is detached.
    pub(super) fn finish_until(mut self, deadline: Instant) -> bool {
        if self.wait_exited_until(deadline) {
            self.join();
            true
        } else {
            false
        }
    }

    /// Wait for the worker to finish and release its thread resources. A worker computes only
    /// while it has a job; `close` must be called first for a running worker.
    fn join(&mut self) {
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::warn!("async segment worker panicked outside compute");
        }
    }

    /// Close the worker and wait until its thread has returned. Used for shutdown and for reaping
    /// workers that already exited after the idle timeout.
    pub(super) fn shutdown(mut self) {
        self.close();
        self.join();
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        // Dropping a handle only closes it and detaches the thread; runtime shutdown joins
        // cooperative workers through `finish_until` and drops the handle after the grace.
        self.close();
    }
}

/// Marks the worker as exited and wakes waiters on every return path, including a panic outside
/// `compute`. The explicit exits otherwise have to remember the flag.
struct ExitGuard {
    shared: Arc<(Mutex<WorkerShared>, Condvar)>,
}

impl Drop for ExitGuard {
    fn drop(&mut self) {
        let (lock, ready) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        state.exited = true;
        ready.notify_all();
    }
}

fn wake_engine(wake: &OwnedFd) {
    loop {
        match rustix::io::write(wake, &[1u8]) {
            Ok(_) | Err(Errno::AGAIN) => return,
            Err(Errno::INTR) => continue,
            Err(error) => {
                log::warn!("cannot wake the engine for an async worker: {error}");
                return;
            }
        }
    }
}

pub(super) struct WorkerResult {
    pub(super) behavior: BehaviorId,
    pub(super) job: u64,
    pub(super) key: AsyncKey,
    pub(super) result: Result<Option<SegmentOutput>>,
}

fn worker_loop(
    shared: Arc<(Mutex<WorkerShared>, Condvar)>,
    behavior: Arc<dyn AsyncSegmentBehavior>,
    results: Sender<WorkerResult>,
    wake: Arc<OwnedFd>,
    idle_timeout: Duration,
) {
    let _exit = ExitGuard {
        shared: Arc::clone(&shared),
    };
    let mut idle_deadline = Instant::now() + idle_timeout;
    loop {
        let job = {
            let (lock, ready) = &*shared;
            let mut state = lock.lock().unwrap_or_else(|poison| poison.into_inner());
            loop {
                if let Some(job) = state.latest.take() {
                    if job.cancel.is_cancelled() {
                        continue;
                    }
                    break job;
                }
                if state.closed {
                    return;
                }
                let now = Instant::now();
                if now >= idle_deadline {
                    drop(state);
                    // Wake the engine so it can reap and join this handle promptly.
                    wake_engine(&wake);
                    return;
                }
                let remaining = idle_deadline.saturating_duration_since(now);
                let (next, _) = ready
                    .wait_timeout(state, remaining)
                    .unwrap_or_else(|poison| poison.into_inner());
                state = next;
            }
        };
        let behavior_id = BehaviorId(Arc::as_ptr(&behavior) as *const () as usize);
        let result = catch_unwind(AssertUnwindSafe(|| {
            behavior.compute(&job.context, &job.cancel)
        }))
        .unwrap_or_else(|_| Err(anyhow!("async segment worker panicked")));
        let completion = WorkerResult {
            behavior: behavior_id,
            job: job.id,
            key: job.key,
            result,
        };
        if results.send(completion).is_err() {
            return;
        }
        wake_engine(&wake);
        idle_deadline = Instant::now() + idle_timeout;
    }
}

pub(super) type SpawnWorker = fn(
    BehaviorId,
    Arc<dyn AsyncSegmentBehavior>,
    Sender<WorkerResult>,
    Arc<OwnedFd>,
    Duration,
) -> Result<WorkerHandle>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_exit_guard_marks_the_worker_exited_on_unwind() {
        let shared = Arc::new((
            Mutex::new(WorkerShared {
                latest: None,
                closed: false,
                exited: false,
            }),
            Condvar::new(),
        ));
        let result = catch_unwind(AssertUnwindSafe(|| {
            let _guard = ExitGuard {
                shared: Arc::clone(&shared),
            };
            panic!("worker panicked outside compute");
        }));
        assert!(result.is_err());
        let (lock, _) = &*shared;
        assert!(
            lock.lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .exited
        );
    }
}
