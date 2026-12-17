//! Deterministic unit tests for `ReadSignal`, `KruiBindingField`, `PreviewDefault`,
//! and local-poller paths of `AsyncQuery`, `AsyncCommand`, `AsyncWatch`, `AsyncSubscription`.

#![forbid(unsafe_code)]

use futures_core::Stream;
#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
use krui_signals::debug_stats;
use krui_signals::{
    poll_async_tasks, reset_reactive_runtime, AsyncCommand, AsyncQuery, AsyncStatus,
    AsyncSubscription, AsyncWatch, CommandPolicy, Computed, KruiBindingField, PreviewDefault,
    ReadSignal, Scope, Signal,
};
use std::cell::Cell;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};

struct DropCounterStream<S> {
    inner: S,
    dropped: Arc<AtomicBool>,
}

impl<S: Stream + Unpin> Stream for DropCounterStream<S> {
    type Item = S::Item;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.inner).poll_next(cx)
    }
}

impl<S> Drop for DropCounterStream<S> {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Release);
    }
}

struct VecQueueStream<T> {
    items: VecDeque<T>,
    close_on_empty: bool,
}

impl<T: Unpin> Stream for VecQueueStream<T> {
    type Item = T;

    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.items.pop_front() {
            Some(item) => Poll::Ready(Some(item)),
            None if self.close_on_empty => Poll::Ready(None),
            None => Poll::Pending,
        }
    }
}

struct GatedFuture {
    gate: Arc<AtomicBool>,
    value: i32,
    dropped: Arc<AtomicBool>,
}

impl Future for GatedFuture {
    type Output = Result<i32, String>;

    fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Self::Output> {
        if self.gate.load(Ordering::Acquire) {
            Poll::Ready(Ok(self.value))
        } else {
            Poll::Pending
        }
    }
}

impl Drop for GatedFuture {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Release);
    }
}

#[test]
fn read_signal_tracks_computed_and_respects_disposal() {
    reset_reactive_runtime();
    assert_eq!(std::mem::size_of::<ReadSignal<i32>>(), 8);
    assert_eq!(std::mem::size_of::<AsyncWatch<i32>>(), 8);

    let scope = Scope::new();
    let (src, ro, doubled, evals) = scope.run(|| {
        let src = Signal::new(10_i32);
        let ro = src.read_only();
        let evals = Rc::new(Cell::new(0_usize));
        let evals_c = Rc::clone(&evals);
        let doubled = Computed::new(move || {
            evals_c.set(evals_c.get() + 1);
            ro.get() + ro.with(|v| *v)
        });
        (src, ro, doubled, evals)
    });

    assert_eq!(doubled.get(), 20);
    assert_eq!(evals.get(), 1);
    assert!(ro.is_alive());
    assert_eq!(ro.get_untracked(), 10);
    assert_eq!(ro.try_get(), Some(10));
    assert_eq!(ro.with_untracked(|v| *v + 1), 11);

    src.set(25);
    assert_eq!(doubled.get(), 50);
    assert_eq!(evals.get(), 2);

    scope.dispose();
    assert!(!ro.is_alive());
    assert_eq!(ro.try_get(), None);
    assert_eq!(ro.try_with(|v| *v), None);
}

#[test]
fn krui_binding_field_and_preview_default_cover_all_six_types() {
    reset_reactive_runtime();
    fn assert_binding<T: KruiBindingField + PreviewDefault>() -> T {
        T::preview_default()
    }

    let sig: Signal<i32> = assert_binding();
    let ro: ReadSignal<String> = assert_binding();
    let comp: Computed<i32> = assert_binding();
    let query: AsyncQuery<String, String> = assert_binding();
    let cmd: AsyncCommand<(), String> = assert_binding();
    let watch: AsyncWatch<i32> = assert_binding();

    assert_eq!(sig.get_untracked(), 0);
    assert_eq!(ro.get_untracked(), "");
    assert_eq!(comp.get_untracked(), 0);
    assert_eq!(query.status.get_untracked(), AsyncStatus::Idle);
    assert_eq!(cmd.status.get_untracked(), AsyncStatus::Idle);
    assert_eq!(cmd.policy(), CommandPolicy::DropWhilePending);
    assert_eq!(watch.get_untracked(), 0);
}

#[test]
fn local_poller_query_latest_wins_refetch_and_watch_coalescing() {
    reset_reactive_runtime();
    let mount_scope = Scope::new();
    let drop_q1 = Arc::new(AtomicBool::new(false));
    let drop_watch = Arc::new(AtomicBool::new(false));
    let gate_q1 = Arc::new(AtomicBool::new(false));

    let (query, watch, page, sub_items) = mount_scope.run(|| {
        let query = AsyncQuery::<i32, String>::new();
        let page = Signal::new(5_i32);
        let sub_items = Signal::new(Vec::<i32>::new());

        let items: VecDeque<i32> = (1..=1000).collect();
        let watch = AsyncWatch::from_stream(
            0,
            DropCounterStream {
                inner: VecQueueStream {
                    items,
                    close_on_empty: false,
                },
                dropped: Arc::clone(&drop_watch),
            },
        );
        let _sub = AsyncSubscription::bind_in_scope(
            VecQueueStream {
                items: VecDeque::from([10, 20, 30]),
                close_on_empty: true,
            },
            move |v| sub_items.update(|vec| vec.push(v)),
        );
        (query, watch, page, sub_items)
    });

    query.fetch(GatedFuture {
        gate: Arc::clone(&gate_q1),
        value: 111,
        dropped: Arc::clone(&drop_q1),
    });
    assert!(query.is_loading.get_untracked());
    query.fetch(std::future::ready(Ok(222)));

    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    {
        let _ = poll_async_tasks();
        assert_eq!(query.data.get(), 222);
        assert_eq!(query.status.get(), AsyncStatus::Ready);
        assert!(!query.is_loading.get());
        assert!(drop_q1.load(Ordering::Acquire));

        assert_eq!(watch.get(), 1000);
        assert_eq!(sub_items.get(), vec![10, 20, 30]);

        query.fetch_with(move || {
            let p = page.get_untracked();
            std::future::ready(Ok(p * 10))
        });
        let _ = poll_async_tasks();
        assert_eq!(query.data.get(), 50);
        page.set(8);
        query.refetch();
        let _ = poll_async_tasks();
        assert_eq!(query.data.get(), 80);
    }

    mount_scope.dispose();
    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    assert!(drop_watch.load(Ordering::Acquire));
    let _ = (
        page,
        sub_items,
        drop_q1,
        gate_q1,
        watch,
        drop_watch,
        poll_async_tasks(),
    );
}

#[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
#[test]
fn local_poller_scope_isolation_and_cleanup_prune_threshold() {
    reset_reactive_runtime();
    let mount_scope = Scope::new();
    let (query, cmd, done_marker) = mount_scope.run(|| {
        (
            AsyncQuery::<i32, String>::new(),
            AsyncCommand::<i32, String>::drop_while_pending(),
            Signal::new(0_i32),
        )
    });

    let event_scope = mount_scope.run(Scope::new);
    let gate_c = Arc::new(AtomicBool::new(false));
    let drop_c = Arc::new(AtomicBool::new(false));
    event_scope.run(|| {
        assert!(cmd.run(
            GatedFuture {
                gate: Arc::clone(&gate_c),
                value: 9,
                dropped: Arc::clone(&drop_c),
            },
            move |res| {
                if let Ok(v) = res {
                    done_marker.set(v);
                }
            },
        ));
    });
    event_scope.dispose();
    assert!(!cmd.run(std::future::ready(Ok(99)), |_| {}));
    gate_c.store(true, Ordering::Release);
    let _ = poll_async_tasks();
    assert_eq!(done_marker.get(), 9);
    assert!(drop_c.load(Ordering::Acquire));

    for i in 1..=50_i32 {
        query.fetch(std::future::ready(Ok(i)));
        let _ = poll_async_tasks();
    }
    let drop_final = Arc::new(AtomicBool::new(false));
    let gate_final = Arc::new(AtomicBool::new(false));
    query.fetch(GatedFuture {
        gate: gate_final,
        value: 51,
        dropped: Arc::clone(&drop_final),
    });
    mount_scope.dispose();
    assert!(drop_final.load(Ordering::Acquire));
    assert_eq!(debug_stats().live_scopes, 0);
}

#[test]
fn async_subscription_drain_caps_batch_per_tick() {
    reset_reactive_runtime();
    let scope = Scope::new();
    let items: VecDeque<i32> = (0..300_i32).collect();
    let stream = VecQueueStream {
        items,
        close_on_empty: true,
    };
    let seen = Rc::new(std::cell::RefCell::new(Vec::<i32>::new()));
    let seen_c = Rc::clone(&seen);
    let _sub = scope.run(|| {
        AsyncSubscription::bind_in_scope(stream, move |item| {
            seen_c.borrow_mut().push(item);
        })
    });

    #[cfg(not(all(feature = "tokio", not(target_arch = "wasm32"))))]
    {
        let _ = poll_async_tasks();
        assert_eq!(seen.borrow().len(), 256);
        let _ = poll_async_tasks();
        assert_eq!(seen.borrow().len(), 300);
    }

    #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
    {
        let mut max_tick_delta = 0_usize;
        let gate = std::sync::Mutex::new(());
        let cv = std::sync::Condvar::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let before = seen.borrow().len();
            let _ = poll_async_tasks();
            let after = seen.borrow().len();
            max_tick_delta = max_tick_delta.max(after - before);
            if after == 300 {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for 300 items"
            );
            if let Ok(guard) = gate.lock() {
                let _ = cv.wait_timeout(guard, std::time::Duration::from_millis(1));
            }
        }
        assert!(max_tick_delta <= 256);
    }

    assert_eq!(seen.borrow().last().copied(), Some(299));
    scope.dispose();
}
