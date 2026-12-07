//! Test `UiWaker` synchronization helper for host-side `web-dom` `MockDomBackend` tests.

use krui::{poll_async_tasks, ReactiveSession, UiWaker};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

struct MockWakeHub(Arc<(Mutex<u64>, Condvar)>);

impl UiWaker for MockWakeHub {
    fn wake(&self) {
        let (lock, cvar) = &*self.0;
        if let Ok(mut guard) = lock.lock() {
            *guard = guard.wrapping_add(1);
            cvar.notify_all();
        }
    }
}

pub(super) fn run_with_wake_flush(
    session: &ReactiveSession,
    event_epoch: impl Fn() -> u64,
    has_unpolled: impl Fn() -> bool,
    action: impl FnOnce(),
) {
    let wake_state = Arc::new((Mutex::new(0_u64), Condvar::new()));
    session.set_ui_waker(Some(Arc::new(MockWakeHub(Arc::clone(&wake_state)))));
    let before_epoch = event_epoch();
    action();
    flush_wake_loop(
        session,
        &wake_state,
        before_epoch,
        event_epoch,
        has_unpolled,
    );
    session.set_ui_waker(None);
}

fn flush_wake_loop(
    session: &ReactiveSession,
    wake_state: &(Mutex<u64>, Condvar),
    before_epoch: u64,
    event_epoch: impl Fn() -> u64,
    has_unpolled: impl Fn() -> bool,
) {
    let mut seen_epoch = event_epoch();
    if seen_epoch == before_epoch && !has_unpolled() {
        session.enter(poll_async_tasks);
        return;
    }
    let mut drained = false;
    let deadline = Instant::now() + Duration::from_millis(200);
    loop {
        let wake_snap = wake_state.0.lock().map(|g| *g).unwrap_or(0);
        if session.enter(poll_async_tasks) {
            drained = true;
        }
        let cur_epoch = event_epoch();
        if cur_epoch != seen_epoch {
            seen_epoch = cur_epoch;
            drained = false;
            continue;
        }
        if wake_state.0.lock().map(|g| *g).unwrap_or(wake_snap) != wake_snap {
            continue;
        }
        if (drained && !has_unpolled()) || Instant::now() >= deadline {
            break;
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if let Ok(guard) = wake_state.0.lock() {
            let _ =
                wake_state
                    .1
                    .wait_timeout_while(guard, rem.min(Duration::from_millis(5)), |v| {
                        *v == wake_snap
                    });
        }
    }
}
