//! Pure Rust thread-safe reactive broadcast hubs backing `AsyncWatch` and `AsyncSubscription`.
//!
//! Zero KRui UI/Signal dependencies: uses only `std::sync` + `std::task::Waker` + `futures_core::Stream`.

use futures_core::Stream;
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::task::{Context, Poll, Waker};

const MAX_EVENT_QUEUE: usize = 256;

struct LatestSlot<T> {
    pending: Option<T>,
    waker: Option<Waker>,
}

struct LatestInner<T> {
    current: T,
    next_id: u64,
    slots: Vec<(u64, Arc<Mutex<LatestSlot<T>>>)>,
    activity: Arc<AtomicU64>,
}

/// Thread-safe latest-value broadcast hub whose subscribers implement [`Stream`].
pub struct LatestHub<T> {
    inner: Arc<Mutex<LatestInner<T>>>,
}

impl<T: Clone + Send + 'static> Clone for LatestHub<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T: Clone + Send + 'static> LatestHub<T> {
    /// Creates a new latest-value hub seeded with `initial`.
    #[must_use]
    pub fn new(initial: T) -> Self {
        Self::new_with_activity(initial, Arc::new(AtomicU64::new(0)))
    }

    /// Creates a new latest-value hub sharing an atomic `activity` counter.
    #[must_use]
    pub fn new_with_activity(initial: T, activity: Arc<AtomicU64>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(LatestInner {
                current: initial,
                next_id: 1,
                slots: Vec::new(),
                activity,
            })),
        }
    }

    /// Returns a clone of the most recently published value.
    #[must_use]
    pub fn current(&self) -> T {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.current.clone()
    }

    /// Stores `value` and wakes all active [`LatestStream`] subscribers.
    pub fn publish(&self, value: T) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.current = value.clone();
        if !guard.slots.is_empty() {
            guard.activity.fetch_add(1, Ordering::Release);
        }
        for (_, slot) in &guard.slots {
            let mut s = slot.lock().unwrap_or_else(PoisonError::into_inner);
            s.pending = Some(value.clone());
            if let Some(waker) = s.waker.take() {
                waker.wake();
            }
        }
    }

    /// Reads the current state, mutates it atomically under lock, and publishes if changed.
    pub fn update<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let out = f(&mut guard.current);
        let next = guard.current.clone();
        if !guard.slots.is_empty() {
            guard.activity.fetch_add(1, Ordering::Release);
        }
        for (_, slot) in &guard.slots {
            let mut s = slot.lock().unwrap_or_else(PoisonError::into_inner);
            s.pending = Some(next.clone());
            if let Some(waker) = s.waker.take() {
                waker.wake();
            }
        }
        out
    }

    /// Returns `true` when at least one active stream subscriber still has an unpolled item.
    #[must_use]
    pub fn has_unpolled_items(&self) -> bool {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.slots.iter().any(|(_, slot)| {
            slot.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pending
                .is_some()
        })
    }

    /// Subscribes to subsequent updates published on this hub.
    #[must_use]
    pub fn subscribe(&self) -> LatestStream<T> {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let id = guard.next_id;
        guard.next_id = guard.next_id.wrapping_add(1).max(1);
        let slot = Arc::new(Mutex::new(LatestSlot {
            pending: None,
            waker: None,
        }));
        guard.slots.push((id, Arc::clone(&slot)));
        LatestStream {
            id,
            slot,
            hub: Arc::downgrade(&self.inner),
        }
    }

    /// Returns the count of currently live stream subscriptions.
    #[must_use]
    pub fn subscriber_count(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .slots
            .len()
    }
}

/// Owned [`Stream`] handle unregistering its subscriber slot deterministically on `Drop`.
pub struct LatestStream<T> {
    id: u64,
    slot: Arc<Mutex<LatestSlot<T>>>,
    hub: Weak<Mutex<LatestInner<T>>>,
}

impl<T> Drop for LatestStream<T> {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.upgrade() {
            let mut guard = hub.lock().unwrap_or_else(PoisonError::into_inner);
            guard.slots.retain(|(sid, _)| *sid != self.id);
        }
    }
}

impl<T: Send + 'static> Stream for LatestStream<T> {
    type Item = T;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let mut s = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(item) = s.pending.take() {
            return Poll::Ready(Some(item));
        }
        s.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

struct EventSlot<T> {
    queue: VecDeque<T>,
    waker: Option<Waker>,
}

struct EventInner<T> {
    next_id: u64,
    slots: Vec<(u64, Arc<Mutex<EventSlot<T>>>)>,
}

/// Thread-safe bounded-queue event broadcast hub backing [`Stream`] subscriptions.
pub struct EventHub<T> {
    inner: Arc<Mutex<EventInner<T>>>,
}

impl<T> Default for EventHub<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Clone for EventHub<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> EventHub<T> {
    /// Creates an empty event broadcast hub.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(EventInner {
                next_id: 1,
                slots: Vec::new(),
            })),
        }
    }

    /// Emits `event` to all live [`EventStream`] subscribers.
    pub fn emit(&self, event: T)
    where
        T: Clone,
    {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        for (_, slot) in &guard.slots {
            let mut s = slot.lock().unwrap_or_else(PoisonError::into_inner);
            if s.queue.len() >= MAX_EVENT_QUEUE {
                let _ = s.queue.pop_front();
            }
            s.queue.push_back(event.clone());
            if let Some(waker) = s.waker.take() {
                waker.wake();
            }
        }
    }

    /// Subscribes to future events emitted on this hub.
    #[must_use]
    pub fn subscribe(&self) -> EventStream<T> {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let id = guard.next_id;
        guard.next_id = guard.next_id.wrapping_add(1).max(1);
        let slot = Arc::new(Mutex::new(EventSlot {
            queue: VecDeque::new(),
            waker: None,
        }));
        guard.slots.push((id, Arc::clone(&slot)));
        EventStream {
            id,
            slot,
            hub: Arc::downgrade(&self.inner),
        }
    }

    /// Returns the number of live event stream subscribers.
    #[must_use]
    pub fn subscriber_count(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .slots
            .len()
    }
}

/// Owned [`Stream`] delivering queued events until dropped.
pub struct EventStream<T> {
    id: u64,
    slot: Arc<Mutex<EventSlot<T>>>,
    hub: Weak<Mutex<EventInner<T>>>,
}

impl<T> Drop for EventStream<T> {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.upgrade() {
            let mut guard = hub.lock().unwrap_or_else(PoisonError::into_inner);
            guard.slots.retain(|(sid, _)| *sid != self.id);
        }
    }
}

impl<T: Send + 'static> Stream for EventStream<T> {
    type Item = T;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let mut s = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(item) = s.queue.pop_front() {
            return Poll::Ready(Some(item));
        }
        s.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}
