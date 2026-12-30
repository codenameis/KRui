//! Browser-only `wasm32` runtime primitives (panic hook, title/splash DOM helpers,
//! abortable local future spawner, and `requestAnimationFrame` driver) with zero `ui` coupling.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

type RafClosureSlot = Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>>;

#[derive(Clone)]
struct RafScheduler {
    win: web_sys::Window,
    raf_id: Rc<Cell<Option<i32>>>,
    cb_slot: RafClosureSlot,
}

impl RafScheduler {
    fn schedule(&self) {
        if self.raf_id.get().is_some() {
            return;
        }
        if let Some(cb) = self.cb_slot.borrow().as_ref()
            && let Ok(id) = self
                .win
                .request_animation_frame(cb.as_ref().unchecked_ref())
        {
            self.raf_id.set(Some(id));
        }
    }

    fn cancel(&self) {
        if let Some(id) = self.raf_id.take() {
            drop(self.win.cancel_animation_frame(id));
        }
    }
}

thread_local! {
    static APP_KEEPALIVE: RefCell<Option<Box<dyn Any>>> = const { RefCell::new(None) };
    static RAF_SCHEDULER: RefCell<Option<RafScheduler>> = const { RefCell::new(None) };
}

struct AbortableFuture {
    inner: Option<Pin<Box<dyn Future<Output = ()> + Send + 'static>>>,
    cancelled: Arc<AtomicBool>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl Future for AbortableFuture {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        // Store the waker before checking `cancelled` so a concurrent abort cannot miss a wake.
        if let Ok(mut slot) = self.waker.lock() {
            *slot = Some(cx.waker().clone());
        }
        if self.cancelled.load(Ordering::Acquire) {
            self.inner = None;
            if let Ok(mut slot) = self.waker.lock() {
                slot.take();
            }
            return Poll::Ready(());
        }
        let Some(fut) = self.inner.as_mut() else {
            return Poll::Ready(());
        };
        let poll = fut.as_mut().poll(cx);
        if poll.is_ready() || self.cancelled.load(Ordering::Acquire) {
            self.inner = None;
            if let Ok(mut slot) = self.waker.lock() {
                slot.take();
            }
            return Poll::Ready(());
        }
        Poll::Pending
    }
}

/// Returns `true` when executing inside a browser environment with a global `Window`.
pub fn has_browser_window() -> bool {
    web_sys::window().is_some()
}

/// Installs a panic hook logging Rust panics to the browser `console.error`.
pub fn install_wasm_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&format!("KRUI WASM PANIC: {info}").into());
    }));
}

/// Updates `document.title` in the active browser window.
pub fn set_browser_document_title(title: &str) {
    if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
        doc.set_title(title);
    }
}

/// Removes an element by DOM `id` if present (used to clear `#krui-splash` after first mount).
pub fn remove_browser_element_by_id(id: &str) {
    if let Some(el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id(id))
    {
        el.remove();
    }
}

/// Spawns a cancellable local future on `wasm-bindgen-futures`, returning an abort wake callback.
pub fn spawn_abortable_local_future(
    task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
    cancelled: Arc<AtomicBool>,
) -> Box<dyn FnOnce() + Send> {
    let waker_slot = Arc::new(Mutex::new(None::<Waker>));
    let waker_abort = Arc::clone(&waker_slot);
    let wrapped = AbortableFuture {
        inner: Some(task),
        cancelled,
        waker: waker_slot,
    };
    wasm_bindgen_futures::spawn_local(wrapped);
    Box::new(move || {
        if let Ok(mut slot) = waker_abort.lock()
            && let Some(w) = slot.take()
        {
            w.wake();
        }
    })
}

/// Schedules a discrete UI turn flush on the current microtask queue before the next input (`I10`).
pub fn schedule_browser_microtask_turn(on_flush: impl FnOnce() + 'static) {
    wasm_bindgen_futures::spawn_local(async move {
        on_flush();
    });
}

/// Returns `true` when the unified browser `requestAnimationFrame` loop is active (`I11`).
pub fn is_browser_raf_loop_active() -> bool {
    RAF_SCHEDULER
        .try_with(|cell| cell.borrow().is_some())
        .unwrap_or(false)
}

/// Schedules a turn flush on the next browser `requestAnimationFrame` callback.
pub fn schedule_browser_raf_turn() {
    if RAF_SCHEDULER
        .try_with(|cell| {
            if let Some(sched) = cell.borrow().as_ref() {
                sched.schedule();
            }
        })
        .is_err()
    {
        // [Domain Why]: TLS scheduler is already torn down during thread exit.
    }
}

/// Starts the browser `requestAnimationFrame` loop driving `on_frame` and retaining `keepalive`.
pub fn start_browser_raf_loop(mut on_frame: Box<dyn FnMut()>, keepalive: Box<dyn Any>) -> bool {
    let Some(win) = web_sys::window() else {
        return false;
    };
    RAF_SCHEDULER.with(|cell| {
        if let Some(prev) = cell.borrow().as_ref() {
            prev.cancel();
        }
    });
    let raf_id = Rc::new(Cell::new(None));
    let cb_slot: RafClosureSlot = Rc::new(RefCell::new(None));
    let scheduler = RafScheduler {
        win,
        raf_id: Rc::clone(&raf_id),
        cb_slot: Rc::clone(&cb_slot),
    };
    RAF_SCHEDULER.with(|cell| {
        *cell.borrow_mut() = Some(scheduler);
    });
    let raf_id_cb = Rc::clone(&raf_id);
    let raf_closure = Closure::wrap(Box::new(move |_ts: f64| {
        raf_id_cb.set(None);
        on_frame();
    }) as Box<dyn FnMut(f64)>);
    *cb_slot.borrow_mut() = Some(raf_closure);
    schedule_browser_raf_turn();
    APP_KEEPALIVE.with(|cell| {
        *cell.borrow_mut() = Some(Box::new((keepalive, cb_slot)));
    });
    true
}
