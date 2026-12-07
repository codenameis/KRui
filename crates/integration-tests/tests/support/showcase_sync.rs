//! Race-free `UiWaker` + `Condvar` helper for flushing `ShowcaseServices` `AsyncWatch` tasks in tests.

use krui::{poll_async_tasks, ReactiveSession, UiWaker};
use krui_showcase::services::ShowcaseServices;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

struct TestWakeHub(Arc<(Mutex<u64>, Condvar)>);

impl UiWaker for TestWakeHub {
    fn wake(&self) {
        let (lock, cvar) = &*self.0;
        if let Ok(mut guard) = lock.lock() {
            *guard = guard.wrapping_add(1);
            cvar.notify_all();
        }
    }
}

pub(super) struct ShowcaseWakeDriver {
    session: ReactiveSession,
    services: ShowcaseServices,
    wake_state: Arc<(Mutex<u64>, Condvar)>,
    last_epoch: u64,
}

impl ShowcaseWakeDriver {
    pub(super) fn new(session: ReactiveSession, services: ShowcaseServices) -> Self {
        let wake_state = Arc::new((Mutex::new(0_u64), Condvar::new()));
        session.set_ui_waker(Some(Arc::new(TestWakeHub(Arc::clone(&wake_state)))));
        let last_epoch = services.event_epoch();
        Self {
            session,
            services,
            wake_state,
            last_epoch,
        }
    }

    pub(super) fn flush(&mut self) {
        let mut seen_epoch = self.services.event_epoch();
        if seen_epoch == self.last_epoch && !self.services.has_unpolled_streams() {
            let _ = self.session.enter(poll_async_tasks);
            return;
        }
        let mut drained = false;
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            let wake_snap = self.wake_state.0.lock().map(|g| *g).unwrap_or(0);
            if self.session.enter(poll_async_tasks) {
                drained = true;
            }
            let cur_epoch = self.services.event_epoch();
            if cur_epoch != seen_epoch {
                seen_epoch = cur_epoch;
                drained = false;
                continue;
            }
            let wake_after = self.wake_state.0.lock().map(|g| *g).unwrap_or(wake_snap);
            if wake_after != wake_snap {
                continue;
            }
            if (drained && !self.services.has_unpolled_streams()) || Instant::now() >= deadline {
                break;
            }
            wait_for_wake_step(&self.wake_state, wake_snap, deadline);
        }
        self.last_epoch = self.services.event_epoch();
    }
}

impl Drop for ShowcaseWakeDriver {
    fn drop(&mut self) {
        self.session.set_ui_waker(None);
    }
}

fn wait_for_wake_step(wake_state: &(Mutex<u64>, Condvar), wake_snap: u64, deadline: Instant) {
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        return;
    }
    if let Ok(guard) = wake_state.0.lock() {
        let _ = wake_state
            .1
            .wait_timeout_while(guard, rem.min(Duration::from_millis(5)), |v| {
                *v == wake_snap
            });
    }
}
