//! Dedicated safe owner thread storing `!Send` [`AndroidSession`] and [`AndroidWidgetHost`]
//! handle tables so JNI calls from arbitrary Android threads (UI/Render/Binder/Input) never
//! silently drop, deadlock, or permanently break handle storage. Zero `unsafe`.

use crate::session::AndroidSession;
use crate::widget_host::AndroidWidgetHost;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::thread::ThreadId;

const OWNER_QUEUE_CAPACITY: usize = 256;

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
            let thread_id = tid_rx.recv().ok()?;
            Some(OwnerHandle {
                tx: Mutex::new(tx),
                thread_id,
            })
        })
        .as_ref()
}

pub(crate) fn exec_on_owner<R: Send + 'static>(
    f: impl FnOnce(&mut OwnerTables) -> R + Send + 'static,
) -> Option<R> {
    let handle = owner_handle()?;
    if std::thread::current().id() == handle.thread_id {
        return None;
    }
    let (reply_tx, reply_rx) = mpsc::sync_channel::<Option<R>>(1);
    let job: OwnerJob = Box::new(move |tables| {
        let res = catch_unwind(AssertUnwindSafe(|| f(tables))).ok();
        drop(reply_tx.send(res));
    });
    let tx = {
        let guard = handle.tx.lock().unwrap_or_else(|e| e.into_inner());
        guard.clone()
    };
    tx.send(job).ok()?;
    reply_rx.recv().ok().flatten()
}

/// Constructs and registers an [`AndroidSession`] on the shared owner thread, returning its ID.
pub fn register_session_with(factory: impl FnOnce() -> AndroidSession + Send + 'static) -> i64 {
    let id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
    exec_on_owner(move |tables| {
        tables.sessions.insert(id, factory());
        id
    })
    .unwrap_or(0)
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
    let id = NEXT_WIDGET_ID.fetch_add(1, Ordering::Relaxed);
    exec_on_owner(move |tables| {
        tables.widgets.insert(id, factory());
        id
    })
    .unwrap_or(0)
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
