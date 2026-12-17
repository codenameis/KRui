//! Headless async synchronization hub (`UiWaker` + `Condvar`) for `krui-showcase` runner gates.

use super::super::services::ShowcaseServices;
use krui::{poll_async_tasks, EngineSession, UiWaker};
use std::sync::{Arc, Condvar, Mutex};

struct HeadlessWakeHub {
    wake_state: Arc<(Mutex<u64>, Condvar)>,
}

impl UiWaker for HeadlessWakeHub {
    fn wake(&self) {
        let (lock, cvar) = &*self.wake_state;
        if let Ok(mut guard) = lock.lock() {
            *guard = guard.wrapping_add(1);
            cvar.notify_all();
        }
    }
}

struct HeadlessSyncContext {
    services: ShowcaseServices,
    wake_state: Arc<(Mutex<u64>, Condvar)>,
    last_epoch: u64,
}

thread_local! {
    static HEADLESS_SYNC: std::cell::RefCell<Option<HeadlessSyncContext>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn clear_headless_sync() {
    HEADLESS_SYNC.with(|cell| *cell.borrow_mut() = None);
}

pub(crate) fn install_headless_sync(session: &mut EngineSession, services: &ShowcaseServices) {
    let wake_state = Arc::new((Mutex::new(0_u64), Condvar::new()));
    session
        .reactive_session
        .set_ui_waker(Some(Arc::new(HeadlessWakeHub {
            wake_state: Arc::clone(&wake_state),
        })));
    session.reactive_session.clone().enter(poll_async_tasks);
    HEADLESS_SYNC.with(|cell| {
        *cell.borrow_mut() = Some(HeadlessSyncContext {
            services: services.clone(),
            wake_state,
            last_epoch: services.event_epoch(),
        });
    });
}

fn wait_for_wake_step(
    wake_state: &(Mutex<u64>, Condvar),
    wake_snap: u64,
    deadline: std::time::Instant,
) {
    let rem = deadline.saturating_duration_since(std::time::Instant::now());
    if rem.is_zero() {
        return;
    }
    let (lock, cvar) = wake_state;
    if let Ok(guard) = lock.lock() {
        let _ = cvar.wait_timeout_while(guard, rem.min(std::time::Duration::from_millis(5)), |v| {
            *v == wake_snap
        });
    }
}

pub(crate) fn flush_headless_async(session: &EngineSession) {
    let Some((services, wake_state, last_epoch)) = HEADLESS_SYNC.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|c| (c.services.clone(), Arc::clone(&c.wake_state), c.last_epoch))
    }) else {
        let _ = session.reactive_session.clone().enter(poll_async_tasks);
        return;
    };
    let mut seen_epoch = services.event_epoch();
    if seen_epoch == last_epoch && !services.has_unpolled_streams() {
        let _ = session.reactive_session.clone().enter(poll_async_tasks);
        return;
    }
    drain_headless_wake_loop(session, &services, &wake_state, &mut seen_epoch);
    HEADLESS_SYNC.with(|cell| {
        if let Some(ctx) = cell.borrow_mut().as_mut() {
            ctx.last_epoch = services.event_epoch();
        }
    });
}

fn drain_headless_wake_loop(
    session: &EngineSession,
    services: &ShowcaseServices,
    wake_state: &(Mutex<u64>, Condvar),
    seen_epoch: &mut u64,
) {
    let mut drained = false;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
    loop {
        let wake_snap = wake_state.0.lock().map(|g| *g).unwrap_or(0);
        if session.reactive_session.clone().enter(poll_async_tasks) {
            drained = true;
        }
        let cur_epoch = services.event_epoch();
        if cur_epoch != *seen_epoch {
            *seen_epoch = cur_epoch;
            drained = false;
            continue;
        }
        let wake_after = wake_state.0.lock().map(|g| *g).unwrap_or(wake_snap);
        if wake_after != wake_snap {
            continue;
        }
        if drained && !services.has_unpolled_streams() {
            break;
        }
        if std::time::Instant::now() >= deadline {
            break;
        }
        wait_for_wake_step(wake_state, wake_snap, deadline);
    }
}

pub(crate) fn wait_for_async_condition(session: &EngineSession, mut cond: impl FnMut() -> bool) {
    let _ = session.reactive_session.clone().enter(poll_async_tasks);
    if cond() {
        return;
    }
    let Some(wake_state) =
        HEADLESS_SYNC.with(|cell| cell.borrow().as_ref().map(|c| Arc::clone(&c.wake_state)))
    else {
        return;
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
    loop {
        let _ = session.reactive_session.clone().enter(poll_async_tasks);
        if cond() || std::time::Instant::now() >= deadline {
            break;
        }
        let (lock, cvar) = &*wake_state;
        if let Ok(guard) = lock.lock() {
            let snap = *guard;
            let rem = deadline.saturating_duration_since(std::time::Instant::now());
            let _ = cvar.wait_timeout_while(
                guard,
                rem.min(std::time::Duration::from_millis(10)),
                |v| *v == snap,
            );
        }
    }
}
