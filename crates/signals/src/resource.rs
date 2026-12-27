//! Declarative asynchronous derived `Resource<T>` with strict generation-based cancellation
//! and zero-allocation read-only signal exposure (`AGENTS.md` / Wave 3).

use crate::frame_clock::register_async_poller_with_retention;
use crate::runtime::session_hub::{current_wake_handle, SessionWakeHandle};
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

struct SessionBoundFuture {
    session: crate::ReactiveSession,
    inner: Option<Pin<Box<dyn Future<Output = ()>>>>,
}

impl Future for SessionBoundFuture {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.as_mut().get_mut();
        let session = this.session.clone();
        session.enter(|| {
            let Some(fut) = this.inner.as_mut() else {
                return Poll::Ready(());
            };
            match fut.as_mut().poll(cx) {
                Poll::Ready(()) => {
                    this.inner = None;
                    Poll::Ready(())
                }
                Poll::Pending => Poll::Pending,
            }
        })
    }
}

impl Drop for SessionBoundFuture {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.take() {
            let session = self.session.clone();
            session.enter(|| drop(inner));
        }
    }
}

fn spawn_in_current_session(fut: Pin<Box<dyn Future<Output = ()>>>) {
    if let Some(spawner) = LOCAL_FUTURE_SPAWNER.with(Cell::get) {
        let session = crate::ReactiveSession::current();
        spawner(Box::pin(SessionBoundFuture {
            session,
            inner: Some(fut),
        }));
    }
}

/// Registers a host-provided single-threaded local future executor (used by `krui-web` on `wasm32`).
pub fn register_local_future_spawner(spawner: LocalFutureSpawner) {
    LOCAL_FUTURE_SPAWNER.with(|slot| slot.set(Some(spawner)));
}

pub(crate) fn current_local_future_spawner() -> Option<LocalFutureSpawner> {
    LOCAL_FUTURE_SPAWNER
        .with(Cell::get)
        .map(|_| spawn_in_current_session as LocalFutureSpawner)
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

struct ResourceRuntime<T: 'static> {
    owner_scope: Scope,
    gen_ref: Rc<Cell<u64>>,
    active_slot: ActiveFutureSlot<T>,
    local_waker: LocalWakeSlot,
    data: Signal<Option<T>>,
    loading: Signal<bool>,
}

impl<T: 'static> Clone for ResourceRuntime<T> {
    fn clone(&self) -> Self {
        Self {
            owner_scope: self.owner_scope,
            gen_ref: Rc::clone(&self.gen_ref),
            active_slot: Rc::clone(&self.active_slot),
            local_waker: Rc::clone(&self.local_waker),
            data: self.data,
            loading: self.loading,
        }
    }
}

struct CancellableResourceFuture<T: 'static> {
    runtime: ResourceRuntime<T>,
    expected_gen: u64,
    fut: Option<Pin<Box<dyn Future<Output = T>>>>,
}

impl<T: 'static> Future for CancellableResourceFuture<T> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.as_mut().get_mut();
        if this.runtime.gen_ref.get() != this.expected_gen
            || !is_scope_alive(this.runtime.owner_scope.id())
        {
            this.fut = None;
            return Poll::Ready(());
        }
        if let Ok(mut slot) = this.runtime.local_waker.try_borrow_mut() {
            *slot = Some(cx.waker().clone());
        }
        let Some(fut) = this.fut.as_mut() else {
            return Poll::Ready(());
        };
        match fut.as_mut().poll(cx) {
            Poll::Ready(val) => {
                if let Ok(mut slot) = this.runtime.local_waker.try_borrow_mut() {
                    *slot = None;
                }
                this.fut = None;
                let _ = this.runtime.commit(this.expected_gen, val);
                Poll::Ready(())
            }
            Poll::Pending => {
                if this.runtime.gen_ref.get() != this.expected_gen
                    || !is_scope_alive(this.runtime.owner_scope.id())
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
        let runtime = ResourceRuntime {
            owner_scope,
            gen_ref: Rc::new(Cell::new(0_u64)),
            active_slot: Rc::new(RefCell::new(None)),
            local_waker: Rc::new(RefCell::new(None)),
            data,
            loading,
        };
        let last_inputs: Rc<RefCell<Option<(S, u64)>>> = Rc::new(RefCell::new(None));

        let cleanup_runtime = runtime.clone();
        owner_scope.on_cleanup(move || {
            let _ = cleanup_runtime.advance_generation();
        });

        let _effect = owner_scope.run(|| {
            Effect::new(move || {
                let src = source();
                let tick = refetch_tick.get();
                if is_same_resource_input(&last_inputs, &src, tick) {
                    return;
                }
                *last_inputs.borrow_mut() = Some((src.clone(), tick));
                untracked(|| runtime.launch(fetcher(src)));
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

impl<T: 'static> ResourceRuntime<T> {
    fn advance_generation(&self) -> u64 {
        let next_gen = self.gen_ref.get().wrapping_add(1);
        self.gen_ref.set(next_gen);
        if let Ok(mut slot) = self.active_slot.try_borrow_mut() {
            *slot = None;
        }
        if let Ok(mut w_slot) = self.local_waker.try_borrow_mut() {
            if let Some(w) = w_slot.take() {
                w.wake();
            }
        }
        next_gen
    }

    fn commit(&self, expected_gen: u64, val: T) -> bool {
        if self.gen_ref.get() != expected_gen || !is_scope_alive(self.owner_scope.id()) {
            return false;
        }
        let data = self.data;
        let loading = self.loading;
        batch(|| {
            data.set(Some(val));
            loading.set_if_changed(false);
        });
        true
    }

    fn launch<Fut: Future<Output = T> + 'static>(&self, raw_fut: Fut) {
        let next_gen = self.advance_generation();
        let mut fut: Pin<Box<dyn Future<Output = T>>> = Box::pin(raw_fut);
        let waker_state = Arc::new(ResourceWaker {
            woken: AtomicBool::new(false),
            wake_handle: current_wake_handle(),
        });
        let waker = Waker::from(Arc::clone(&waker_state));
        let mut cx = Context::from_waker(&waker);

        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(val) => {
                let _ = self.commit(next_gen, val);
            }
            Poll::Pending => {
                if self.gen_ref.get() != next_gen || !is_scope_alive(self.owner_scope.id()) {
                    return;
                }
                self.loading.set_if_changed(true);
                self.schedule_pending(next_gen, fut, waker_state);
            }
        }
    }

    fn schedule_pending(
        &self,
        next_gen: u64,
        fut: Pin<Box<dyn Future<Output = T>>>,
        waker_state: Arc<ResourceWaker>,
    ) {
        if let Some(spawn_local) = current_local_future_spawner() {
            spawn_local(Box::pin(CancellableResourceFuture {
                runtime: self.clone(),
                expected_gen: next_gen,
                fut: Some(fut),
            }));
            return;
        }

        *self.active_slot.borrow_mut() = Some(InFlightFuture {
            generation: next_gen,
            future: fut,
        });

        let rt = self.clone();
        self.owner_scope.run(|| {
            register_async_poller_with_retention(move || {
                if !is_scope_alive(rt.owner_scope.id()) || rt.gen_ref.get() != next_gen {
                    clear_slot_if_gen(&rt.active_slot, next_gen);
                    return (false, false);
                }
                let Some(mut in_flight) = take_slot_if_gen(&rt.active_slot, next_gen) else {
                    return (false, false);
                };
                waker_state.woken.store(false, Ordering::Release);
                let waker = Waker::from(Arc::clone(&waker_state));
                let mut cx = Context::from_waker(&waker);
                match in_flight.future.as_mut().poll(&mut cx) {
                    Poll::Ready(val) => {
                        let committed = rt.commit(next_gen, val);
                        (false, committed)
                    }
                    Poll::Pending => {
                        if rt.gen_ref.get() == next_gen && is_scope_alive(rt.owner_scope.id()) {
                            *rt.active_slot.borrow_mut() = Some(in_flight);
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

impl crate::Scope {
    /// Creates a reactive asynchronous [`Resource<T>`] owned by this `Scope`.
    pub fn resource<S, T, Fut>(
        self,
        source: impl Fn() -> S + 'static,
        fetcher: impl Fn(S) -> Fut + 'static,
    ) -> Resource<T>
    where
        S: PartialEq + Clone + 'static,
        T: 'static,
        Fut: std::future::Future<Output = T> + 'static,
    {
        self.run(|| Resource::new(source, fetcher))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ReactiveSession;
    use std::task::Waker;

    thread_local! {
        static TEST_SPAWNED_FUTURES: RefCell<Vec<Pin<Box<dyn Future<Output = ()>>>>> =
            const { RefCell::new(Vec::new()) };
    }

    fn enqueue_test_future(fut: Pin<Box<dyn Future<Output = ()>>>) {
        TEST_SPAWNED_FUTURES.with(|q| q.borrow_mut().push(fut));
    }

    struct LocalSpawnerGuard(Option<LocalFutureSpawner>);

    impl LocalSpawnerGuard {
        fn install() -> Self {
            TEST_SPAWNED_FUTURES.with(|q| q.borrow_mut().clear());
            let prev = LOCAL_FUTURE_SPAWNER.with(|s| s.replace(Some(enqueue_test_future)));
            Self(prev)
        }
    }

    impl Drop for LocalSpawnerGuard {
        fn drop(&mut self) {
            let prev = self.0.take();
            LOCAL_FUTURE_SPAWNER.with(|s| s.set(prev));
            TEST_SPAWNED_FUTURES.with(|q| q.borrow_mut().clear());
        }
    }

    fn drain_test_futures_once() {
        let mut futs = TEST_SPAWNED_FUTURES.with(|q| std::mem::take(&mut *q.borrow_mut()));
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        futs.retain_mut(|f| f.as_mut().poll(&mut cx).is_pending());
        if !futs.is_empty() {
            TEST_SPAWNED_FUTURES.with(|q| q.borrow_mut().extend(futs));
        }
    }

    #[test]
    fn local_spawner_reenters_isolated_session_for_resource_outside_enter() {
        let _guard = LocalSpawnerGuard::install();
        let sess = ReactiveSession::new();
        let (root_res, child_res) = sess.enter(|| {
            let r1 = Resource::new(
                || (),
                |()| {
                    let polled = Rc::new(Cell::new(false));
                    std::future::poll_fn(move |_| {
                        if polled.replace(true) {
                            Poll::Ready(42_u32)
                        } else {
                            Poll::Pending
                        }
                    })
                },
            );
            let child = Scope::new();
            let r2 = child.resource(
                || (),
                |()| {
                    let polled = Rc::new(Cell::new(false));
                    std::future::poll_fn(move |_| {
                        if polled.replace(true) {
                            Poll::Ready(99_u32)
                        } else {
                            Poll::Pending
                        }
                    })
                },
            );
            (r1, r2)
        });

        sess.enter(|| {
            assert_eq!(root_res.get(), None);
            assert!(root_res.is_loading());
            assert_eq!(child_res.get(), None);
            assert!(child_res.is_loading());
        });

        // Simulate JS microtask polling when SESSION_STACK is empty (outside `sess.enter`).
        drain_test_futures_once();

        sess.enter(|| {
            assert_eq!(root_res.get(), Some(42));
            assert!(!root_res.is_loading());
            assert_eq!(child_res.get(), Some(99));
            assert!(!child_res.is_loading());
        });
    }

    #[test]
    fn local_spawner_reenters_isolated_session_for_signals_and_effects() {
        let _guard = LocalSpawnerGuard::install();
        let sess = ReactiveSession::new();
        let observed = Rc::new(Cell::new(0_u32));
        let observed_eff = Rc::clone(&observed);

        let sig = sess.enter(|| {
            let s = Signal::new(1_u32);
            let _ = Effect::new(move || {
                observed_eff.set(s.get());
            });
            let spawner = current_local_future_spawner().expect("test spawner installed");
            let polled = Rc::new(Cell::new(false));
            spawner(Box::pin(std::future::poll_fn(move |_| {
                if polled.replace(true) {
                    s.set(77);
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })));
            s
        });

        assert_eq!(observed.get(), 1);
        drain_test_futures_once();
        assert_eq!(observed.get(), 1);
        drain_test_futures_once();
        assert_eq!(observed.get(), 77);
        assert_eq!(sess.enter(|| sig.get()), 77);
    }
}
