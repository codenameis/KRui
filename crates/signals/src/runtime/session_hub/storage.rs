//! Thread-local session table, waker channels, and deferred-drop queues (acyclic leaf).

use super::super::state::ReactiveRuntime;
use crate::arena::{
    LOCAL_GEN_MASK, RuntimeId, SESSION_TAG_SHIFT, ScopeId, ScopedAsyncPoller, ScopedDtCallback,
    SubscriberId,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// Thread-safe UI loop wakeup callback supplied by host bridges or tests.
pub type WakeCallback = Arc<dyn Fn() + Send + Sync>;

const MAX_SESSION_TAGS: usize = 4095;

pub(super) static NEXT_RUNTIME_ID: AtomicU32 = AtomicU32::new(1);
static FALLBACK_LOCAL_GEN: AtomicU32 = AtomicU32::new(1);
static GLOBAL_FALLBACK_WAKER: OnceLock<RwLock<Option<WakeCallback>>> = OnceLock::new();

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

pub(crate) fn set_global_fallback_waker(next: Option<WakeCallback>) {
    let lock = GLOBAL_FALLBACK_WAKER.get_or_init(|| RwLock::new(None));
    let prev = lock
        .write()
        .ok()
        .and_then(|mut guard| std::mem::replace(&mut *guard, next));
    drop(prev);
}

pub(crate) fn wake_global_fallback_waker() {
    let waker_opt = GLOBAL_FALLBACK_WAKER
        .get()
        .and_then(|lock| lock.read().ok().and_then(|guard| guard.clone()));
    if let Some(waker) = waker_opt {
        waker();
    }
}

pub(crate) type UiTask = Box<dyn FnOnce() + Send>;

struct WakerChannel {
    waker: Option<WakeCallback>,
    ui_tasks: VecDeque<UiTask>,
}

pub(crate) struct SessionWakerState {
    pub(crate) runtime_id: RuntimeId,
    channel: Mutex<WakerChannel>,
}

impl SessionWakerState {
    pub(super) fn new(runtime_id: RuntimeId) -> Self {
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
            waker();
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
            waker();
        }
    }

    pub(crate) fn set_waker(&self, next: Option<WakeCallback>) {
        let (prev, wake_now) = {
            let mut ch = self.lock_channel();
            let prev = std::mem::replace(&mut ch.waker, next.clone());
            let wake_now = if ch.ui_tasks.is_empty() { None } else { next };
            (prev, wake_now)
        };
        drop(prev);
        if let Some(waker) = wake_now {
            waker();
        }
    }

    pub(crate) fn task_len(&self) -> usize {
        self.lock_channel().ui_tasks.len()
    }

    pub(crate) fn pop_task(&self) -> Option<UiTask> {
        self.lock_channel().ui_tasks.pop_front()
    }

    pub(crate) fn clear_tasks(&self) {
        let drained = std::mem::take(&mut self.lock_channel().ui_tasks);
        drop(drained);
    }
}

/// Thread-safe (`Send + Sync`) wakeup & UI-thread continuation handle bound to one `ReactiveSession`.
#[derive(Clone)]
pub struct SessionWakeHandle {
    pub(super) state: Arc<SessionWakerState>,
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

pub(super) struct ThreadTagSlot {
    pub(super) weak: Weak<ReactiveSessionInner>,
    pub(super) min_local_gen: u32,
}

#[derive(Default)]
pub(super) struct ThreadSessionTable {
    pub(super) slots: Vec<ThreadTagSlot>,
    pub(super) fallback_owners: HashMap<u32, Weak<ReactiveSessionInner>>,
    pub(super) fallback_by_runtime: HashMap<RuntimeId, Vec<u32>>,
}

impl ThreadSessionTable {
    pub(super) fn reserve_tag(&mut self) -> (Option<usize>, u32, u32) {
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
        (None, 0, next_fallback_gen().unwrap_or(0))
    }

    pub(super) fn record_fallback_owner(
        &mut self,
        runtime_id: RuntimeId,
        generation: u32,
        weak: Weak<ReactiveSessionInner>,
    ) {
        if generation == 0 {
            return;
        }
        self.fallback_owners.insert(generation, weak);
        self.fallback_by_runtime
            .entry(runtime_id)
            .or_default()
            .push(generation);
    }

    fn release_fallback_runtime(&mut self, runtime_id: RuntimeId) {
        if let Some(gens) = self.fallback_by_runtime.remove(&runtime_id) {
            for generation in gens {
                self.fallback_owners.remove(&generation);
            }
        }
    }
}

pub(crate) fn allocate_fallback_gen_for_runtime(runtime_id: RuntimeId) -> Option<u32> {
    let generation = next_fallback_gen()?;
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
            tbl.record_fallback_owner(runtime_id, generation, weak);
            Some(generation)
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
    pub(crate) pending_effect_disposals: RefCell<Vec<SubscriberId>>,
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
                    if let Some(slot_idx) = self.tag_slot_index
                        && let Some(slot) = tbl.slots.get_mut(slot_idx)
                    {
                        let next_min = if in_fallback {
                            LOCAL_GEN_MASK
                        } else {
                            max_local.saturating_add(1).min(LOCAL_GEN_MASK)
                        };
                        slot.min_local_gen = slot.min_local_gen.max(next_min);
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

/// Isolated reactive arena, async poller list, and UI wakeup channel for a single window or host.
///
/// Multiple windows on the same UI thread run independent `ReactiveSession` instances via [`Self::enter`].
#[derive(Clone)]
pub struct ReactiveSession {
    pub(crate) inner: Rc<ReactiveSessionInner>,
}

thread_local! {
    pub(super) static THREAD_SESSIONS: RefCell<ThreadSessionTable> = RefCell::new(ThreadSessionTable::default());
    static DEFAULT_SESSION: ReactiveSession = ReactiveSession::new();
    pub(super) static SESSION_STACK: RefCell<Vec<ReactiveSession>> = const { RefCell::new(Vec::new()) };
}

impl ReactiveSession {
    /// Returns the currently active thread-local [`ReactiveSession`].
    pub fn current() -> Self {
        active_session()
    }

    /// Creates a brand-new isolated reactive session with its own `RuntimeId`, arena, and `WakeCallback`.
    pub fn new() -> Self {
        let id = RuntimeId(NEXT_RUNTIME_ID.fetch_add(1, Ordering::Relaxed));
        let (slot_idx, tag_bits, initial_gen) =
            THREAD_SESSIONS.with(|table| table.borrow_mut().reserve_tag());
        let inner = Rc::new(ReactiveSessionInner {
            id,
            tag_slot_index: slot_idx,
            runtime: RefCell::new(ReactiveRuntime::new_with_tag(
                id,
                tag_bits,
                initial_gen,
                allocate_fallback_gen_for_runtime,
            )),
            async_pollers: RefCell::new(Vec::new()),
            frame_callbacks: RefCell::new(Vec::new()),
            pending_disposals: RefCell::new(Vec::new()),
            pending_effect_disposals: RefCell::new(Vec::new()),
            reset_epoch: Cell::new(0),
            waker_state: Arc::new(SessionWakerState::new(id)),
        });
        if let Some(idx) = slot_idx {
            THREAD_SESSIONS.with(|table| {
                if let Some(slot) = table.borrow_mut().slots.get_mut(idx) {
                    slot.weak = Rc::downgrade(&inner);
                }
            });
        } else {
            THREAD_SESSIONS.with(|table| {
                table
                    .borrow_mut()
                    .record_fallback_owner(id, initial_gen, Rc::downgrade(&inner));
            });
        }
        Self { inner }
    }

    /// Returns this session's unique [`RuntimeId`].
    pub fn id(&self) -> RuntimeId {
        self.inner.id
    }

    /// Returns a `Send + Sync` wake handle targeting only this session.
    pub fn wake_handle(&self) -> SessionWakeHandle {
        SessionWakeHandle {
            state: self.inner.waker_state.clone(),
        }
    }

    /// Installs or clears the wake callback for this session.
    pub fn set_wake_callback(&self, waker: Option<WakeCallback>) {
        self.inner.waker_state.set_waker(waker);
    }

    pub(crate) fn try_wake(&self) -> bool {
        self.inner.waker_state.try_wake()
    }

    /// Wakes this session's UI loop immediately.
    pub fn wake(&self) {
        self.inner.waker_state.wake();
    }

    /// Activates this session on the current thread for the duration of `f`.
    pub fn enter<R>(&self, f: impl FnOnce() -> R) -> R {
        SESSION_STACK.with(|stack| stack.borrow_mut().push(self.clone()));
        struct ExitGuard;
        impl Drop for ExitGuard {
            fn drop(&mut self) {
                if SESSION_STACK
                    .try_with(|stack| {
                        let _popped = stack.borrow_mut().pop();
                    })
                    .is_err()
                {
                    // [Domain Why]: TLS stack is already torn down during thread exit.
                }
            }
        }
        let _guard = ExitGuard;
        f()
    }

    /// Clears this session's queued UI tasks, pollers, pending disposals, and reactive runtime state.
    pub fn reset(&self) {
        self.inner
            .reset_epoch
            .set(self.inner.reset_epoch.get().wrapping_add(1));
        let pd = std::mem::take(&mut *self.inner.pending_disposals.borrow_mut());
        let ped = std::mem::take(&mut *self.inner.pending_effect_disposals.borrow_mut());
        let pollers = std::mem::take(&mut *self.inner.async_pollers.borrow_mut());
        let frame_cbs = std::mem::take(&mut *self.inner.frame_callbacks.borrow_mut());
        drop((pd, ped, pollers, frame_cbs));
        self.inner.waker_state.clear_tasks();
        let (old_rt, cleanups) = self.inner.runtime.borrow_mut().reset_in_place();
        drop(old_rt);
        self.enter(|| {
            for cb in cleanups.scope {
                cb();
            }
            for cb in cleanups.deferred {
                cb();
            }
        });
    }
}

impl Default for ReactiveSession {
    fn default() -> Self {
        Self::new()
    }
}

/// Returns the [`RuntimeId`] of the currently active reactive session on this thread.
pub fn current_runtime_id() -> RuntimeId {
    active_session().id()
}

/// Returns a thread-safe [`SessionWakeHandle`] for the currently active reactive session.
pub fn current_wake_handle() -> SessionWakeHandle {
    active_session().wake_handle()
}

pub(crate) fn has_entered_session() -> bool {
    SESSION_STACK
        .try_with(|stack| !stack.borrow().is_empty())
        .unwrap_or(false)
}

pub(crate) fn session_for_generation(generation: u32) -> Option<ReactiveSession> {
    if generation == 0 {
        return None;
    }
    let tag = (generation >> SESSION_TAG_SHIFT) as usize;
    if tag == 0 {
        return THREAD_SESSIONS
            .try_with(|table| {
                let tbl = table.try_borrow().ok()?;
                let inner = tbl.fallback_owners.get(&generation)?.upgrade()?;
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

pub(crate) fn drain_deferred_drops_only() {
    loop {
        let (drops, val_drops, cleanups) = RUNTIME
            .try_with(|rt| {
                rt.try_borrow_mut()
                    .ok()
                    .map(|mut g| {
                        (
                            std::mem::take(&mut g.deferred_drops),
                            std::mem::take(&mut g.deferred_value_drops),
                            std::mem::take(&mut g.deferred_cleanups),
                        )
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        if drops.is_empty() && val_drops.is_empty() && cleanups.is_empty() {
            break;
        }
        for cb in cleanups {
            cb();
        }
        drop(drops);
        drop(val_drops);
    }
}

pub(crate) fn flush_deferred_scope_disposals() {
    let _ = try_with_active_session(flush_session_disposals);
}

pub(crate) fn flush_session_disposals(sess: &ReactiveSession) {
    loop {
        let pending_scopes: Vec<ScopeId> = {
            let mut list = sess.inner.pending_disposals.borrow_mut();
            std::mem::take(&mut *list)
        };
        let pending_effects: Vec<SubscriberId> = {
            let mut list = sess.inner.pending_effect_disposals.borrow_mut();
            std::mem::take(&mut *list)
        };
        if pending_scopes.is_empty() && pending_effects.is_empty() {
            break;
        }
        let Ok(mut rt) = sess.inner.runtime.try_borrow_mut() else {
            sess.inner
                .pending_disposals
                .borrow_mut()
                .extend(pending_scopes);
            sess.inner
                .pending_effect_disposals
                .borrow_mut()
                .extend(pending_effects);
            break;
        };
        for scope_id in pending_scopes {
            rt.dispose_scope_recursive(scope_id);
        }
        for sub_id in pending_effects {
            rt.dispose_subscriber(sub_id);
        }
        drop(rt);
        sess.enter(drain_deferred_drops_only);
    }
}

pub(crate) fn drain_deferred_drops() {
    drain_deferred_drops_only();
    flush_deferred_scope_disposals();
}

pub(crate) fn is_scope_alive_raw(scope_id: ScopeId) -> bool {
    if scope_id == ScopeId::ROOT {
        return true;
    }
    let Some(sess) = session_for_generation(scope_id.generation) else {
        return false;
    };
    sess.inner
        .runtime
        .try_borrow()
        .is_ok_and(|rt| rt.is_scope_alive(scope_id))
}

pub(crate) fn register_session_async_poller(poll: impl Fn() -> (bool, bool) + 'static) {
    let sess = active_session();
    let scope_id = sess.inner.runtime.borrow_mut().active_scope_id_mut();
    let dead = {
        let mut list = sess.inner.async_pollers.borrow_mut();
        let mut dead = Vec::new();
        let mut idx = 0_usize;
        while idx < list.len() {
            if is_scope_alive_raw(list[idx].scope_id) {
                idx += 1;
            } else {
                dead.push(list.swap_remove(idx));
            }
        }
        list.push(ScopedAsyncPoller {
            scope_id,
            poll: Box::new(poll),
        });
        dead
    };
    drop(dead);
}

pub(crate) fn live_async_poller_count() -> usize {
    let sess = active_session();
    let Ok(list) = sess.inner.async_pollers.try_borrow() else {
        return 0;
    };
    list.iter()
        .filter(|e| is_scope_alive_raw(e.scope_id))
        .count()
}
