//! Headless deterministic test harness wrapping `krui-core::ViewTree` and `ui::UiTurnDriver`.

use crate::bridge::ViewTreeBridge;
use krui_core::ViewTree;
use krui_ui_types::BridgeNodeId;
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use std::future::Future;
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use std::pin::Pin;
use std::sync::Arc;
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use ui::AbortToken;
use ui::{AsyncWakeBridge, ComponentInstance, RuntimeHandle, UiTurnDriver};

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
struct HarnessTokioBridge {
    handle: tokio::runtime::Handle,
    wakes: AtomicU64,
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
impl AsyncWakeBridge for HarnessTokioBridge {
    fn spawn_task(
        &self,
        task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
        cancelled: Arc<AtomicBool>,
    ) -> AbortToken {
        let jh = self.handle.spawn(task);
        let ah = jh.abort_handle();
        AbortToken::new(cancelled, Some(Box::new(move || ah.abort())))
    }

    fn wake_ui(&self) {
        self.wakes.fetch_add(1, Ordering::AcqRel);
    }
}

/// Headless driver wrapping a real `krui-core::ViewTree` and [`UiTurnDriver`] for E2E testing.
pub struct TestHarness<'a, V, Ctx>
where
    V: ComponentInstance<Ctx>,
{
    tree: ViewTree,
    driver: UiTurnDriver<V, Ctx>,
    ctx: &'a Ctx,
    #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
    tokio_rt: Option<tokio::runtime::Runtime>,
}

impl<'a, V: ComponentInstance<Ctx>, Ctx> TestHarness<'a, V, Ctx> {
    /// Mounts `V` onto a fresh `ViewTree` using a live multi-thread Tokio runtime (when `tokio` is enabled).
    #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
    #[must_use]
    pub fn mount(ctx: &'a Ctx) -> Option<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .ok()?;
        let bridge = Arc::new(HarnessTokioBridge {
            handle: rt.handle().clone(),
            wakes: AtomicU64::new(0),
        });
        let runtime = RuntimeHandle::new(bridge);
        let mut tree = ViewTree::new();
        let mut driver: UiTurnDriver<V, Ctx> = UiTurnDriver::new(runtime);
        let mut view_bridge = ViewTreeBridge::new(&mut tree, driver.event_queue());
        driver.mount_with_bridge(&mut view_bridge, ctx);
        Some(Self {
            tree,
            driver,
            ctx,
            tokio_rt: Some(rt),
        })
    }

    /// Mounts `V` using a caller-provided [`AsyncWakeBridge`] for deterministic cancellation tests.
    #[must_use]
    pub fn mount_with_bridge(ctx: &'a Ctx, bridge: Arc<dyn AsyncWakeBridge>) -> Self {
        let runtime = RuntimeHandle::new(bridge);
        let mut tree = ViewTree::new();
        let mut driver: UiTurnDriver<V, Ctx> = UiTurnDriver::new(runtime);
        let mut view_bridge = ViewTreeBridge::new(&mut tree, driver.event_queue());
        driver.mount_with_bridge(&mut view_bridge, ctx);
        Self {
            tree,
            driver,
            ctx,
            #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
            tokio_rt: None,
        }
    }

    /// Runs one complete frontend turn flush (`events/jobs -> emits -> diff`).
    pub fn flush_turn(&mut self) -> bool {
        let mut view_bridge = ViewTreeBridge::new(&mut self.tree, self.driver.event_queue());
        self.driver
            .flush_turn_with_bridge(&mut view_bridge, self.ctx)
    }

    /// Runs CSS restyle, layout, and paint-scene assembly for the given viewport dimensions.
    pub fn layout(&mut self, width: u32, height: u32) {
        drop(self.tree.build_paint_scene(width, height));
    }

    /// Runs CSS restyle, layout, and returns the assembled [`krui_scene::PaintScene`].
    pub fn build_paint_scene(&mut self, width: u32, height: u32) -> krui_scene::PaintScene {
        self.tree.build_paint_scene(width, height).0
    }

    /// Dispatches a click directly on `node_id` (with bubbling + `.stop`) and flushes the resulting turn.
    pub fn click_node(&mut self, node_id: BridgeNodeId) -> bool {
        let dispatched = self.tree.dispatch_click_node(node_id);
        let flushed = self.flush_turn();
        dispatched || flushed
    }

    /// Dispatches a pointer click at `(x, y)` in logical coordinates and flushes the resulting turn.
    pub fn click_at(&mut self, x: f32, y: f32) -> bool {
        let dispatched = self.tree.dispatch_click(x, y);
        let flushed = self.flush_turn();
        dispatched || flushed
    }

    /// Waits up to `timeout` for at least one background `Job` completion via condvar, then flushes.
    pub fn wait_for_jobs(&mut self, timeout: Duration) -> bool {
        let _ = self.driver.runtime().wait_for_completed_job(timeout);
        self.flush_turn()
    }

    /// Unmounts the root component and cancels any active background jobs immediately.
    pub fn unmount(&mut self) {
        let mut view_bridge = ViewTreeBridge::new(&mut self.tree, self.driver.event_queue());
        self.driver.unmount_with_bridge(&mut view_bridge);
    }

    /// Borrows the underlying `ViewTree` for structural assertions.
    #[must_use]
    pub const fn tree(&self) -> &ViewTree {
        &self.tree
    }

    /// Mutably borrows the underlying `ViewTree` for synthetic input dispatch in tests.
    pub fn tree_mut(&mut self) -> &mut ViewTree {
        &mut self.tree
    }

    /// Finds all live nodes matching CSS class `class_name`.
    #[must_use]
    pub fn find_nodes_by_class(&self, class_name: &str) -> Vec<BridgeNodeId> {
        self.tree.find_nodes_by_class(class_name)
    }

    /// Returns the text content attached to `node_id`.
    #[must_use]
    pub fn node_text(&self, node_id: BridgeNodeId) -> Option<String> {
        self.tree.node_text(node_id)
    }

    /// Returns the value of attribute `name` on `node_id`.
    #[must_use]
    pub fn node_attr(&self, node_id: BridgeNodeId, name: &str) -> Option<String> {
        self.tree.node_attr(node_id, name)
    }

    /// Returns the active CSS classes on `node_id`.
    #[must_use]
    pub fn node_classes(&self, node_id: BridgeNodeId) -> Vec<String> {
        self.tree.node_classes(node_id)
    }

    /// Returns `true` when `node_id` is currently disabled.
    #[must_use]
    pub fn node_is_disabled(&self, node_id: BridgeNodeId) -> bool {
        self.tree.node_is_disabled(node_id)
    }

    /// Returns the root component's single HTML5 host node ID when mounted.
    #[must_use]
    pub fn root_node(&self) -> Option<BridgeNodeId> {
        self.driver.root_node()
    }
}

impl<V: ComponentInstance<Ctx>, Ctx> Drop for TestHarness<'_, V, Ctx> {
    fn drop(&mut self) {
        let mut view_bridge = ViewTreeBridge::new(&mut self.tree, self.driver.event_queue());
        self.driver.unmount_with_bridge(&mut view_bridge);
        #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
        if let Some(rt) = self.tokio_rt.take() {
            rt.shutdown_timeout(Duration::from_millis(50));
        }
    }
}
