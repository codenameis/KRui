//! Per-session reactive runtime isolation, wakeup queues, and scoped async pollers.

use crate::arena::{
    RuntimeId, ScopeId, ScopedAsyncPoller, ScopedDtCallback, LOCAL_GEN_MASK, SESSION_TAG_SHIFT,
};
use crate::runtime::ReactiveRuntime;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Weak;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// Thread-safe UI loop wakeup trait supplied by windowing/embed hosts (e.g. `winit`, Android JNI).
pub trait UiWaker: Send + Sync + 'static {
    /// Signals the host UI event loop to wake up from idle sleep and pump queued async work.
    fn wake(&self);
}

const MAX_SESSION_TAGS: usize = 4095;

static NEXT_RUNTIME_ID: AtomicU32 = AtomicU32::new(1);
static FALLBACK_LOCAL_GEN: AtomicU32 = AtomicU32::new(1);
static GLOBAL_FALLBACK_WAKER: OnceLock<RwLock<Option<Arc<dyn UiWaker>>>> = OnceLock::new();

fn next_fallback_gen() -> Option<u32> {
    loop {
        let cur = FALLBACK_LOCAL_GEN.load(Ordering::Relaxed);
        if cur > LOCAL_GEN_MASK {
            return None;
        }
        let next = cur.saturating_add(1);
        if FALLBACK_LOCAL_GEN
            .compare_exchange_weak(cur, next, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            return Some(cur.max(1));
        }
    }
}

pub(crate) fn set_global_fallback_waker(next: Option<Arc<dyn UiWaker>>) {
    let lock = GLOBAL_FALLBACK_WAKER.get_or_init(|| RwLock::new(None));
    if let Ok(mut guard) = lock.write() {
        *guard = next;
    }
}

pub(crate) fn wake_global_fallback_waker() {
    let waker_opt = GLOBAL_FALLBACK_WAKER
        .get()
        .and_then(|lock| lock.read().ok().and_then(|guard| guard.clone()));
    if let Some(waker) = waker_opt {
        waker.wake();
    }
}

pub(crate) type UiTask = Box<dyn FnOnce() + Send>;

struct WakerChannel {
    waker: Option<Arc<dyn UiWaker>>,
    ui_tasks: VecDeque<UiTask>,
}

pub(crate) struct SessionWakerState {
    pub(crate) runtime_id: RuntimeId,
    channel: Mutex<WakerChannel>,
}

impl SessionWakerState {
    fn new(runtime_id: RuntimeId) -> Self {
        Self {
            runtime_id,
            channel: Mutex::new(WakerChannel {
                waker: None,
                ui_tasks: VecDeque::new(),
            }),
        }
    }

    fn lock_channel(&self) -> std::sync::MutexGuard<'_, WakerChannel> {
        self.channel
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn try_wake(&self) -> bool {
        let waker_opt = self.lock_channel().waker.clone();
        if let Some(waker) = waker_opt {
            waker.wake();
            return true;
        }
        false
    }

    pub(crate) fn wake(&self) {
        let _ = self.try_wake();
    }

    pub(crate) fn post_task(&self, task: UiTask) {
        let waker_opt = {
            let mut ch = self.lock_channel();
            ch.ui_tasks.push_back(task);
            ch.waker.clone()
        };
        if let Some(waker) = waker_opt {
            waker.wake();
        }
    }

    pub(crate) fn set_waker(&self, next: Option<Arc<dyn UiWaker>>) {
        let wake_now = {
            let mut ch = self.lock_channel();
            ch.waker = next.clone();
            if ch.ui_tasks.is_empty() {
                None
            } else {
                next
            }
        };
        if let Some(waker) = wake_now {
            waker.wake();
        }
    }

    fn task_len(&self) -> usize {
        self.lock_channel().ui_tasks.len()
    }

    fn pop_task(&self) -> Option<UiTask> {
        self.lock_channel().ui_tasks.pop_front()
    }

    fn clear_tasks(&self) {
        self.lock_channel().ui_tasks.clear();
    }
}

/// Thread-safe (`Send + Sync`) wakeup & UI-thread continuation handle bound to one `ReactiveSession`.
#[derive(Clone)]
pub struct SessionWakeHandle {
    state: Arc<SessionWakerState>,
}

impl SessionWakeHandle {
    /// Returns the `RuntimeId` of the session this handle wakes.
    pub fn runtime_id(&self) -> RuntimeId {
        self.state.runtime_id
    }

    /// Wakes only the UI loop associated with this session.
    pub fn wake(&self) {
        self.state.wake();
    }

    /// Enqueues a closure to run on this session's UI thread and wakes its UI loop.
    pub fn post_to_ui(&self, task: impl FnOnce() + Send + 'static) {
        self.state.post_task(Box::new(task));
    }
}

struct ThreadTagSlot {
    weak: Weak<ReactiveSessionInner>,
    min_local_gen: u32,
}

#[derive(Default)]
struct ThreadSessionTable {
    slots: Vec<ThreadTagSlot>,
    fallback_owners: HashMap<u32, Weak<ReactiveSessionInner>>,
    fallback_by_runtime: HashMap<RuntimeId, Vec<u32>>,
}

impl ThreadSessionTable {
    fn reserve_tag(&mut self) -> (Option<usize>, u32, u32) {
        for (idx, slot) in self.slots.iter().enumerate() {
            if slot.weak.strong_count() == 0 && slot.min_local_gen < LOCAL_GEN_MASK {
                let tag = (idx + 1) as u32;
                let tag_bits = tag << SESSION_TAG_SHIFT;
                return (Some(idx), tag_bits, tag_bits | slot.min_local_gen.max(1));
            }
        }
        if self.slots.len() < MAX_SESSION_TAGS {
            let idx = self.slots.len();
            self.slots.push(ThreadTagSlot {
                weak: Weak::new(),
                min_local_gen: 1,
            });
            let tag = (idx + 1) as u32;
            let tag_bits = tag << SESSION_TAG_SHIFT;
            return (Some(idx), tag_bits, tag_bits | 1);
        }
        // Overflow beyond 4095 concurrent sessions uses tag 0 with non-wrapping unique generations
        // tracked in `fallback_owners` so distinct sessions never collide or alias.
        (None, 0, next_fallback_gen().unwrap_or(0))
    }

    fn record_fallback_owner(
        &mut self,
        runtime_id: RuntimeId,
        gen: u32,
        weak: Weak<ReactiveSessionInner>,
    ) {
        if gen == 0 {
            return;
        }
        self.fallback_owners.insert(gen, weak);
        self.fallback_by_runtime
            .entry(runtime_id)
            .or_default()
            .push(gen);
    }

    fn release_fallback_runtime(&mut self, runtime_id: RuntimeId) {
        if let Some(gens) = self.fallback_by_runtime.remove(&runtime_id) {
            for gen in gens {
                self.fallback_owners.remove(&gen);
            }
        }
    }
}

pub(crate) fn allocate_fallback_gen_for_runtime(runtime_id: RuntimeId) -> Option<u32> {
    let gen = next_fallback_gen()?;
    THREAD_SESSIONS
        .try_with(|table| {
            let mut tbl = table.try_borrow_mut().ok()?;
            let weak = tbl
                .fallback_by_runtime
                .get(&runtime_id)
                .and_then(|gens| gens.first().copied())
                .and_then(|first_gen| tbl.fallback_owners.get(&first_gen).cloned())
                .or_else(|| {
                    tbl.slots.iter().find_map(|slot| {
                        let up = slot.weak.upgrade()?;
                        (up.id == runtime_id).then(|| slot.weak.clone())
                    })
                })?;
            tbl.record_fallback_owner(runtime_id, gen, weak);
            Some(gen)
        })
        .ok()
        .flatten()
}

pub(crate) struct ReactiveSessionInner {
    pub(crate) id: RuntimeId,
    pub(crate) tag_slot_index: Option<usize>,
    pub(crate) runtime: RefCell<ReactiveRuntime>,
    pub(crate) async_pollers: RefCell<Vec<ScopedAsyncPoller>>,
    pub(crate) frame_callbacks: RefCell<Vec<ScopedDtCallback>>,
    pub(crate) pending_disposals: RefCell<Vec<ScopeId>>,
    pub(crate) pending_effect_disposals: RefCell<Vec<crate::arena::SubscriberId>>,
    pub(crate) reset_epoch: Cell<u64>,
    pub(crate) waker_state: Arc<SessionWakerState>,
}

impl Drop for ReactiveSessionInner {
    fn drop(&mut self) {
        self.waker_state.clear_tasks();
        let (max_local, in_fallback) = self
            .runtime
            .try_borrow()
            .map(|rt| (rt.max_local_gen, rt.runtime_tag_bits == 0))
            .unwrap_or((1, false));
        if THREAD_SESSIONS
            .try_with(|table| {
                if let Ok(mut tbl) = table.try_borrow_mut() {
                    if let Some(slot_idx) = self.tag_slot_index {
                        if let Some(slot) = tbl.slots.get_mut(slot_idx) {
                            let next_min = if in_fallback {
                                LOCAL_GEN_MASK
                            } else {
                                max_local.saturating_add(1).min(LOCAL_GEN_MASK)
                            };
                            slot.min_local_gen = slot.min_local_gen.max(next_min);
                        }
                    }
                    tbl.release_fallback_runtime(self.id);
                }
            })
            .is_err()
        {
            // [Domain Why]: TLS table is already torn down during thread exit.
        }
    }
}

mod session;
pub use self::session::{current_runtime_id, current_wake_handle, ReactiveSession};
pub(crate) use self::session::{
    flush_deferred_scope_disposals, flush_session_disposals, live_async_poller_count,
    poll_active_session_tasks,
};

thread_local! {
    static THREAD_SESSIONS: RefCell<ThreadSessionTable> = RefCell::new(ThreadSessionTable::default());
    static DEFAULT_SESSION: ReactiveSession = ReactiveSession::new();
    static SESSION_STACK: RefCell<Vec<ReactiveSession>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn has_entered_session() -> bool {
    SESSION_STACK
        .try_with(|stack| !stack.borrow().is_empty())
        .unwrap_or(false)
}

pub(crate) fn session_for_generation(gen: u32) -> Option<ReactiveSession> {
    if gen == 0 {
        return None;
    }
    let tag = (gen >> SESSION_TAG_SHIFT) as usize;
    if tag == 0 {
        return THREAD_SESSIONS
            .try_with(|table| {
                let tbl = table.try_borrow().ok()?;
                let inner = tbl.fallback_owners.get(&gen)?.upgrade()?;
                Some(ReactiveSession { inner })
            })
            .ok()
            .flatten();
    }
    THREAD_SESSIONS
        .try_with(|table| {
            let tbl = table.try_borrow().ok()?;
            let inner = tbl.slots.get(tag - 1)?.weak.upgrade()?;
            Some(ReactiveSession { inner })
        })
        .ok()
        .flatten()
}

pub(crate) fn active_session() -> ReactiveSession {
    SESSION_STACK.with(|stack| {
        stack
            .borrow()
            .last()
            .cloned()
            .unwrap_or_else(|| DEFAULT_SESSION.with(Clone::clone))
    })
}

pub(crate) fn try_with_active_session<R>(f: impl FnOnce(&ReactiveSession) -> R) -> Option<R> {
    SESSION_STACK
        .try_with(|stack| {
            let explicit = stack.borrow().last().cloned();
            if let Some(sess) = explicit {
                Some(f(&sess))
            } else {
                DEFAULT_SESSION.try_with(f).ok()
            }
        })
        .ok()
        .flatten()
}

pub(crate) struct ActiveRuntimeProxy;

impl ActiveRuntimeProxy {
    pub(crate) fn with<R>(&self, f: impl FnOnce(&RefCell<ReactiveRuntime>) -> R) -> R {
        let sess = active_session();
        f(&sess.inner.runtime)
    }

    pub(crate) fn try_with<R>(
        &self,
        f: impl FnOnce(&RefCell<ReactiveRuntime>) -> R,
    ) -> Result<R, ()> {
        try_with_active_session(|sess| f(&sess.inner.runtime)).ok_or(())
    }
}

pub(crate) static RUNTIME: ActiveRuntimeProxy = ActiveRuntimeProxy;

pub(crate) fn register_session_async_poller(poll: impl Fn() -> (bool, bool) + 'static) {
    let scope_id = crate::current_scope_id();
    let sess = active_session();
    let mut list = sess.inner.async_pollers.borrow_mut();
    list.retain(|entry| crate::is_scope_alive(entry.scope_id));
    list.push(ScopedAsyncPoller {
        scope_id,
        poll: Box::new(poll),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingWaker(AtomicUsize);
    impl UiWaker for CountingWaker {
        fn wake(&self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn set_waker_wakes_immediately_when_tasks_were_queued_first() {
        let state = SessionWakerState::new(RuntimeId(99));
        state.post_task(Box::new(|| {}));
        let waker = Arc::new(CountingWaker(AtomicUsize::new(0)));
        state.set_waker(Some(waker.clone()));
        assert_eq!(waker.0.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn live_async_poller_count_is_read_only_on_dead_scopes() {
        let sess = ReactiveSession::new();
        sess.enter(|| {
            let scope = crate::Scope::new();
            scope.run(|| crate::register_async_poller(|| true));
            assert_eq!(live_async_poller_count(), 1);
            scope.dispose();
            assert_eq!(live_async_poller_count(), 0);
            assert_eq!(
                sess.inner.async_pollers.borrow().len(),
                1,
                "read-only count query must not mutate async_pollers"
            );
        });
    }

    #[test]
    fn effect_dispose_queues_when_runtime_borrowed_and_flushes_after() {
        let sess = ReactiveSession::new();
        sess.enter(|| {
            let eff = crate::Effect::new(|| {});
            let rt_guard = sess.inner.runtime.borrow();
            eff.dispose();
            assert_eq!(sess.inner.pending_effect_disposals.borrow().len(), 1);
            drop(rt_guard);
            flush_session_disposals(&sess);
            assert!(sess.inner.pending_effect_disposals.borrow().is_empty());
        });
    }

    #[test]
    fn saturated_tagged_session_reset_drop_prevents_aba_and_releases_fallback() {
        let sess = ReactiveSession::new();
        let sess_id = sess.id();
        let slot_idx = sess.inner.tag_slot_index.expect("tagged slot");
        let stale_scope = sess.enter(crate::Scope::new);
        sess.inner.runtime.borrow_mut().max_local_gen = LOCAL_GEN_MASK;
        sess.reset();
        assert_eq!(sess.inner.runtime.borrow().runtime_tag_bits, 0);
        drop(sess);

        THREAD_SESSIONS.with(|table| {
            let tbl = table.borrow();
            assert!(!tbl.fallback_by_runtime.contains_key(&sess_id));
            assert_eq!(tbl.slots[slot_idx].min_local_gen, LOCAL_GEN_MASK);
        });

        let sess2 = ReactiveSession::new();
        assert_ne!(sess2.inner.tag_slot_index, Some(slot_idx));
        sess2.enter(|| {
            let live = crate::Scope::new();
            stale_scope.dispose();
            assert!(crate::is_scope_alive(live.id()));
        });
    }
}
