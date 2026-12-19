//! Cache and behavior identity shared by the asynchronous runtime.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use crate::config::compile::{CompiledInput, CompiledItem, CompiledTheme};
use crate::segments::{AsyncEntry, AsyncSegmentBehavior, AsyncState, AsyncView, Behavior};

/// Identity of one compiled asynchronous behavior instance. Repeated layout items share the
/// `Arc`, and therefore the id, cache and worker; an instance with a behavior override is a
/// separate allocation and gets its own id.
///
/// The id is the allocation address, so the runtime assumes one compiled theme per process and
/// keeps slots for that theme. Adding theme reload or config recompilation requires pruning old
/// slots and cache entries before old behaviors drop (or assigning stable ids); otherwise a freed
/// address can be reused and alias old cache or worker state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct BehaviorId(pub(super) usize);

pub(crate) fn behavior_id(behavior: &Arc<dyn AsyncSegmentBehavior>) -> BehaviorId {
    BehaviorId(Arc::as_ptr(behavior) as *const () as usize)
}

/// A read-only view of the engine-owned cache passed into segment rendering.
#[derive(Default)]
pub(crate) struct AsyncCache {
    entries: BTreeMap<BehaviorId, AsyncEntry>,
    revision: u64,
}

impl AsyncCache {
    pub(crate) fn view(&self, id: BehaviorId, target: AsyncTarget) -> AsyncView<'_> {
        let Some(entry) = self.entries.get(&id) else {
            return AsyncView::default();
        };
        match target {
            AsyncTarget::Header => AsyncView {
                state: Some(entry.state),
                completed: entry.completed.as_ref(),
            },
            // The input row is a prompt-time snapshot: it sees only the last completed result and
            // never a pending or failed state.
            AsyncTarget::Input => AsyncView {
                state: None,
                completed: entry.completed.as_ref(),
            },
        }
    }

    pub(super) fn entry(&self, id: BehaviorId) -> Option<&AsyncEntry> {
        self.entries.get(&id)
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Failed entries are hidden by the renderer; the behavior's `render` is not called for them.
    pub(crate) fn failed(&self, id: BehaviorId) -> bool {
        self.entries
            .get(&id)
            .is_some_and(|entry| entry.state == AsyncState::Failed)
    }

    pub(super) fn set_pending(&mut self, id: BehaviorId) {
        self.revision = self.revision.wrapping_add(1);
        match self.entries.get_mut(&id) {
            Some(entry) => entry.state = AsyncState::Pending,
            None => {
                self.entries.insert(
                    id,
                    AsyncEntry {
                        state: AsyncState::Pending,
                        completed: None,
                        completed_at: None,
                    },
                );
            }
        }
    }

    pub(super) fn set(&mut self, id: BehaviorId, entry: AsyncEntry) {
        self.revision = self.revision.wrapping_add(1);
        self.entries.insert(id, entry);
    }

    pub(super) fn set_failed(&mut self, id: BehaviorId) {
        self.set(
            id,
            AsyncEntry {
                state: AsyncState::Failed,
                completed: None,
                completed_at: Some(Instant::now()),
            },
        );
    }

    pub(super) fn remove(&mut self, id: BehaviorId) {
        self.revision = self.revision.wrapping_add(1);
        self.entries.remove(&id);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AsyncTarget {
    Header,
    Input,
}

/// All asynchronous behaviors referenced by a theme, deduplicated by instance identity.
pub(crate) fn async_behaviors(
    theme: &CompiledTheme,
) -> Vec<(BehaviorId, Arc<dyn AsyncSegmentBehavior>)> {
    fn collect(
        items: &[CompiledItem],
        out: &mut BTreeMap<BehaviorId, Arc<dyn AsyncSegmentBehavior>>,
    ) {
        for item in items {
            if let Behavior::Async(behavior) = &item.behavior {
                out.entry(behavior_id(behavior))
                    .or_insert_with(|| Arc::clone(behavior));
            }
        }
    }

    let mut out = BTreeMap::new();
    for line in &theme.layout.left {
        collect(line, &mut out);
    }
    for line in &theme.layout.right {
        collect(line, &mut out);
    }
    if let Some(CompiledInput { left, right }) = &theme.layout.input {
        if let Some(items) = left {
            collect(items, &mut out);
        }
        if let Some(items) = right {
            collect(items, &mut out);
        }
    }
    out.into_iter().collect()
}
