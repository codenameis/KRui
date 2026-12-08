//! Declarative asynchronous derived `Resource<T>` with strict generation-based cancellation
//! and zero-allocation read-only signal exposure (`AGENTS.md` / Wave 3).

use crate::frame_clock::register_async_poller_with_retention;
use crate::session_hub::{current_wake_handle, SessionWakeHandle};
use crate::{batch, is_scope_alive, untracked, Effect, Scope, Signal};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

/// Local single-threaded async task spawner hook registered by WASM hosts (`wasm-bindgen-futures`).
pub type LocalFutureSpawner = fn(Pin<Box<dyn Future<Output = ()>>>);

thread_local! {
    static LOCAL_FUTURE_SPAWNER: Cell<Option<LocalFutureSpawner>> = const { Cell::new(None) };
}

/// Registers a host-provided single-threaded local future executor (used by `krui-web` on `wasm32`).
pub fn register_local_future_spawner(spawner: LocalFutureSpawner) {
    LOCAL_FUTURE_SPAWNER.with(|slot| slot.set(Some(spawner)));
}

pub(crate) fn current_local_future_spawner() -> Option<LocalFutureSpawner> {
    LOCAL_FUTURE_SPAWNER.with(Cell::get)
}

struct ResourceWaker {
    woken: AtomicBool,
    wake_handle: SessionWakeHandle,
}

impl Wake for ResourceWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.woken.store(true, Ordering::Release);
        self.wake_handle.wake();
    }
}

struct InFlightFuture<T> {
    generation: u64,
    future: Pin<Box<dyn Future<Output = T>>>,
}

type ActiveFutureSlot<T> = Rc<RefCell<Option<InFlightFuture<T>>>>;
type LocalWakeSlot = Rc<RefCell<Option<Waker>>>;

struct CancellableResourceFuture<T: 'static> {
    owner_scope: Scope,
    gen_ref: Rc<Cell<u64>>,
    expected_gen: u64,
    local_waker: LocalWakeSlot,
    fut: Option<Pin<Box<dyn Future<Output = T>>>>,
    data: Signal<Option<T>>,
    loading: Signal<bool>,
}

impl<T: 'static> Future for CancellableResourceFuture<T> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.as_mut().get_mut();
        if this.gen_ref.get() != this.expected_gen || !is_scope_alive(this.owner_scope.id()) {
            this.fut = None;
            return Poll::Ready(());
        }
        if let Ok(mut slot) = this.local_waker.try_borrow_mut() {
            *slot = Some(cx.waker().clone());
        }
        let Some(fut) = this.fut.as_mut() else {
            return Poll::Ready(());
        };
        match fut.as_mut().poll(cx) {
            Poll::Ready(val) => {
                if let Ok(mut slot) = this.local_waker.try_borrow_mut() {
                    *slot = None;
                }
                this.fut = None;
                let _ = commit_resource_value(
                    this.owner_scope,
                    &this.gen_ref,
                    this.expected_gen,
                    this.data,
                    this.loading,
                    val,
                );
                Poll::Ready(())
            }
            Poll::Pending => {
                if this.gen_ref.get() != this.expected_gen || !is_scope_alive(this.owner_scope.id())
                {
                    this.fut = None;
                    return Poll::Ready(());
                }
                Poll::Pending
            }
        }
    }
}

/// Read-only reactive handle representing a tracked asynchronous computation.
///
/// Re-evaluates automatically when signals read inside `source` change, canceling or discarding any
/// slower out-of-order in-flight `Future` via a strictly monotonic `generation_id`.
///
/// Strictly `!Send` and `!Sync` so resources remain confined to their owning UI thread.
///
/// ```compile_fail
/// use krui_signals::Resource;
/// fn assert_send<T: Send>() {}
/// assert_send::<Resource<i32>>();
/// ```
pub struct Resource<T: 'static> {
    data: Signal<Option<T>>,
    loading: Signal<bool>,
    refetch_tick: Signal<u64>,
    _marker: PhantomData<*const T>,
}

impl<T: 'static> Clone for Resource<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static> Copy for Resource<T> {}

impl<T: 'static> Resource<T> {
    /// Creates a new [`Resource<T>`] owned by the currently active [`Scope`].
    ///
    /// - `source`: reactive closure tracking dependency `Signal`s and returning key/input `S`.
    /// - `fetcher`: maps `S` into a `Future<Output = T>` (runs outside reactive tracking).
    ///
    /// Out-of-order responses whose `generation_id` has been superseded or whose owning `Scope`
    /// has disposed are guaranteed to be dropped without mutating `data`.
    pub fn new<S, Fut>(
        source: impl Fn() -> S + 'static,
        fetcher: impl Fn(S) -> Fut + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + 'static,
        Fut: Future<Output = T> + 'static,
    {
        let owner_scope = Scope::current();
        let data = Signal::new(None);
        let loading = Signal::new(false);
        let refetch_tick = Signal::new(0_u64);
        let generation = Rc::new(Cell::new(0_u64));
        let active_future: ActiveFutureSlot<T> = Rc::new(RefCell::new(None));
        let local_waker: LocalWakeSlot = Rc::new(RefCell::new(None));
        let last_inputs: Rc<RefCell<Option<(S, u64)>>> = Rc::new(RefCell::new(None));

        let gen_cleanup = Rc::clone(&generation);
        let active_cleanup = Rc::clone(&active_future);
        let waker_cleanup = Rc::clone(&local_waker);
        owner_scope.on_cleanup(move || {
            gen_cleanup.set(gen_cleanup.get().wrapping_add(1));
            if let Ok(mut slot) = active_cleanup.try_borrow_mut() {
                *slot = None;
            }
            if let Ok(mut w_slot) = waker_cleanup.try_borrow_mut() {
                if let Some(w) = w_slot.take() {
                    w.wake();
                }
            }
        });

        let gen_eff = Rc::clone(&generation);
        let active_eff = Rc::clone(&active_future);
        let waker_eff = Rc::clone(&local_waker);
        let _effect = owner_scope.run(|| {
            Effect::new(move || {
                let src = source();
                let tick = refetch_tick.get();
                if is_same_resource_input(&last_inputs, &src, tick) {
                    return;
                }
                *last_inputs.borrow_mut() = Some((src.clone(), tick));
                untracked(|| {
                    launch_resource_fetch(
                        owner_scope,
                        &gen_eff,
                        &active_eff,
                        &waker_eff,
                        fetcher(src),
                        data,
                        loading,
                    );
                });
            })
        });

        Self {
            data,
            loading,
            refetch_tick,
            _marker: PhantomData,
        }
    }

    /// Reads and clones the latest fetched value (subscribing the active `Effect` or `Computed`).
    pub fn get(&self) -> Option<T>
    where
        T: Clone,
    {
        self.data.get()
    }

    /// Reads and clones the latest fetched value without subscribing to reactive tracking.
    pub fn get_untracked(&self) -> Option<T>
    where
        T: Clone,
    {
        self.data.get_untracked()
    }

    /// Borrows the current `Option<T>` inside `f` while tracking reactive reads.
    pub fn with<R>(&self, f: impl FnOnce(&Option<T>) -> R) -> R {
        self.data.with(f)
    }

    /// Returns `true` while the latest fetch generation is still pending (tracks reactively).
    pub fn is_loading(&self) -> bool {
        self.loading.get()
    }

    /// Forces a fresh asynchronous fetch for the current `source` value.
    pub fn refetch(&self) {
        self.refetch_tick.update(|n| *n = n.wrapping_add(1));
    }
}

fn is_same_resource_input<S: PartialEq>(
    slot: &Rc<RefCell<Option<(S, u64)>>>,
    src: &S,
    tick: u64,
) -> bool {
    slot.borrow()
        .as_ref()
        .is_some_and(|(prev_s, prev_t)| *prev_t == tick && prev_s == src)
}

fn commit_resource_value<T: 'static>(
    owner_scope: Scope,
    gen_ref: &Cell<u64>,
    expected_gen: u64,
    data: Signal<Option<T>>,
    loading: Signal<bool>,
    val: T,
) -> bool {
    if gen_ref.get() != expected_gen || !is_scope_alive(owner_scope.id()) {
        return false;
    }
    batch(|| {
        data.set(Some(val));
        loading.set_if_changed(false);
    });
    true
}

fn launch_resource_fetch<T: 'static, Fut: Future<Output = T> + 'static>(
    owner_scope: Scope,
    gen_ref: &Rc<Cell<u64>>,
    active_slot: &ActiveFutureSlot<T>,
    local_waker: &LocalWakeSlot,
    raw_fut: Fut,
    data: Signal<Option<T>>,
    loading: Signal<bool>,
) {
    let next_gen = gen_ref.get().wrapping_add(1);
    gen_ref.set(next_gen);
    *active_slot.borrow_mut() = None;
    if let Ok(mut w_slot) = local_waker.try_borrow_mut() {
        if let Some(w) = w_slot.take() {
            w.wake();
        }
    }

    let mut fut: Pin<Box<dyn Future<Output = T>>> = Box::pin(raw_fut);
    let waker_state = Arc::new(ResourceWaker {
        woken: AtomicBool::new(false),
        wake_handle: current_wake_handle(),
    });
    let waker = Waker::from(Arc::clone(&waker_state));
    let mut cx = Context::from_waker(&waker);

    match fut.as_mut().poll(&mut cx) {
        Poll::Ready(val) => {
            let _ = commit_resource_value(owner_scope, gen_ref, next_gen, data, loading, val);
        }
        Poll::Pending => {
            if gen_ref.get() != next_gen || !is_scope_alive(owner_scope.id()) {
                return;
            }
            loading.set_if_changed(true);
            schedule_pending_resource(
                owner_scope,
                next_gen,
                Rc::clone(gen_ref),
                Rc::clone(active_slot),
                Rc::clone(local_waker),
                fut,
                waker_state,
                data,
                loading,
            );
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Passes typed resource state explicitly without an intermediate wrapper struct"
)]
fn schedule_pending_resource<T: 'static>(
    owner_scope: Scope,
    next_gen: u64,
    gen_ref: Rc<Cell<u64>>,
    active_slot: ActiveFutureSlot<T>,
    local_waker: LocalWakeSlot,
    fut: Pin<Box<dyn Future<Output = T>>>,
    waker_state: Arc<ResourceWaker>,
    data: Signal<Option<T>>,
    loading: Signal<bool>,
) {
    if let Some(spawn_local) = current_local_future_spawner() {
        spawn_local(Box::pin(CancellableResourceFuture {
            owner_scope,
            gen_ref,
            expected_gen: next_gen,
            local_waker,
            fut: Some(fut),
            data,
            loading,
        }));
        return;
    }

    *active_slot.borrow_mut() = Some(InFlightFuture {
        generation: next_gen,
        future: fut,
    });

    owner_scope.run(|| {
        register_async_poller_with_retention(move || {
            if !is_scope_alive(owner_scope.id()) || gen_ref.get() != next_gen {
                clear_slot_if_gen(&active_slot, next_gen);
                return (false, false);
            }
            let Some(mut in_flight) = take_slot_if_gen(&active_slot, next_gen) else {
                return (false, false);
            };
            waker_state.woken.store(false, Ordering::Release);
            let waker = Waker::from(Arc::clone(&waker_state));
            let mut cx = Context::from_waker(&waker);
            match in_flight.future.as_mut().poll(&mut cx) {
                Poll::Ready(val) => {
                    let committed =
                        commit_resource_value(owner_scope, &gen_ref, next_gen, data, loading, val);
                    (false, committed)
                }
                Poll::Pending => {
                    if gen_ref.get() == next_gen && is_scope_alive(owner_scope.id()) {
                        *active_slot.borrow_mut() = Some(in_flight);
                        if waker_state.woken.swap(false, Ordering::AcqRel) {
                            waker_state.wake_handle.wake();
                        }
                        (true, false)
                    } else {
                        (false, false)
                    }
                }
            }
        });
    });
}

fn clear_slot_if_gen<T>(slot: &ActiveFutureSlot<T>, target_gen: u64) {
    if let Ok(mut guard) = slot.try_borrow_mut() {
        if guard.as_ref().is_some_and(|f| f.generation == target_gen) {
            *guard = None;
        }
    }
}

fn take_slot_if_gen<T>(slot: &ActiveFutureSlot<T>, target_gen: u64) -> Option<InFlightFuture<T>> {
    let mut guard = slot.try_borrow_mut().ok()?;
    if guard.as_ref().is_some_and(|f| f.generation == target_gen) {
        guard.take()
    } else {
        None
    }
}
