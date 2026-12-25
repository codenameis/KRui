//! Headless deterministic test harness for `.htmlx` + `Widget`/`View` components.

#[cfg(feature = "native-engine")]
use crate::bridge::BridgeNodeId;
use crate::bridge::{AbortToken, AsyncWakeBridge};
#[cfg(feature = "native-engine")]
use crate::component::ComponentInstance;
#[cfg(feature = "native-engine")]
use crate::runtime::UiTurnDriver;
#[cfg(feature = "native-engine")]
use crate::runtime_handle::RuntimeHandle;
#[cfg(feature = "native-engine")]
use krui_core::ViewTree;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(any(feature = "desktop", feature = "native-engine"))]
use std::time::Duration;

struct QueuedManualTask {
    cancelled: Arc<AtomicBool>,
    future: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
}

/// Controllable async bridge for deterministic unit and integration testing without OS windows.
pub struct ManualAsyncBridge {
    tasks: Mutex<VecDeque<QueuedManualTask>>,
    wakes: AtomicU64,
}

impl ManualAsyncBridge {
    /// Creates an empty manual async bridge.
    #[must_use]
    pub fn new() -> Self {
        Self {
            tasks: Mutex::new(VecDeque::new()),
            wakes: AtomicU64::new(0),
        }
    }

    /// Returns the number of queued background tasks that have not been polled yet.
    #[must_use]
    pub fn pending_task_count(&self) -> usize {
        self.tasks.lock().map_or(0, |q| q.len())
    }

    /// Returns the number of times [`AsyncWakeBridge::wake_ui`] was signalled.
    #[must_use]
    pub fn wake_count(&self) -> u64 {
        self.wakes.load(Ordering::Acquire)
    }

    /// Returns the number of queued background tasks that have not been cancelled yet.
    #[must_use]
    pub fn live_pending_task_count(&self) -> usize {
        self.tasks.lock().map_or(0, |q| {
            q.iter()
                .filter(|item| !item.cancelled.load(Ordering::Acquire))
                .count()
        })
    }

    /// Polls each uncancelled queued task once with a no-op waker and drops completed/cancelled ones.
    pub fn poll_ready_once(&self) -> usize {
        let mut completed = 0usize;
        let drained = match self.tasks.lock() {
            Ok(mut q) => q.drain(..).collect::<Vec<_>>(),
            Err(_) => return 0,
        };
        let mut remaining = VecDeque::new();
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        for mut item in drained {
            if item.cancelled.load(Ordering::Acquire) {
                continue;
            }
            if item.future.as_mut().poll(&mut cx).is_ready() {
                completed += 1;
            } else {
                remaining.push_back(item);
            }
        }
        if let Ok(mut q) = self.tasks.lock() {
            remaining.append(&mut *q);
            *q = remaining;
        }
        completed
    }

    /// Polls queued futures synchronously to completion on a temporary current-thread executor
    /// (for non-timed futures or quick deterministic tests).
    #[cfg(feature = "desktop")]
    pub fn run_all_tokio(&self, timeout: Duration) -> bool {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return false;
        };
        let drained = match self.tasks.lock() {
            Ok(mut q) => q.drain(..).collect::<Vec<_>>(),
            Err(_) => return false,
        };
        rt.block_on(async move {
            let mut handles = Vec::with_capacity(drained.len());
            for item in drained {
                if item.cancelled.load(Ordering::Acquire) {
                    continue;
                }
                handles.push(tokio::spawn(item.future));
            }
            for h in handles {
                if tokio::time::timeout(timeout, h).await.is_err() {
                    return false;
                }
            }
            true
        })
    }
}

impl Default for ManualAsyncBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl AsyncWakeBridge for ManualAsyncBridge {
    fn spawn_task(
        &self,
        task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
        cancelled: Arc<AtomicBool>,
    ) -> AbortToken {
        if let Ok(mut q) = self.tasks.lock() {
            q.push_back(QueuedManualTask {
                cancelled: Arc::clone(&cancelled),
                future: task,
            });
        }
        AbortToken::new(cancelled, None)
    }

    fn wake_ui(&self) {
        self.wakes.fetch_add(1, Ordering::AcqRel);
    }
}

#[cfg(feature = "desktop")]
struct HarnessTokioBridge {
    handle: tokio::runtime::Handle,
    wakes: AtomicU64,
}

#[cfg(feature = "desktop")]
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
#[cfg(feature = "native-engine")]
pub struct TestHarness<'a, V, Ctx>
where
    V: ComponentInstance<Ctx>,
{
    tree: ViewTree,
    driver: UiTurnDriver<V, Ctx>,
    ctx: &'a Ctx,
    #[cfg(feature = "desktop")]
    tokio_rt: Option<tokio::runtime::Runtime>,
}

#[cfg(feature = "native-engine")]
impl<'a, V: ComponentInstance<Ctx>, Ctx> TestHarness<'a, V, Ctx> {
    /// Mounts `V` onto a fresh `ViewTree` using a live multi-thread Tokio runtime (when `desktop` is enabled).
    #[cfg(feature = "desktop")]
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
        driver.mount(&mut tree, ctx);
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
        driver.mount(&mut tree, ctx);
        Self {
            tree,
            driver,
            ctx,
            #[cfg(feature = "desktop")]
            tokio_rt: None,
        }
    }

    /// Runs one complete frontend turn flush (`events/jobs -> emits -> diff`).
    pub fn flush_turn(&mut self) -> bool {
        self.driver.flush_turn(&mut self.tree, self.ctx)
    }

    /// Runs CSS restyle, layout, and paint-scene assembly for the given viewport dimensions.
    pub fn layout(&mut self, width: u32, height: u32) {
        drop(self.tree.build_paint_scene(width, height));
    }

    /// Dispatches a click directly on `node_id` (with bubbling + `.stop`) and flushes the resulting turn.
    pub fn click_node(&mut self, node_id: BridgeNodeId) -> bool {
        let dispatched = self.tree.dispatch_click_node(node_id.into());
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
        self.driver.unmount(&mut self.tree);
    }

    /// Borrows the underlying `ViewTree` for structural assertions.
    #[must_use]
    pub const fn tree(&self) -> &ViewTree {
        &self.tree
    }

    /// Finds all live nodes matching CSS class `class_name`.
    #[must_use]
    pub fn find_nodes_by_class(&self, class_name: &str) -> Vec<BridgeNodeId> {
        self.tree
            .find_nodes_by_class(class_name)
            .into_iter()
            .map(Into::into)
            .collect()
    }

    /// Returns the text content attached to `node_id`.
    #[must_use]
    pub fn node_text(&self, node_id: BridgeNodeId) -> Option<String> {
        self.tree.node_text(node_id.into())
    }

    /// Returns the value of attribute `name` on `node_id`.
    #[must_use]
    pub fn node_attr(&self, node_id: BridgeNodeId, name: &str) -> Option<String> {
        self.tree.node_attr(node_id.into(), name)
    }

    /// Returns the active CSS classes on `node_id`.
    #[must_use]
    pub fn node_classes(&self, node_id: BridgeNodeId) -> Vec<String> {
        self.tree.node_classes(node_id.into())
    }

    /// Returns `true` when `node_id` is currently disabled.
    #[must_use]
    pub fn node_is_disabled(&self, node_id: BridgeNodeId) -> bool {
        self.tree.node_is_disabled(node_id.into())
    }

    /// Returns the root component's single HTML5 host node ID when mounted.
    #[must_use]
    pub fn root_node(&self) -> Option<BridgeNodeId> {
        self.driver.root_node()
    }
}

#[cfg(feature = "native-engine")]
impl<V: ComponentInstance<Ctx>, Ctx> Drop for TestHarness<'_, V, Ctx> {
    fn drop(&mut self) {
        self.driver.unmount(&mut self.tree);
        #[cfg(feature = "desktop")]
        if let Some(rt) = self.tokio_rt.take() {
            rt.shutdown_timeout(Duration::from_millis(50));
        }
    }
}
