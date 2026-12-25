//! Multi-threaded `tokio` integration tests for `AsyncQuery`, `AsyncCommand`, `AsyncWatch`,
//! and `AsyncSubscription` covering cancellation, coalescing, scope isolation, and prune resistance.

#![forbid(unsafe_code)]
#![cfg(all(feature = "tokio", not(target_arch = "wasm32")))]

use futures_core::Stream;
use krui_signals::{
    debug_stats, poll_async_tasks, reset_reactive_runtime, AsyncCommand, AsyncQuery, AsyncStatus,
    AsyncSubscription, AsyncWatch, Effect, Scope, Signal,
};
use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

struct OneshotDropFuture {
    rx: tokio::sync::oneshot::Receiver<i32>,
    dropped: Arc<AtomicBool>,
}

impl Future for OneshotDropFuture {
    type Output = Result<i32, String>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match Pin::new(&mut self.rx).poll(cx) {
            Poll::Ready(Ok(v)) => Poll::Ready(Ok(v)),
            Poll::Ready(Err(_)) => Poll::Ready(Ok(999)),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for OneshotDropFuture {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Release);
    }
}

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

struct TokioStreamAdapter<T>(tokio::sync::mpsc::Receiver<T>);

impl<T> Stream for TokioStreamAdapter<T> {
    type Item = T;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

struct PendingDropFuture<T> {
    dropped: Arc<AtomicBool>,
    _marker: std::marker::PhantomData<T>,
}

impl<T: Unpin> Future for PendingDropFuture<T> {
    type Output = Result<T, String>;

    fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Pending
    }
}

impl<T> Drop for PendingDropFuture<T> {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Release);
    }
}

fn wait_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let gate = std::sync::Mutex::new(());
    let cv = std::sync::Condvar::new();
    let start = Instant::now();
    loop {
        let _ = poll_async_tasks();
        if cond() {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        if let Ok(guard) = gate.lock() {
            drop(cv.wait_timeout(guard, Duration::from_millis(2)));
        }
    }
}

#[test]
fn tokio_async_query_latest_wins_and_fetch_with_refetch() {
    reset_reactive_runtime();
    let scope = Scope::new();
    let first_dropped = Arc::new(AtomicBool::new(false));

    let (query, page) = scope.run(|| (AsyncQuery::<i32, String>::new(), Signal::new(7_i32)));

    query.fetch(PendingDropFuture::<i32> {
        dropped: Arc::clone(&first_dropped),
        _marker: std::marker::PhantomData,
    });
    assert!(query.is_loading.get_untracked());
    assert_eq!(query.status.get_untracked(), AsyncStatus::Pending);

    query.fetch(async { Ok(202) });

    assert!(wait_until(Duration::from_secs(2), || {
        query.status.get_untracked() == AsyncStatus::Ready && first_dropped.load(Ordering::Acquire)
    }));
    assert_eq!(query.data.get(), 202);
    assert!(!query.is_loading.get());
    assert_eq!(query.error.get(), None);

    query.fetch_with(move || {
        let p = page.get_untracked();
        async move { Ok(p * 3) }
    });
    assert!(wait_until(Duration::from_secs(2), || {
        query.status.get_untracked() == AsyncStatus::Ready && query.data.get_untracked() == 21
    }));

    page.set(12);
    query.refetch();
    assert!(wait_until(Duration::from_secs(2), || {
        query.status.get_untracked() == AsyncStatus::Ready && query.data.get_untracked() == 36
    }));

    query.fetch(async { Err("network-timeout".to_string()) });
    assert!(wait_until(Duration::from_secs(2), || {
        query.status.get_untracked() == AsyncStatus::Failed
    }));
    assert_eq!(query.error.get(), Some("network-timeout".to_string()));
    assert!(!query.is_loading.get());

    scope.dispose();
}

#[test]
fn tokio_async_command_drop_while_pending_and_not_send_on_done() {
    reset_reactive_runtime();
    let scope = Scope::new();
    let (cmd_drop, orders, marker) = scope.run(|| {
        (
            AsyncCommand::<i32, String>::drop_while_pending(),
            AsyncQuery::<String, String>::new(),
            Signal::new(false),
        )
    });

    let (tx1, rx1) = tokio::sync::oneshot::channel::<i32>();
    let second_ran = Arc::new(AtomicBool::new(false));
    let second_ran_bg = Arc::clone(&second_ran);
    assert!(
        cmd_drop.run(async move { Ok(rx1.await.unwrap_or(0)) }, move |res| {
            if res.is_ok() {
                marker.set(true);
                orders.fetch(async { Ok("orders-updated".to_string()) });
            }
        },)
    );
    assert!(cmd_drop.is_pending.get_untracked());
    assert!(!cmd_drop.run(
        async move {
            second_ran_bg.store(true, Ordering::Release);
            Ok(999)
        },
        |_| {},
    ));
    tx1.send(77).expect("send 77");
    assert!(wait_until(Duration::from_secs(2), || {
        cmd_drop.status.get_untracked() == AsyncStatus::Ready
            && orders.status.get_untracked() == AsyncStatus::Ready
    }));
    assert_eq!(cmd_drop.last_value.get(), Some(77));
    assert!(marker.get());
    assert_eq!(orders.data.get(), "orders-updated");
    assert!(!second_ran.load(Ordering::Acquire));
    scope.dispose();
}

#[test]
fn tokio_async_command_cancel_previous_and_non_clone_execute() {
    reset_reactive_runtime();
    let scope = Scope::new();
    let cmd_cancel = scope.run(AsyncCommand::<i32, String>::cancel_previous);

    let drop_first = Arc::new(AtomicBool::new(false));
    let first_cb_ran = Signal::new(false);
    assert!(cmd_cancel.run(
        PendingDropFuture::<i32> {
            dropped: Arc::clone(&drop_first),
            _marker: std::marker::PhantomData,
        },
        move |_| first_cb_ran.set(true),
    ));
    assert!(cmd_cancel.run(async { Ok(88) }, |_| {}));
    assert!(wait_until(Duration::from_secs(2), || {
        cmd_cancel.status.get_untracked() == AsyncStatus::Ready
            && drop_first.load(Ordering::Acquire)
    }));
    assert_eq!(cmd_cancel.last_value.get(), Some(88));
    assert!(!first_cb_ran.get());

    #[derive(Debug, PartialEq)]
    struct NonCloneOut(i32);
    let raw_cmd = scope.run(AsyncCommand::<NonCloneOut, ()>::drop_while_pending);
    assert!(raw_cmd.execute(async { Ok(NonCloneOut(42)) }));
    assert!(wait_until(Duration::from_secs(2), || {
        raw_cmd.status.get_untracked() == AsyncStatus::Ready
    }));
    assert!(raw_cmd
        .last_value
        .with_untracked(|v| v.as_ref() == Some(&NonCloneOut(42))));

    scope.dispose();
}

#[test]
fn tokio_async_watch_coalesces_1000_pushes_and_drops_stream_on_dispose() {
    reset_reactive_runtime();
    let mount_scope = Scope::new();
    let (tx, rx) = tokio::sync::mpsc::channel::<i32>(1024);
    let dropped = Arc::new(AtomicBool::new(false));
    let stream = DropCounterStream {
        inner: TokioStreamAdapter(rx),
        dropped: Arc::clone(&dropped),
    };

    let eval_count = Rc::new(Cell::new(0_usize));
    let eval_c = Rc::clone(&eval_count);
    let (watch, _eff) = mount_scope.run(|| {
        let watch = AsyncWatch::from_stream(0, stream);
        let eff = Effect::new(move || {
            let _ = watch.get();
            eval_c.set(eval_c.get() + 1);
        });
        (watch, eff)
    });

    for i in 1..=1000 {
        tx.try_send(i).expect("channel capacity 1024 fits 1000");
    }

    assert!(wait_until(Duration::from_secs(2), || {
        watch.get_untracked() == 1000
    }));
    assert!(
        eval_count.get() < 50,
        "1000 bursts must coalesce instead of 1000 UI updates, observed {} updates",
        eval_count.get()
    );

    mount_scope.dispose();
    assert!(wait_until(Duration::from_secs(2), || {
        dropped.load(Ordering::Acquire) && tx.is_closed()
    }));
}

#[test]
fn tokio_async_subscription_delivers_all_events_and_drops_on_dispose() {
    reset_reactive_runtime();
    let scope = Scope::new();
    let (tx, rx) = tokio::sync::mpsc::channel::<i32>(32);
    let dropped = Arc::new(AtomicBool::new(false));
    let stream = DropCounterStream {
        inner: TokioStreamAdapter(rx),
        dropped: Arc::clone(&dropped),
    };

    let (received, sub) = scope.run(|| {
        let received = Signal::new(Vec::<i32>::new());
        let sub = AsyncSubscription::bind_in_scope(stream, move |item| {
            received.update(|list| list.push(item));
        });
        (received, sub)
    });
    assert!(sub.is_active());

    for v in 1..=5 {
        tx.try_send(v).expect("send event");
    }
    assert!(wait_until(Duration::from_secs(2), || {
        received.get_untracked() == vec![1, 2, 3, 4, 5]
    }));

    scope.dispose();
    assert!(!sub.is_active());
    assert!(wait_until(Duration::from_secs(2), || {
        dropped.load(Ordering::Acquire) && tx.is_closed()
    }));
}

#[test]
fn temporary_event_scope_disposal_does_not_cancel_mount_scope_async_work() {
    reset_reactive_runtime();
    let mount_scope = Scope::new();
    let (query, cmd, done_sig) = mount_scope.run(|| {
        (
            AsyncQuery::<i32, String>::new(),
            AsyncCommand::<i32, String>::drop_while_pending(),
            Signal::new(0_i32),
        )
    });

    let event_scope = mount_scope.run(Scope::new);
    let (tx_q, rx_q) = tokio::sync::oneshot::channel::<i32>();
    let (tx_c, rx_c) = tokio::sync::oneshot::channel::<i32>();
    event_scope.run(|| {
        query.fetch(async move { Ok(rx_q.await.unwrap_or(0)) });
        assert!(
            cmd.run(async move { Ok(rx_c.await.unwrap_or(0)) }, move |res| {
                if let Ok(v) = res {
                    done_sig.set(v);
                }
            },)
        );
    });
    event_scope.dispose();

    tx_q.send(333).expect("send 333");
    tx_c.send(444).expect("send 444");
    assert!(wait_until(Duration::from_secs(2), || {
        query.status.get_untracked() == AsyncStatus::Ready
            && cmd.status.get_untracked() == AsyncStatus::Ready
    }));
    assert_eq!(query.data.get(), 333);
    assert_eq!(cmd.last_value.get(), Some(444));
    assert_eq!(done_sig.get(), 444);

    let drop_q = Arc::new(AtomicBool::new(false));
    let drop_c = Arc::new(AtomicBool::new(false));
    let (tx_late, rx_late) = tokio::sync::oneshot::channel::<i32>();
    let (_tx_c_hold, rx_c_hold) = tokio::sync::oneshot::channel::<i32>();

    query.fetch(OneshotDropFuture {
        rx: rx_late,
        dropped: Arc::clone(&drop_q),
    });
    assert!(cmd.run(
        OneshotDropFuture {
            rx: rx_c_hold,
            dropped: Arc::clone(&drop_c),
        },
        |_| {},
    ));

    mount_scope.dispose();
    let _sent = tx_late.send(999);
    assert!(wait_until(Duration::from_secs(2), || {
        drop_q.load(Ordering::Acquire) && drop_c.load(Ordering::Acquire)
    }));
    assert!(!query.is_alive());
    assert!(!cmd.is_alive());
}

#[test]
fn repeating_over_cleanup_prune_threshold_preserves_scope_cancellation() {
    reset_reactive_runtime();
    let mount_scope = Scope::new();
    let (query, cmd) = mount_scope.run(|| {
        (
            AsyncQuery::<usize, String>::new(),
            AsyncCommand::<usize, String>::drop_while_pending(),
        )
    });

    for i in 0..40 {
        let (_tx, rx) = tokio::sync::mpsc::channel::<i32>(1);
        drop(_tx);
        mount_scope.run(|| {
            let _w = AsyncWatch::from_stream(i, TokioStreamAdapter(rx));
        });
    }
    for i in 1..=55_usize {
        query.fetch(async move { Ok(i) });
        assert!(cmd.run(async move { Ok(i) }, |_| {}));
        assert!(wait_until(Duration::from_secs(2), || {
            query.data.get_untracked() == i && cmd.last_value.get_untracked() == Some(i)
        }));
    }

    let drop_q = Arc::new(AtomicBool::new(false));
    let drop_c = Arc::new(AtomicBool::new(false));
    query.fetch(PendingDropFuture::<usize> {
        dropped: Arc::clone(&drop_q),
        _marker: std::marker::PhantomData,
    });
    assert!(cmd.execute(PendingDropFuture::<usize> {
        dropped: Arc::clone(&drop_c),
        _marker: std::marker::PhantomData,
    }));

    mount_scope.dispose();
    assert!(wait_until(Duration::from_secs(2), || {
        drop_q.load(Ordering::Acquire) && drop_c.load(Ordering::Acquire)
    }));
    let stats = debug_stats();
    assert_eq!(stats.live_scopes, 0);
}

struct NotifyReadyFuture<F> {
    inner: F,
    ready: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
}

impl<F: Future + Unpin> Future for NotifyReadyFuture<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let out = Pin::new(&mut self.inner).poll(cx);
        if out.is_ready() {
            if let Ok(mut guard) = self.ready.0.lock() {
                *guard = true;
            }
            self.ready.1.notify_all();
        }
        out
    }
}

#[test]
fn tokio_drop_while_pending_rejects_overlap_until_ui_drain_commits() {
    reset_reactive_runtime();
    let scope = Scope::new();
    let cmd = scope.run(AsyncCommand::<i32, String>::drop_while_pending);
    let (tx, rx) = tokio::sync::oneshot::channel::<i32>();
    let worker_finished = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let fut = NotifyReadyFuture {
        inner: Box::pin(async move { Ok(rx.await.unwrap_or(0)) }),
        ready: Arc::clone(&worker_finished),
    };
    assert!(cmd.execute(fut));
    tx.send(41).expect("send 41");

    let guard = worker_finished
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (guard, wait_res) = worker_finished
        .1
        .wait_timeout_while(guard, Duration::from_secs(2), |ready| !*ready)
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(*guard && !wait_res.timed_out(), "worker future timed out");
    drop(guard);
    assert!(!cmd.execute(async { Ok(99) }));

    assert!(wait_until(Duration::from_secs(2), || {
        cmd.last_value.get_untracked() == Some(41) && !cmd.is_pending.get_untracked()
    }));
    assert!(cmd.execute(async { Ok(99) }));
    assert!(wait_until(Duration::from_secs(2), || {
        cmd.last_value.get_untracked() == Some(99)
    }));
    scope.dispose();
}

#[test]
fn tokio_async_subscription_bounds_drain_per_tick_and_continues() {
    reset_reactive_runtime();
    let scope = Scope::new();
    let (tx, rx) = tokio::sync::mpsc::channel::<i32>(512);
    for i in 0..300_i32 {
        tx.try_send(i).expect("capacity fits 300 items");
    }
    drop(tx);

    let received = Rc::new(std::cell::RefCell::new(Vec::<i32>::new()));
    let recv_c = Rc::clone(&received);
    let _sub = scope.run(|| {
        AsyncSubscription::bind_in_scope(TokioStreamAdapter(rx), move |v| {
            recv_c.borrow_mut().push(v);
        })
    });

    let mut max_per_tick = 0_usize;
    let gate = std::sync::Mutex::new(());
    let cv = std::sync::Condvar::new();
    let start = Instant::now();
    loop {
        let before = received.borrow().len();
        let _ = poll_async_tasks();
        let after = received.borrow().len();
        max_per_tick = max_per_tick.max(after - before);
        if after == 300 {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "subscription drain timed out"
        );
        if let Ok(guard) = gate.lock() {
            drop(cv.wait_timeout(guard, Duration::from_millis(1)));
        }
    }
    assert!(max_per_tick <= 256);
    assert_eq!(received.borrow().len(), 300);
    scope.dispose();
}

#[test]
fn tokio_async_watch_delivers_batched_updates() {
    reset_reactive_runtime();
    let scope = Scope::new();
    let (tx, rx) = tokio::sync::mpsc::channel::<i32>(8);
    tx.try_send(10).expect("send 10");
    tx.try_send(20).expect("send 20");
    drop(tx);

    let (watch, seen) = scope.run(|| {
        let w = AsyncWatch::from_stream(0_i32, TokioStreamAdapter(rx));
        let seen = Rc::new(std::cell::RefCell::new(Vec::<i32>::new()));
        let seen_c = Rc::clone(&seen);
        let _eff = Effect::new(move || seen_c.borrow_mut().push(w.get()));
        (w, seen)
    });

    assert!(wait_until(Duration::from_secs(2), || {
        watch.get_untracked() == 20 && seen.borrow().last().copied() == Some(20)
    }));
    assert_eq!(watch.value.get_untracked(), 20);
    scope.dispose();
}

#[test]
fn paused_scope_interval_skips_background_wakes_until_resumed() {
    use krui_signals::{spawn_tokio_interval, ReactiveSession, UiWaker};
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct CountingWaker(AtomicUsize);
    impl UiWaker for CountingWaker {
        fn wake(&self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    let sess = ReactiveSession::new();
    let waker = Arc::new(CountingWaker(AtomicUsize::new(0)));
    sess.set_ui_waker(Some(waker.clone()));
    sess.enter(|| {
        let scope = Scope::new();
        scope.set_paused(true);
        let ticks = Rc::new(std::cell::Cell::new(0_u32));
        let ticks_c = Rc::clone(&ticks);
        let _handle = scope.run(|| {
            spawn_tokio_interval(Duration::from_millis(5), move || {
                ticks_c.set(ticks_c.get() + 1);
            })
        });
        let gate = std::sync::Mutex::new(());
        let cv = std::sync::Condvar::new();
        if let Ok(guard) = gate.lock() {
            drop(cv.wait_timeout(guard, Duration::from_millis(40)));
        }
        assert_eq!(
            waker.0.load(Ordering::SeqCst),
            0,
            "paused scope interval must not wake UI loop"
        );
        scope.set_paused(false);
        assert!(wait_until(Duration::from_secs(2), || {
            waker.0.load(Ordering::SeqCst) > 0 && ticks.get() > 0
        }));
        scope.dispose();
    });
}
