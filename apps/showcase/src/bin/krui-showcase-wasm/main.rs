//! WebAssembly (`web-dom`) entrypoint mounting the `.htmlx` `MainPage` showcase onto `#krui-root`.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

#[cfg(target_arch = "wasm32")]
mod wasm_host {
    use krui::web::{WebDomTree, WebDomTreeBridge};
    use krui_showcase::ui::pages::main_page::MainPage;
    use krui_showcase::ShowcaseApp;
    use std::any::Any;
    use std::cell::RefCell;
    use std::future::Future;
    use std::pin::Pin;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use ui::{AbortToken, AsyncWakeBridge, RuntimeHandle, UiTurnDriver};
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::JsCast;

    type RafClosureSlot = Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>>;

    #[derive(Clone)]
    struct RafScheduler {
        win: web_sys::Window,
        scheduled: Rc<RefCell<bool>>,
        cb_slot: RafClosureSlot,
    }

    impl RafScheduler {
        fn schedule(&self) {
            if *self.scheduled.borrow() {
                return;
            }
            if let Some(cb) = self.cb_slot.borrow().as_ref() {
                *self.scheduled.borrow_mut() = true;
                if self
                    .win
                    .request_animation_frame(cb.as_ref().unchecked_ref())
                    .is_err()
                {
                    *self.scheduled.borrow_mut() = false;
                }
            }
        }
    }

    thread_local! {
        static SHOWCASE_KEEPALIVE: RefCell<Option<Box<dyn Any>>> = const { RefCell::new(None) };
        static RAF_SCHEDULER: RefCell<Option<RafScheduler>> = const { RefCell::new(None) };
    }

    struct AbortableFuture {
        inner: Option<Pin<Box<dyn Future<Output = ()> + Send + 'static>>>,
        cancelled: Arc<AtomicBool>,
        waker: Arc<std::sync::Mutex<Option<std::task::Waker>>>,
    }

    impl Future for AbortableFuture {
        type Output = ();

        fn poll(mut self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
            if self.cancelled.load(Ordering::Acquire) {
                self.inner = None;
                return std::task::Poll::Ready(());
            }
            if let Ok(mut slot) = self.waker.lock() {
                *slot = Some(cx.waker().clone());
            }
            let Some(fut) = self.inner.as_mut() else {
                return std::task::Poll::Ready(());
            };
            let poll = fut.as_mut().poll(cx);
            if poll.is_ready() {
                self.inner = None;
                if let Ok(mut slot) = self.waker.lock() {
                    slot.take();
                }
            }
            poll
        }
    }

    struct WasmAsyncBridge;

    impl AsyncWakeBridge for WasmAsyncBridge {
        fn spawn_task(
            &self,
            task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
            cancelled: Arc<AtomicBool>,
        ) -> AbortToken {
            let cancel_flag = Arc::clone(&cancelled);
            let waker_slot = Arc::new(std::sync::Mutex::new(None::<std::task::Waker>));
            let waker_abort = Arc::clone(&waker_slot);
            let wrapped = AbortableFuture {
                inner: Some(task),
                cancelled: cancel_flag,
                waker: waker_slot,
            };
            wasm_bindgen_futures::spawn_local(wrapped);
            AbortToken::new(
                cancelled,
                Some(Box::new(move || {
                    if let Ok(mut slot) = waker_abort.lock() {
                        if let Some(w) = slot.take() {
                            w.wake();
                        }
                    }
                })),
            )
        }

        fn wake_ui(&self) {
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
    }

    struct MountedWasmShowcase {
        tree: WebDomTree,
        driver: UiTurnDriver<MainPage, ShowcaseApp>,
        app: ShowcaseApp,
    }

    pub(super) fn run_browser_showcase() {
        std::panic::set_hook(Box::new(|info| {
            web_sys::console::error_1(&format!("KRUI WASM PANIC: {info}").into());
        }));
        let Some(win) = web_sys::window() else {
            return;
        };
        let app = ShowcaseApp::new();
        let runtime = RuntimeHandle::new(Arc::new(WasmAsyncBridge));
        let mut tree = WebDomTree::new();
        let _ = tree.register_scoped_stylesheet(
            "krui-ua-baseline",
            &krui::web::ua_css::build_ua_stylesheet(true),
        );
        let mut driver = UiTurnDriver::<MainPage, ShowcaseApp>::new(runtime);
        let mut bridge = WebDomTreeBridge::with_waker(
            &mut tree,
            driver.event_queue(),
            driver.runtime().ui_waker(),
        );
        driver.mount_with_bridge(&mut bridge, &app);

        if let Some(el) = win
            .document()
            .and_then(|d| d.get_element_by_id("krui-splash"))
        {
            el.remove();
        }

        let mounted = Rc::new(RefCell::new(MountedWasmShowcase { tree, driver, app }));
        let scheduled = Rc::new(RefCell::new(false));
        let cb_slot: RafClosureSlot = Rc::new(RefCell::new(None));
        let scheduler = RafScheduler {
            win,
            scheduled: Rc::clone(&scheduled),
            cb_slot: Rc::clone(&cb_slot),
        };
        RAF_SCHEDULER.with(|cell| {
            *cell.borrow_mut() = Some(scheduler);
        });

        let mounted_cb = Rc::clone(&mounted);
        let scheduled_cb = Rc::clone(&scheduled);
        let raf_closure = Closure::wrap(Box::new(move |_ts: f64| {
            *scheduled_cb.borrow_mut() = false;
            if let Ok(mut guard) = mounted_cb.try_borrow_mut() {
                let MountedWasmShowcase { tree, driver, app } = &mut *guard;
                let mut bridge = WebDomTreeBridge::with_waker(
                    tree,
                    driver.event_queue(),
                    driver.runtime().ui_waker(),
                );
                let _ = driver.flush_turn_with_bridge(&mut bridge, app);
            } else {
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
        }) as Box<dyn FnMut(f64)>);
        *cb_slot.borrow_mut() = Some(raf_closure);
        RAF_SCHEDULER.with(|cell| {
            if let Some(sched) = cell.borrow().as_ref() {
                sched.schedule();
            }
        });

        SHOWCASE_KEEPALIVE.with(|cell| {
            *cell.borrow_mut() = Some(Box::new((mounted, cb_slot)));
        });
    }
}

fn main() -> Result<(), &'static str> {
    #[cfg(target_arch = "wasm32")]
    {
        wasm_host::run_browser_showcase();
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        Err("krui-showcase-wasm must be compiled for wasm32-unknown-unknown")
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use krui::web::{MockDomBackend, WebDomTree, WebDomTreeBridge};
    use krui_showcase::ui::pages::main_page::MainPage;
    use krui_showcase::ShowcaseApp;
    use std::sync::Arc;
    use ui::{ManualAsyncBridge, RuntimeHandle, UiTurnDriver};

    #[test]
    fn wasm_showcase_binary_mounts_and_unmounts_cleanly_on_web_dom() {
        let app = ShowcaseApp::new();
        let bridge = Arc::new(ManualAsyncBridge::new());
        let runtime = RuntimeHandle::new(bridge);
        let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
        let mut driver = UiTurnDriver::<MainPage, ShowcaseApp>::new(runtime);
        let mut dom_bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        driver.mount_with_bridge(&mut dom_bridge, &app);

        let root_count = tree.with_backend_ref(|b| {
            b.as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend")
                .roots()
                .len()
        });
        assert!(root_count > 0, "expected MainPage root in WebDomTree");

        let mut dom_bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        driver.unmount_with_bridge(&mut dom_bridge);
        let listeners_after = tree.with_backend_ref(|b| {
            b.as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend")
                .active_listener_count()
        });
        assert_eq!(listeners_after, 0, "unmount must detach all web listeners");
    }
}
