//! Single-threaded `wasm32` chunked `web-dom` stress benchmark state kept outside `Send` futures.

use super::grid_view::{BenchClock, StressGridCtx, StressGridView};
use super::{StressConfig, StressTheme};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use ui::{ManualAsyncBridge, RuntimeHandle, UiTurnDriver};

static NEXT_BENCH_ID: AtomicU64 = AtomicU64::new(1);

struct ActiveWebBench {
    ctx: StressGridCtx,
    dom: krui_web::WebDomTree,
    driver: UiTurnDriver<StressGridView, StressGridCtx>,
}

thread_local! {
    static ACTIVE_BENCHES: RefCell<HashMap<u64, ActiveWebBench>> = RefCell::new(HashMap::new());
}

pub(super) struct WasmBenchGuard(u64);

impl WasmBenchGuard {
    pub(super) fn start(cfg: &StressConfig, theme: StressTheme) -> (Self, u64) {
        let id = NEXT_BENCH_ID.fetch_add(1, Ordering::Relaxed);
        let ctx = StressGridCtx {
            card_count: cfg.card_count,
            theme,
            step: Rc::new(Cell::new(0)),
            reconcile_calls: Rc::new(Cell::new(0)),
            created_nodes: Cell::new(0),
        };
        let t_mount = BenchClock::now();
        let mut dom = krui_web::WebDomTree::with_backend(Box::new(krui_web::MockDomBackend::new()));
        let mut driver: UiTurnDriver<StressGridView, _> =
            UiTurnDriver::new(RuntimeHandle::new(Arc::new(ManualAsyncBridge::new())));
        driver.mount_web(&mut dom, &ctx);
        let mount_us = t_mount.elapsed_us();
        ACTIVE_BENCHES.with(|map| {
            map.borrow_mut()
                .insert(id, ActiveWebBench { ctx, dom, driver });
        });
        (Self(id), mount_us)
    }

    pub(super) fn step_chunk(
        &self,
        chunk_start: usize,
        chunk_end: usize,
        warmup_iters: usize,
        samples: &mut Vec<u64>,
    ) {
        ACTIVE_BENCHES.with(|map| {
            let mut guard = map.borrow_mut();
            let Some(sess) = guard.get_mut(&self.0) else {
                return;
            };
            for step in chunk_start..chunk_end {
                sess.ctx.step.set(step + 1);
                let t0 = BenchClock::now();
                let flushed = sess.driver.flush_turn_web(&mut sess.dom, &sess.ctx);
                let dt = t0.elapsed_us();
                debug_assert!(flushed, "stress bench web turn must reconcile");
                if step >= warmup_iters {
                    samples.push(dt);
                }
            }
        });
    }

    pub(super) fn reconciled_nodes(&self) -> usize {
        ACTIVE_BENCHES.with(|map| {
            map.borrow()
                .get(&self.0)
                .map_or(0, |sess| sess.ctx.created_nodes.get())
        })
    }
}

impl Drop for WasmBenchGuard {
    fn drop(&mut self) {
        if let Some(mut sess) = ACTIVE_BENCHES.with(|map| map.borrow_mut().remove(&self.0)) {
            sess.driver.unmount_web(&mut sess.dom);
        }
    }
}
