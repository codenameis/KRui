//! WebAssembly (`web-dom`) unified launcher matching desktop `krui::launch` / `krui::launch_with_title`.

use krui_web::browser_launch::{
    has_browser_window, install_wasm_panic_hook, remove_browser_element_by_id,
    schedule_browser_raf_turn, set_browser_document_title, spawn_abortable_local_future,
    start_browser_raf_loop,
};
use krui_web::{WebDomTree, WebDomTreeBridge};
use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use ui::{AbortToken, AsyncWakeBridge, RuntimeHandle, UiTurnDriver, ViewRoot};

struct WasmAsyncBridge;

impl AsyncWakeBridge for WasmAsyncBridge {
    fn spawn_task(
        &self,
        task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
        cancelled: Arc<AtomicBool>,
    ) -> AbortToken {
        let on_abort = spawn_abortable_local_future(task, Arc::clone(&cancelled));
        AbortToken::new(cancelled, Some(on_abort))
    }

    fn wake_ui(&self) {
        schedule_browser_raf_turn();
    }
}

struct MountedWasmApp<V: ViewRoot<Ctx>, Ctx> {
    tree: WebDomTree,
    driver: UiTurnDriver<V, Ctx>,
    ctx: Ctx,
}

/// Mounts root view `V` onto the browser DOM using the default title (`"KRui Application"`).
pub fn launch<V: ViewRoot<Ctx> + 'static, Ctx: 'static>(ctx: Ctx) {
    launch_with_title::<V, Ctx>("KRui Application", ctx);
}

/// Mounts root view `V` onto the browser DOM with an explicit `document.title`.
pub fn launch_with_title<V: ViewRoot<Ctx> + 'static, Ctx: 'static>(title: &str, ctx: Ctx) {
    install_wasm_panic_hook();
    if !has_browser_window() {
        return;
    }
    set_browser_document_title(title);
    let runtime = RuntimeHandle::new(Arc::new(WasmAsyncBridge));
    let mut tree = WebDomTree::new_batched();
    let _ = tree.register_scoped_stylesheet(
        "krui-ua-baseline",
        &krui_web::ua_css::build_ua_stylesheet(true),
    );
    let mut driver = UiTurnDriver::<V, Ctx>::new(runtime)
        .with_non_quiescent_policy(ui::NonQuiescentCommitPolicy::CommitPartial);
    let mut bridge =
        WebDomTreeBridge::with_waker(&mut tree, driver.event_queue(), driver.runtime().ui_waker());
    driver.mount_with_bridge(&mut bridge, &ctx);
    let _ = tree.flush_dom_batch();
    if tree.flush_dirty_canvases() || tree.has_pending_dom_batch() {
        schedule_browser_raf_turn();
    }
    remove_browser_element_by_id("krui-splash");

    let mounted = Rc::new(RefCell::new(MountedWasmApp { tree, driver, ctx }));
    let mounted_cb = Rc::clone(&mounted);
    let _started = start_browser_raf_loop(
        Box::new(move || match mounted_cb.try_borrow_mut() {
            Ok(mut guard) => {
                let MountedWasmApp { tree, driver, ctx } = &mut *guard;
                let mut bridge = WebDomTreeBridge::with_waker(
                    tree,
                    driver.event_queue(),
                    driver.runtime().ui_waker(),
                );
                // [Domain Why]: Strict single-rAF phase order (`I11`):
                // (1) UI turn diff -> (2) single DOM batch flush -> (3) dirty/token canvases.
                let did_turn = driver.flush_turn_with_bridge(&mut bridge, ctx)
                    || driver.last_flush_hit_emit_cap();
                let _ = tree.flush_dom_batch();
                if did_turn || tree.flush_dirty_canvases() || tree.has_pending_dom_batch() {
                    schedule_browser_raf_turn();
                }
            }
            _ => {
                schedule_browser_raf_turn();
            }
        }),
        Box::new(mounted),
    );
}
