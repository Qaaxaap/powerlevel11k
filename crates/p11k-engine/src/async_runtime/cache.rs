//! Cache and behavior identity shared by the asynchronous runtime.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use crate::config::compile::{CompiledInput, CompiledItem, CompiledTheme};
use crate::segments::{
    AsyncEntry, AsyncKey, AsyncSegmentBehavior, AsyncState, AsyncView, Behavior,
};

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

/// Maximum number of remembered keys per asynchronous behavior. The current key is never
/// evicted; switching among more directories than this drops the least recently used last-known
/// result.
pub(crate) const MAX_KEYS_PER_BEHAVIOR: usize = 16;

#[derive(Default)]
struct BehaviorCache {
    current: Option<AsyncKey>,
    entries: BTreeMap<AsyncKey, AsyncEntry>,
    /// Least-recently-used order: front is evicted first, back is most recently touched.
    order: VecDeque<AsyncKey>,
}

impl BehaviorCache {
    fn touch(&mut self, key: &AsyncKey) {
        if let Some(position) = self.order.iter().position(|candidate| candidate == key) {
            self.order.remove(position);
        }
        self.order.push_back(key.clone());
    }

    fn evict_over_budget(&mut self) {
        while self.entries.len() > MAX_KEYS_PER_BEHAVIOR {
            let Some(position) = self
                .order
                .iter()
                .position(|candidate| Some(candidate) != self.current.as_ref())
            else {
                break;
            };
            if let Some(evicted) = self.order.remove(position) {
                self.entries.remove(&evicted);
            }
        }
    }

    fn insert_current(&mut self, key: AsyncKey, entry: AsyncEntry) {
        self.current = Some(key.clone());
        self.entries.insert(key.clone(), entry);
        self.touch(&key);
        self.evict_over_budget();
    }

    fn current_entry(&self) -> Option<&AsyncEntry> {
        let key = self.current.as_ref()?;
        self.entries.get(key)
    }
}

/// A read-only view of the engine-owned cache passed into segment rendering.
///
/// Each behavior keeps a bounded last-known result per key. `view` only selects the behavior's
/// current key, so a result from another directory is never painted while the current key
/// differs; switching back to a remembered key exposes its last completed output under
/// `Pending` until the new computation finishes.
#[derive(Default)]
pub(crate) struct AsyncCache {
    entries: BTreeMap<BehaviorId, BehaviorCache>,
    revision: u64,
}

impl AsyncCache {
    pub(crate) fn view(&self, id: BehaviorId, target: AsyncTarget) -> AsyncView<'_> {
        let Some(entry) = self.entries.get(&id).and_then(BehaviorCache::current_entry) else {
            return AsyncView::default();
        };
        match target {
            AsyncTarget::Header => AsyncView {
                state: Some(entry.state),
                completed: entry.completed.as_ref(),
                completed_hidden: entry.completed_hidden,
            },
            // The input row is a prompt-time snapshot: it sees only the last completed result and
            // never a pending or failed state.
            AsyncTarget::Input => AsyncView {
                state: None,
                completed: entry.completed.as_ref(),
                completed_hidden: entry.completed_hidden,
            },
        }
    }

    pub(super) fn entry(&self, id: BehaviorId) -> Option<&AsyncEntry> {
        self.entries.get(&id).and_then(BehaviorCache::current_entry)
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Failed entries are hidden by the renderer; the behavior's `render` is not called for them.
    pub(crate) fn failed(&self, id: BehaviorId) -> bool {
        self.entries
            .get(&id)
            .and_then(BehaviorCache::current_entry)
            .is_some_and(|entry| entry.state == AsyncState::Failed)
    }

    /// Make `key` the current key and mark its computation pending. A remembered key keeps its
    /// last completed output so a restored result can render under `Pending`; a new key starts
    /// empty. Other keys stay in the bounded history.
    pub(super) fn set_pending(&mut self, id: BehaviorId, key: AsyncKey) {
        self.revision = self.revision.wrapping_add(1);
        let behavior = self.entries.entry(id).or_default();
        behavior.current = Some(key.clone());
        if let Some(entry) = behavior.entries.get_mut(&key) {
            entry.state = AsyncState::Pending;
            behavior.touch(&key);
            behavior.evict_over_budget();
        } else {
            behavior.insert_current(
                key,
                AsyncEntry {
                    state: AsyncState::Pending,
                    completed: None,
                    completed_hidden: false,
                    completed_at: None,
                },
            );
        }
    }

    pub(super) fn set(&mut self, id: BehaviorId, key: AsyncKey, entry: AsyncEntry) {
        self.revision = self.revision.wrapping_add(1);
        self.entries
            .entry(id)
            .or_default()
            .insert_current(key, entry);
    }

    pub(super) fn set_failed(&mut self, id: BehaviorId, key: AsyncKey) {
        self.set(
            id,
            key,
            AsyncEntry {
                state: AsyncState::Failed,
                completed: None,
                completed_hidden: false,
                completed_at: Some(Instant::now()),
            },
        );
    }

    #[cfg(test)]
    pub(super) fn remembered_keys(&self, id: BehaviorId) -> usize {
        self.entries
            .get(&id)
            .map_or(0, |behavior| behavior.entries.len())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segments::SegmentOutput;

    fn output(text: &str) -> SegmentOutput {
        SegmentOutput {
            spans: vec![crate::segments::SegmentSpan {
                text: text.to_owned(),
                role: None,
                icon: None,
            }],
            ..SegmentOutput::default()
        }
    }

    fn ready(text: &str) -> AsyncEntry {
        AsyncEntry {
            state: AsyncState::Ready,
            completed: Some(output(text)),
            completed_hidden: false,
            completed_at: Some(Instant::now()),
        }
    }

    fn view_text(cache: &AsyncCache, id: BehaviorId, target: AsyncTarget) -> Option<String> {
        cache.view(id, target).completed.map(|output| {
            output
                .spans
                .iter()
                .map(|span| span.text.as_str())
                .collect::<String>()
        })
    }

    #[test]
    fn returning_to_a_remembered_key_shows_its_last_known_result_while_pending() {
        let mut cache = AsyncCache::default();
        let id = BehaviorId(1);
        cache.set_pending(id, AsyncKey::from("a"));
        cache.set(id, AsyncKey::from("a"), ready("A"));
        cache.set_pending(id, AsyncKey::from("b"));
        cache.set(id, AsyncKey::from("b"), ready("B"));

        // A new key starts empty; the previous key is never selected for it.
        cache.set_pending(id, AsyncKey::from("c"));
        let header = cache.view(id, AsyncTarget::Header);
        assert_eq!(header.state, Some(AsyncState::Pending));
        assert!(header.completed.is_none());
        assert!(cache.view(id, AsyncTarget::Input).completed.is_none());

        // Returning to a remembered key exposes its last completed result under Pending in the
        // header, and as the prompt-time snapshot in the input row.
        cache.set_pending(id, AsyncKey::from("a"));
        let header = cache.view(id, AsyncTarget::Header);
        assert_eq!(header.state, Some(AsyncState::Pending));
        assert_eq!(
            view_text(&cache, id, AsyncTarget::Header).as_deref(),
            Some("A")
        );
        let input = cache.view(id, AsyncTarget::Input);
        assert_eq!(input.state, None);
        assert_eq!(
            view_text(&cache, id, AsyncTarget::Input).as_deref(),
            Some("A")
        );
    }

    #[test]
    fn a_completed_hidden_result_is_remembered_without_flashing_loading() {
        let mut cache = AsyncCache::default();
        let id = BehaviorId(5);
        cache.set_pending(id, AsyncKey::from("nonrepo"));
        cache.set(
            id,
            AsyncKey::from("nonrepo"),
            AsyncEntry {
                state: AsyncState::Ready,
                completed: None,
                completed_hidden: true,
                completed_at: Some(Instant::now()),
            },
        );
        cache.set_pending(id, AsyncKey::from("repo"));
        cache.set(id, AsyncKey::from("repo"), ready("R"));
        // Returning to the remembered non-repository key keeps the hidden result visible in the
        // view (state Pending, completed None, completed_hidden true).
        cache.set_pending(id, AsyncKey::from("nonrepo"));
        let header = cache.view(id, AsyncTarget::Header);
        assert_eq!(header.state, Some(AsyncState::Pending));
        assert!(header.completed.is_none());
        assert!(header.completed_hidden);
        assert!(cache.view(id, AsyncTarget::Input).completed_hidden);
        // A fresh key has no hidden result.
        cache.set_pending(id, AsyncKey::from("fresh"));
        assert!(!cache.view(id, AsyncTarget::Header).completed_hidden);
    }

    #[test]
    fn the_per_behavior_history_is_bounded_and_evicts_the_least_recently_used_key() {
        let mut cache = AsyncCache::default();
        let id = BehaviorId(2);
        for index in 0..MAX_KEYS_PER_BEHAVIOR {
            let key = AsyncKey::from(format!("k{index}"));
            cache.set_pending(id, key.clone());
            cache.set(id, key, ready(&format!("v{index}")));
        }
        assert_eq!(cache.remembered_keys(id), MAX_KEYS_PER_BEHAVIOR);
        // Touch k0 so k1 becomes the least recently used entry, then add one more key.
        cache.set_pending(id, AsyncKey::from("k0"));
        cache.set(id, AsyncKey::from("k0"), ready("v0b"));
        let extra = AsyncKey::from("extra");
        cache.set_pending(id, extra.clone());
        cache.set(id, extra, ready("extra"));
        assert_eq!(cache.remembered_keys(id), MAX_KEYS_PER_BEHAVIOR);

        // k1 was evicted: returning to it starts empty.
        cache.set_pending(id, AsyncKey::from("k1"));
        let header = cache.view(id, AsyncTarget::Header);
        assert_eq!(header.state, Some(AsyncState::Pending));
        assert!(header.completed.is_none());
        // k0 was touched recently and is still remembered.
        cache.set_pending(id, AsyncKey::from("k0"));
        assert_eq!(
            view_text(&cache, id, AsyncTarget::Header).as_deref(),
            Some("v0b")
        );
    }

    #[test]
    fn eviction_never_removes_the_current_key() {
        let mut cache = AsyncCache::default();
        let id = BehaviorId(3);
        for index in 0..MAX_KEYS_PER_BEHAVIOR {
            let key = AsyncKey::from(format!("k{index}"));
            cache.set_pending(id, key.clone());
            cache.set(id, key, ready(&format!("v{index}")));
        }
        let current = AsyncKey::from("k0");
        cache.set_pending(id, current.clone());
        assert_eq!(
            view_text(&cache, id, AsyncTarget::Header).as_deref(),
            Some("v0")
        );
        let new = AsyncKey::from("new");
        cache.set_pending(id, new);
        assert_eq!(cache.remembered_keys(id), MAX_KEYS_PER_BEHAVIOR);
        // The newly inserted current key always exists in the history.
        assert!(cache.entry(id).is_some());
        // k0 was touched just before the new key arrived, so k1 was evicted instead of k0.
        cache.set_pending(id, AsyncKey::from("k0"));
        assert_eq!(
            view_text(&cache, id, AsyncTarget::Header).as_deref(),
            Some("v0")
        );
    }

    #[test]
    fn failure_is_scoped_to_the_current_key() {
        let mut cache = AsyncCache::default();
        let id = BehaviorId(4);
        cache.set_pending(id, AsyncKey::from("a"));
        cache.set_failed(id, AsyncKey::from("a"));
        assert!(cache.failed(id));
        cache.set_pending(id, AsyncKey::from("b"));
        assert!(!cache.failed(id));
        cache.set_pending(id, AsyncKey::from("a"));
        assert!(
            !cache.failed(id),
            "a new attempt clears the previous failure"
        );
        assert_eq!(
            cache.view(id, AsyncTarget::Header).state,
            Some(AsyncState::Pending)
        );
    }
}
