//! Unidirectional component port types (`Prop`, `Emit`, `Use`, `Provide`, `Async`, `Job`).

use crate::bridge::{AbortToken, CompletedJob, ComponentId};
use crate::runtime_handle::RuntimeHandle;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::ops::Deref;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Read-only input port passed from a component's direct parent.
///
/// Implements `Deref<Target = T>` only (`DerefMut` is intentionally omitted) so child components
/// cannot mutate parent-owned inputs.
pub struct Prop<T> {
    value: T,
    dirty: bool,
}

impl<T: Default> Default for Prop<T> {
    fn default() -> Self {
        Self {
            value: T::default(),
            dirty: true,
        }
    }
}

impl<T: fmt::Debug> fmt::Debug for Prop<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Prop")
            .field("value", &self.value)
            .field("dirty", &self.dirty)
            .finish()
    }
}

impl<T> Deref for Prop<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.value
    }
}

impl<T> Prop<T> {
    /// Constructs a `Prop<T>` initialized with a macro-supplied default value.
    #[doc(hidden)]
    #[must_use]
    pub fn __with_default(value: T) -> Self {
        Self { value, dirty: true }
    }

    /// Updates the stored value only when `next != self.value`, marking dirty on real changes.
    #[doc(hidden)]
    pub fn __update_if_changed(&mut self, next: &T) -> bool
    where
        T: PartialEq + Clone,
    {
        if self.value == *next {
            return false;
        }
        self.value.clone_from(next);
        self.dirty = true;
        true
    }

    /// Updates the stored string-compatible prop from a static `.htmlx` literal without allocating when unchanged.
    #[doc(hidden)]
    pub fn __update_from_static_str(&mut self, next: &'static str) -> bool
    where
        T: StaticStrPropTarget,
    {
        if T::update_prop_from_static_str(&mut self.value, next) {
            self.dirty = true;
            return true;
        }
        false
    }

    /// Consumes and returns whether the prop changed since the previous reconcile pass.
    #[doc(hidden)]
    pub fn __take_dirty(&mut self) -> bool {
        std::mem::replace(&mut self.dirty, false)
    }
}

/// Zero-cost adapter permitting static quoted `.htmlx` strings on `Prop<&'static str>` and `Prop<String>`.
#[doc(hidden)]
pub trait StaticStrPropTarget {
    fn update_prop_from_static_str(slot: &mut Self, next: &'static str) -> bool;
}

impl StaticStrPropTarget for &'static str {
    #[inline]
    fn update_prop_from_static_str(slot: &mut Self, next: &'static str) -> bool {
        if *slot == next {
            return false;
        }
        *slot = next;
        true
    }
}

impl StaticStrPropTarget for String {
    #[inline]
    fn update_prop_from_static_str(slot: &mut Self, next: &'static str) -> bool {
        if slot.as_str() == next {
            return false;
        }
        slot.clear();
        slot.push_str(next);
        true
    }
}

/// One-way upward event queue drained by the component's direct parent within the same frame turn.
pub struct Emit<T> {
    queue: Vec<T>,
}

impl<T> Default for Emit<T> {
    fn default() -> Self {
        Self { queue: Vec::new() }
    }
}

impl<T> Emit<T> {
    /// Enqueues a single event payload for the direct parent handler.
    pub fn emit(&mut self, value: T) {
        self.queue.push(value);
    }

    /// Drains all queued payloads in FIFO order during turn flush.
    #[doc(hidden)]
    pub fn __drain(&mut self) -> std::vec::Drain<'_, T> {
        self.queue.drain(..)
    }

    /// Returns a clone of the most recently queued payload without draining the queue.
    #[doc(hidden)]
    #[must_use]
    pub fn __last_cloned(&self) -> Option<T>
    where
        T: Clone,
    {
        self.queue.last().cloned()
    }

    /// Returns `true` when at least one emitted payload is waiting to be drained.
    #[doc(hidden)]
    pub fn __has_pending(&self) -> bool {
        !self.queue.is_empty()
    }
}

/// Shared service handle injected statically via [`Provide<S>`] into `#[derive(View)]` components.
pub struct Use<S: ?Sized + 'static> {
    inner: Arc<S>,
}

impl<S: ?Sized + 'static> Use<S> {
    /// Wraps an `Arc<S>` service implementation as an injectable [`Use<S>`] handle.
    #[must_use]
    pub fn from_arc(inner: Arc<S>) -> Self {
        Self { inner }
    }
}

impl<S: ?Sized + 'static> Clone for Use<S> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<S: ?Sized + 'static> Deref for Use<S> {
    type Target = S;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl<S: ?Sized + fmt::Debug + 'static> fmt::Debug for Use<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.inner, f)
    }
}

/// Compile-time service provider trait implemented on the application root context.
pub trait Provide<S: ?Sized + 'static> {
    /// Returns a cloned [`Use<S>`] handle for the requested service type `S`.
    fn provide(&self) -> Use<S>;
}

/// Cooperative cancellation flag passed into [`Async::new_cancellable`] worker closures.
#[derive(Clone, Debug)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    /// Returns `true` when the owning [`Job`] was superseded or dropped.
    #[inline]
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

type BoxedAsyncFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
type CancellableAsyncFactory<T> =
    Box<dyn FnOnce(CancelFlag) -> BoxedAsyncFuture<T> + Send + 'static>;

enum AsyncInner<T> {
    Plain(BoxedAsyncFuture<T>),
    Cancellable(CancellableAsyncFactory<T>),
}

/// Type-erased `Send` asynchronous operation returned by service methods and passed to [`Job::run`].
pub struct Async<T> {
    inner: AsyncInner<T>,
}

impl<T> Async<T> {
    /// Boxes a `Send + 'static` future for execution on the runtime's [`crate::AsyncWakeBridge`].
    #[must_use]
    pub fn new<F>(future: F) -> Self
    where
        F: Future<Output = T> + Send + 'static,
    {
        Self {
            inner: AsyncInner::Plain(Box::pin(future)),
        }
    }

    /// Creates a cooperatively cancellable [`Async<T>`] task receiving a [`CancelFlag`].
    #[must_use]
    pub fn new_cancellable<F, Fut>(factory: F) -> Self
    where
        F: FnOnce(CancelFlag) -> Fut + Send + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Self {
            inner: AsyncInner::Cancellable(Box::new(move |flag| Box::pin(factory(flag)))),
        }
    }

    /// Consumes the wrapper and returns the inner pinned future bound to an uncancelled flag.
    pub fn into_future(self) -> BoxedAsyncFuture<T> {
        self.into_future_with_cancel(CancelFlag(Arc::new(AtomicBool::new(false))))
    }

    /// Consumes the wrapper and instantiates the future with the owning job's [`CancelFlag`].
    pub fn into_future_with_cancel(self, cancel: CancelFlag) -> BoxedAsyncFuture<T> {
        match self.inner {
            AsyncInner::Plain(fut) => fut,
            AsyncInner::Cancellable(factory) => factory(cancel),
        }
    }
}

/// Single-slot latest-wins async task handle tied to a component's lifetime.
///
/// Re-running a slot cancels any previous in-flight task, and dropping the owning component
/// cancels active work immediately. When a task completes, the turn driver clears the slot
/// **before** invoking `on_done` so callbacks can safely re-run the same `Job` without conflict.
pub struct Job<C> {
    owner_id: ComponentId,
    slot_id: u32,
    generation: u64,
    running: bool,
    active_abort: Option<AbortToken>,
    runtime: Option<RuntimeHandle>,
    _marker: PhantomData<fn(&mut C)>,
}

impl<C: 'static> Job<C> {
    /// Constructs a slot bound to its owning component instance and runtime handle.
    #[doc(hidden)]
    #[must_use]
    pub fn __new_bound(owner_id: ComponentId, slot_id: u32, runtime: RuntimeHandle) -> Self {
        Self {
            owner_id,
            slot_id,
            generation: 0,
            running: false,
            active_abort: None,
            runtime: Some(runtime),
            _marker: PhantomData,
        }
    }

    /// Returns `true` while the most recently started task on this slot is still in flight.
    #[inline]
    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.running
    }

    /// Cancels any active task on this slot and schedules `task`, invoking `on_done` on the UI
    /// thread once `task` finishes (unless superseded or dropped first).
    pub fn run<T: Send + 'static>(&mut self, task: Async<T>, on_done: fn(&mut C, T)) {
        if let Some(prev) = self.active_abort.take() {
            prev.cancel();
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let Some(runtime) = self.runtime.clone() else {
            self.running = false;
            return;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancelled_for_task = Arc::clone(&cancelled);
        let runtime_for_task = runtime.clone();
        let bridge = runtime.async_bridge();
        let wake_bridge = Arc::clone(&bridge);
        let owner_id = self.owner_id;
        let slot_id = self.slot_id;
        let fut = task.into_future_with_cancel(CancelFlag(Arc::clone(&cancelled)));
        self.running = true;

        let wrapped = Box::pin(async move {
            let value = fut.await;
            if cancelled_for_task.load(Ordering::Acquire) {
                return;
            }
            let completed = CompletedJob {
                owner_id,
                slot_id,
                generation,
                apply: Box::new(move |any_comp| {
                    if let Some(comp) = any_comp.downcast_mut::<C>() {
                        on_done(comp, value);
                    }
                }),
            };
            runtime_for_task.push_completed_job(completed);
            wake_bridge.wake_ui();
        });
        let token = bridge.spawn_task(wrapped, cancelled);
        self.active_abort = Some(token);
    }

    /// Clears the slot state before callback invocation if `generation` matches the active run.
    #[doc(hidden)]
    pub fn __finish_if_current(&mut self, generation: u64) -> bool {
        if !self.running || self.generation != generation {
            return false;
        }
        self.running = false;
        self.active_abort = None;
        true
    }
}

impl<C> Drop for Job<C> {
    fn drop(&mut self) {
        if let Some(token) = self.active_abort.take() {
            token.cancel();
        }
        self.running = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::AsyncWakeBridge;
    use std::sync::Mutex;

    struct CaptureBridge {
        tasks: Mutex<Vec<Pin<Box<dyn Future<Output = ()> + Send + 'static>>>>,
        cancels: Mutex<Vec<Arc<AtomicBool>>>,
    }

    impl CaptureBridge {
        fn new() -> Self {
            Self {
                tasks: Mutex::new(Vec::new()),
                cancels: Mutex::new(Vec::new()),
            }
        }
    }

    impl AsyncWakeBridge for CaptureBridge {
        fn spawn_task(
            &self,
            task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
            cancelled: Arc<AtomicBool>,
        ) -> AbortToken {
            self.tasks.lock().expect("tasks").push(task);
            self.cancels
                .lock()
                .expect("cancels")
                .push(Arc::clone(&cancelled));
            AbortToken::new(cancelled, None)
        }

        fn wake_ui(&self) {}
    }

    struct DummyComp {
        job: Job<Self>,
        results: Vec<u32>,
        retriggered: bool,
    }

    impl DummyComp {
        fn on_first(&mut self, v: u32) {
            self.results.push(v);
            assert!(
                !self.job.is_running(),
                "Job slot must clear before on_done runs"
            );
            if !self.retriggered {
                self.retriggered = true;
                self.job.run(Async::new(async { 99 }), Self::on_second);
            }
        }

        fn on_second(&mut self, v: u32) {
            self.results.push(v);
        }
    }

    #[test]
    fn job_rerun_cancels_previous_and_clears_slot_before_callback() {
        let bridge = Arc::new(CaptureBridge::new());
        let runtime = RuntimeHandle::new(bridge.clone());
        let mut comp = DummyComp {
            job: Job::__new_bound(ComponentId(1), 0, runtime.clone()),
            results: Vec::new(),
            retriggered: false,
        };
        comp.job.run(Async::new(async { 1 }), DummyComp::on_first);
        comp.job.run(Async::new(async { 2 }), DummyComp::on_first);
        assert!(comp.job.is_running());

        let cancels = bridge.cancels.lock().expect("cancels");
        assert!(
            cancels[0].load(Ordering::Acquire),
            "first run must be cancelled"
        );
        assert!(
            !cancels[1].load(Ordering::Acquire),
            "latest run stays active"
        );
        drop(cancels);

        let tasks: Vec<_> = bridge.tasks.lock().expect("tasks").drain(..).collect();
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        for mut t in tasks {
            let poll = t.as_mut().poll(&mut cx);
            assert!(
                poll.is_ready(),
                "inline async fixture must complete in one poll"
            );
        }

        let completed = runtime.drain_completed_jobs();
        assert_eq!(
            completed.len(),
            1,
            "cancelled task must not enqueue completion"
        );
        for job in completed {
            assert!(comp.job.__finish_if_current(job.generation));
            (job.apply)(&mut comp);
        }
        assert_eq!(comp.results, vec![2]);
        assert!(
            comp.job.is_running(),
            "callback re-trigger started second job"
        );
    }
}
