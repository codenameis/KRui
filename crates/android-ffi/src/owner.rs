//! Dedicated safe owner thread storing `!Send` [`AndroidSession`] and [`AndroidWidgetHost`]
//! handle tables so JNI calls from arbitrary Android threads (UI/Render/Binder/Input) never
//! silently drop, deadlock, or permanently break handle storage. Zero `unsafe`.

use crate::session::AndroidSession;
use crate::widget_host::AndroidWidgetHost;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicI64, AtomicU8, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::ThreadId;
use std::time::Duration;

const REG_WAITING: u8 = 0;
const REG_CLAIMED_BY_OWNER: u8 = 1;
const REG_TIMED_OUT_BY_CALLER: u8 = 2;

const OWNER_QUEUE_CAPACITY: usize = 256;
const OWNER_SPAWN_TIMEOUT: Duration = Duration::from_secs(2);
const OWNER_REPLY_TIMEOUT: Duration = Duration::from_millis(250);

static NEXT_SESSION_ID: AtomicI64 = AtomicI64::new(1);
static NEXT_WIDGET_ID: AtomicI64 = AtomicI64::new(1);

pub(crate) struct OwnerTables {
    pub(crate) sessions: HashMap<i64, AndroidSession>,
    pub(crate) widgets: HashMap<i64, AndroidWidgetHost>,
}

type OwnerJob = Box<dyn FnOnce(&mut OwnerTables) + Send + 'static>;

struct OwnerHandle {
    tx: Mutex<SyncSender<OwnerJob>>,
    thread_id: ThreadId,
}

fn owner_handle() -> Option<&'static OwnerHandle> {
    static HANDLE: OnceLock<Option<OwnerHandle>> = OnceLock::new();
    HANDLE
        .get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<OwnerJob>(OWNER_QUEUE_CAPACITY);
            let (tid_tx, tid_rx) = mpsc::sync_channel::<ThreadId>(1);
            let spawned = std::thread::Builder::new()
                .name("krui-android-owner".to_string())
                .spawn(move || {
                    if tid_tx.send(std::thread::current().id()).is_err() {
                        return;
                    }
                    let mut tables = OwnerTables {
                        sessions: HashMap::new(),
                        widgets: HashMap::new(),
                    };
                    while let Ok(job) = rx.recv() {
                        drop(catch_unwind(AssertUnwindSafe(|| job(&mut tables))));
                    }
                });
            spawned.ok()?;
            let thread_id = tid_rx.recv_timeout(OWNER_SPAWN_TIMEOUT).ok()?;
            Some(OwnerHandle {
                tx: Mutex::new(tx),
                thread_id,
            })
        })
        .as_ref()
}

fn dispatch_owner_job<R: Send + 'static>(
    tx: &SyncSender<OwnerJob>,
    timeout: Duration,
    f: impl FnOnce(&mut OwnerTables) -> R + Send + 'static,
) -> Option<R> {
    let (reply_tx, reply_rx) = mpsc::sync_channel::<Option<R>>(1);
    let job: OwnerJob = Box::new(move |tables| {
        let res = catch_unwind(AssertUnwindSafe(|| f(tables))).ok();
        drop(reply_tx.try_send(res));
    });
    tx.try_send(job).ok()?;
    reply_rx.recv_timeout(timeout).ok().flatten()
}

pub(crate) fn exec_on_owner<R: Send + 'static>(
    f: impl FnOnce(&mut OwnerTables) -> R + Send + 'static,
) -> Option<R> {
    let handle = owner_handle()?;
    if std::thread::current().id() == handle.thread_id {
        return None;
    }
    let tx = {
        let guard = handle.tx.lock().unwrap_or_else(|e| e.into_inner());
        guard.clone()
    };
    dispatch_owner_job(&tx, OWNER_REPLY_TIMEOUT, f)
}

fn register_on_owner<T: 'static>(
    tx: &SyncSender<OwnerJob>,
    timeout: Duration,
    id: i64,
    factory: impl FnOnce() -> T + Send + 'static,
    insert: impl FnOnce(&mut OwnerTables, i64, T) + Send + 'static,
    cleanup: impl FnOnce(T) + Send + 'static,
) -> i64 {
    let state = Arc::new(AtomicU8::new(REG_WAITING));
    let worker_state = Arc::clone(&state);
    let (reply_tx, reply_rx) = mpsc::sync_channel::<i64>(1);
    let job: OwnerJob = Box::new(move |tables| {
        let Ok(item) = catch_unwind(AssertUnwindSafe(factory)) else {
            match reply_tx.try_send(0) {
                Ok(()) | Err(_) => {}
            }
            return;
        };
        if worker_state
            .compare_exchange(
                REG_WAITING,
                REG_CLAIMED_BY_OWNER,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            insert(tables, id, item);
            match reply_tx.try_send(id) {
                Ok(()) | Err(_) => {}
            }
        } else {
            cleanup(item);
        }
    });
    if tx.try_send(job).is_err() {
        return 0;
    }
    match reply_rx.recv_timeout(timeout) {
        Ok(ret) => ret,
        Err(RecvTimeoutError::Timeout) => {
            if state
                .compare_exchange(
                    REG_WAITING,
                    REG_TIMED_OUT_BY_CALLER,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
            {
                0
            } else {
                reply_rx.recv().unwrap_or(0)
            }
        }
        Err(RecvTimeoutError::Disconnected) => 0,
    }
}

/// Constructs and registers an [`AndroidSession`] on the shared owner thread, returning its ID.
pub fn register_session_with(factory: impl FnOnce() -> AndroidSession + Send + 'static) -> i64 {
    let Some(handle) = owner_handle() else {
        return 0;
    };
    if std::thread::current().id() == handle.thread_id {
        return 0;
    }
    let tx = handle.tx.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
    register_on_owner(
        &tx,
        OWNER_REPLY_TIMEOUT,
        id,
        factory,
        |tables, sid, session| {
            tables.sessions.insert(sid, session);
        },
        |session| {
            let reactive = session.reactive_session.clone();
            drop(session);
            reactive.reset();
        },
    )
}

/// Allocates and registers a new [`AndroidSession`], returning its positive opaque handle ID.
pub fn create_registered_session(
    width_px: i32,
    height_px: i32,
    scale_factor: f32,
    prefer_gpu: bool,
) -> i64 {
    let w = width_px.max(1) as u32;
    let h = height_px.max(1) as u32;
    register_session_with(move || AndroidSession::new(w, h, scale_factor, prefer_gpu))
}

/// Removes and drops a registered [`AndroidSession`], returning `true` if the ID existed.
pub fn destroy_registered_session(session_id: i64) -> bool {
    if session_id <= 0 {
        return false;
    }
    exec_on_owner(move |tables| {
        let Some(session) = tables.sessions.remove(&session_id) else {
            return false;
        };
        let reactive = session.reactive_session.clone();
        drop(session);
        reactive.reset();
        true
    })
    .unwrap_or(false)
}

/// Safely executes `f` against a registered [`AndroidSession`] on the shared owner thread,
/// returning `None` if `session_id` is stale, invalid, or invoked re-entrantly.
pub fn with_registered_session<R: Send + 'static>(
    session_id: i64,
    f: impl FnOnce(&mut AndroidSession) -> R + Send + 'static,
) -> Option<R> {
    if session_id <= 0 {
        return None;
    }
    exec_on_owner(move |tables| {
        let session = tables.sessions.get_mut(&session_id)?;
        Some(f(session))
    })
    .flatten()
}

/// Constructs and registers an [`AndroidWidgetHost`] on the shared owner thread, returning its ID.
pub fn register_widget_host_with(
    factory: impl FnOnce() -> AndroidWidgetHost + Send + 'static,
) -> i64 {
    let Some(handle) = owner_handle() else {
        return 0;
    };
    if std::thread::current().id() == handle.thread_id {
        return 0;
    }
    let tx = handle.tx.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let id = NEXT_WIDGET_ID.fetch_add(1, Ordering::Relaxed);
    register_on_owner(
        &tx,
        OWNER_REPLY_TIMEOUT,
        id,
        factory,
        |tables, wid, host| {
            tables.widgets.insert(wid, host);
        },
        |host| {
            let reactive = host.reactive_session.clone();
            drop(host);
            reactive.reset();
        },
    )
}

/// Creates and registers a default counter widget host, returning its positive opaque ID.
pub fn create_registered_widget_host(
    width_px: i32,
    height_px: i32,
    scale_factor: f32,
    dark_mode: bool,
) -> i64 {
    let w = width_px.max(1) as u32;
    let h = height_px.max(1) as u32;
    register_widget_host_with(move || {
        AndroidWidgetHost::new_default_widget(w, h, scale_factor, dark_mode)
    })
}

/// Removes and drops a registered widget host, returning `true` if the ID existed.
pub fn destroy_registered_widget_host(widget_id: i64) -> bool {
    if widget_id <= 0 {
        return false;
    }
    exec_on_owner(move |tables| {
        let Some(host) = tables.widgets.remove(&widget_id) else {
            return false;
        };
        let reactive = host.reactive_session.clone();
        drop(host);
        reactive.reset();
        true
    })
    .unwrap_or(false)
}

/// Safely executes `f` against a registered [`AndroidWidgetHost`] on the shared owner thread,
/// returning `None` if `widget_id` is stale, invalid, or invoked re-entrantly.
pub fn with_registered_widget_host<R: Send + 'static>(
    widget_id: i64,
    f: impl FnOnce(&mut AndroidWidgetHost) -> R + Send + 'static,
) -> Option<R> {
    if widget_id <= 0 {
        return None;
    }
    exec_on_owner(move |tables| {
        let host = tables.widgets.get_mut(&widget_id)?;
        Some(f(host))
    })
    .flatten()
}

#[cfg(test)]
mod owner_timeout_tests {
    use super::*;

    #[test]
    fn saturated_queue_and_reply_timeout_return_none_without_blocking() {
        let (tx, rx) = mpsc::sync_channel::<OwnerJob>(1);
        tx.try_send(Box::new(|_| {})).expect("fill slot");
        assert!(dispatch_owner_job(&tx, Duration::from_millis(20), |_| 1).is_none());
        drop(rx.try_recv());
        assert!(dispatch_owner_job(&tx, Duration::from_millis(20), |_| 1).is_none());
    }

    #[test]
    fn timed_out_registration_runs_cleanup_and_never_inserts() {
        use std::sync::atomic::AtomicBool;
        let (tx, rx) = mpsc::sync_channel::<OwnerJob>(2);
        let (release_tx, release_rx) = mpsc::sync_channel::<()>(1);
        let inserted = Arc::new(AtomicBool::new(false));
        let cleaned = Arc::new(AtomicBool::new(false));
        let inserted_c = Arc::clone(&inserted);
        let cleaned_c = Arc::clone(&cleaned);
        let worker = std::thread::spawn(move || {
            let mut tables = OwnerTables {
                sessions: HashMap::new(),
                widgets: HashMap::new(),
            };
            if let Ok(job) = rx.recv() {
                job(&mut tables);
            }
            tables.sessions.len()
        });
        let reg = register_on_owner(
            &tx,
            Duration::from_millis(20),
            77,
            move || {
                match release_rx.recv() {
                    Ok(()) | Err(_) => {}
                }
                77_i32
            },
            move |_tables, _id, _val| {
                inserted_c.store(true, Ordering::Release);
            },
            move |_val| {
                cleaned_c.store(true, Ordering::Release);
            },
        );
        assert_eq!(reg, 0);
        release_tx.send(()).expect("release blocked factory");
        let remaining = worker.join().expect("join owner test worker");
        assert_eq!(remaining, 0);
        assert!(!inserted.load(Ordering::Acquire));
        assert!(cleaned.load(Ordering::Acquire));
    }
}
