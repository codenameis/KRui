//! Executor-neutral [`NativeApp`] builder and [`HostedApp`] adapter over `CoreApp` + `UiTurnDriver`.

use crate::bridge::ViewTreeBridge;
use krui_a11y::AccessTree;
use krui_core::CoreApp;
use krui_host_api::{
    ColdBudget, ColdOutcome, FrameCommit, HostEnvPatch, HostInputEvent, HostedApp, InputOutcome,
    NextFrame, PollOutcome,
};
use krui_scene::PaintScene;
use krui_style::Color;
use krui_ui_types::{AssetLoader, Size, TaskSpawner, Timestamp, UiWaker};
use std::borrow::Borrow;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use ui::{
    AbortToken, AsyncWakeBridge, ComponentInstance, NonQuiescentCommitPolicy, RuntimeHandle,
    UiTurnDriver, ViewRoot,
};

struct NoopAsyncBridge;

impl AsyncWakeBridge for NoopAsyncBridge {
    fn spawn_task(
        &self,
        _task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
        cancelled: Arc<AtomicBool>,
    ) -> AbortToken {
        AbortToken::new(cancelled, None)
    }

    fn wake_ui(&self) {}
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
struct TokioNativeBridge {
    tokio_rt: tokio::runtime::Handle,
    waker: Mutex<(Option<Arc<dyn UiWaker>>, bool)>,
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
impl TokioNativeBridge {
    fn new(tokio_rt: tokio::runtime::Handle) -> Self {
        Self {
            tokio_rt,
            waker: Mutex::new((None, false)),
        }
    }

    fn set_waker(&self, waker: Arc<dyn UiWaker>) {
        let (prev, pending) = self
            .waker
            .lock()
            .ok()
            .map(|mut guard| {
                (
                    guard.0.replace(Arc::clone(&waker)),
                    std::mem::take(&mut guard.1),
                )
            })
            .unwrap_or((None, false));
        drop(prev);
        if pending {
            waker.wake();
        }
    }
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
impl AsyncWakeBridge for TokioNativeBridge {
    fn spawn_task(
        &self,
        task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
        cancelled: Arc<AtomicBool>,
    ) -> AbortToken {
        let join_handle = self.tokio_rt.spawn(task);
        let abort_handle = join_handle.abort_handle();
        AbortToken::new(
            cancelled,
            Some(Box::new(move || {
                abort_handle.abort();
            })),
        )
    }

    fn wake_ui(&self) {
        let waker = self.waker.lock().ok().and_then(|mut guard| {
            guard.0.clone().or_else(|| {
                guard.1 = true;
                None
            })
        });
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
impl TaskSpawner for TokioNativeBridge {
    fn spawn(&self, task: Box<dyn FnOnce() + Send>) {
        drop(self.tokio_rt.spawn(async move {
            task();
        }));
    }

    fn spawn_blocking(
        &self,
        task: Box<dyn FnOnce() + Send>,
    ) -> Result<krui_ui_types::AbortToken, String> {
        let join_handle = self.tokio_rt.spawn_blocking(task);
        let abort_handle = join_handle.abort_handle();
        Ok(krui_ui_types::AbortToken::new(move || {
            abort_handle.abort();
        }))
    }

    fn wake_ui(&self) {
        <Self as AsyncWakeBridge>::wake_ui(self);
    }
}

trait WakerSink: Send + Sync {
    fn update_waker(&self, waker: Arc<dyn UiWaker>);
}

#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
impl WakerSink for TokioNativeBridge {
    fn update_waker(&self, waker: Arc<dyn UiWaker>) {
        self.set_waker(waker);
    }
}

/// Composed native KRui application pairing a declarative `ui` root with [`CoreApp`].
///
/// Field declaration order ensures `driver` unmounts cleanly before `core` drops `ViewTree`.
pub struct NativeApp<V: ComponentInstance<Ctx>, Ctx, C: Borrow<Ctx> = Ctx> {
    driver: UiTurnDriver<V, Ctx>,
    ctx: C,
    waker_sink: Option<Arc<dyn WakerSink>>,
    core: CoreApp,
    _marker: PhantomData<fn() -> Ctx>,
}

/// Fluent builder constructing an executor-neutral [`NativeApp`].
pub struct NativeAppBuilder<V: ComponentInstance<Ctx>, Ctx, C: Borrow<Ctx> = Ctx> {
    ctx: C,
    asset_loader: Option<Arc<dyn AssetLoader>>,
    task_spawner: Option<Arc<dyn TaskSpawner>>,
    async_bridge: Option<Arc<dyn AsyncWakeBridge>>,
    waker_sink: Option<Arc<dyn WakerSink>>,
    initial_viewport: Option<(Size, f32)>,
    clear_color: Option<Color>,
    policy: NonQuiescentCommitPolicy,
    isolated: bool,
    _marker: PhantomData<fn() -> (V, Ctx)>,
}

impl<V: ComponentInstance<Ctx>, Ctx, C: Borrow<Ctx>> NativeAppBuilder<V, Ctx, C> {
    /// Injects an [`AssetLoader`] into the underlying `ViewTree`.
    #[must_use]
    pub fn asset_loader(mut self, loader: Arc<dyn AssetLoader>) -> Self {
        self.asset_loader = Some(loader);
        self
    }

    /// Injects an executor-neutral [`TaskSpawner`] into the underlying `ViewTree`.
    #[must_use]
    pub fn task_spawner(mut self, spawner: Arc<dyn TaskSpawner>) -> Self {
        self.task_spawner = Some(spawner);
        self
    }

    /// Injects an [`AsyncWakeBridge`] powering `Job<C>` / `Async<T>` execution.
    #[must_use]
    pub fn async_bridge(mut self, bridge: Arc<dyn AsyncWakeBridge>) -> Self {
        self.async_bridge = Some(bridge);
        self.waker_sink = None;
        self
    }

    /// Installs a Tokio-backed bridge for both `ui::AsyncWakeBridge` and `krui_ui_types::TaskSpawner`.
    #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
    #[must_use]
    pub fn with_tokio_handle(mut self, handle: tokio::runtime::Handle) -> Self {
        let bridge = Arc::new(TokioNativeBridge::new(handle));
        self.async_bridge = Some(bridge.clone());
        self.task_spawner = Some(bridge.clone());
        self.waker_sink = Some(bridge);
        self
    }

    /// Sets the initial viewport size and DPI scale factor before mounting `V`.
    #[must_use]
    pub const fn initial_viewport(mut self, size: Size, scale: f32) -> Self {
        self.initial_viewport = Some((size, scale));
        self
    }

    /// Sets the clear color used by the scene pool.
    #[must_use]
    pub const fn clear_color(mut self, color: Color) -> Self {
        self.clear_color = Some(color);
        self
    }

    /// Configures commit behavior when child `Emit<T>` draining hits its pass cap.
    #[must_use]
    pub const fn non_quiescent_policy(mut self, policy: NonQuiescentCommitPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Uses a dedicated isolated `ReactiveSession` reset automatically when dropped.
    #[must_use]
    pub const fn isolated(mut self, isolated: bool) -> Self {
        self.isolated = isolated;
        self
    }

    /// Builds and mounts the declarative root view onto a fresh [`CoreApp`].
    #[must_use]
    pub fn build(self) -> NativeApp<V, Ctx, C> {
        let mut core = if self.isolated {
            CoreApp::new_isolated()
        } else {
            CoreApp::new()
        };
        if let Some(color) = self.clear_color {
            core = core.with_clear_color(color);
        }
        if let Some((size, scale)) = self.initial_viewport {
            core.resize(size, scale);
        }
        if let Some(loader) = self.asset_loader {
            core.tree_mut().set_asset_loader(loader);
        }
        if let Some(spawner) = self.task_spawner {
            core.tree_mut().set_task_spawner(spawner);
        }
        let bridge: Arc<dyn AsyncWakeBridge> = self
            .async_bridge
            .unwrap_or_else(|| Arc::new(NoopAsyncBridge));
        let runtime = RuntimeHandle::new(bridge);
        let mut driver: UiTurnDriver<V, Ctx> =
            UiTurnDriver::new(runtime).with_non_quiescent_policy(self.policy);
        let ctx_ref = self.ctx.borrow();
        let events = driver.event_queue();
        core.with_tree_reactive(|tree| {
            let mut view_bridge = ViewTreeBridge::new(tree, events);
            driver.mount_with_bridge(&mut view_bridge, ctx_ref);
        });
        NativeApp {
            driver,
            ctx: self.ctx,
            waker_sink: self.waker_sink,
            core,
            _marker: PhantomData,
        }
    }
}

impl<V: ComponentInstance<Ctx>, Ctx, C: Borrow<Ctx>> NativeApp<V, Ctx, C> {
    /// Starts building a [`NativeApp`] rooted at `ViewRoot` component `V`.
    #[must_use]
    pub fn builder(ctx: C) -> NativeAppBuilder<V, Ctx, C>
    where
        V: ViewRoot<Ctx>,
    {
        NativeAppBuilder {
            ctx,
            asset_loader: None,
            task_spawner: None,
            async_bridge: None,
            waker_sink: None,
            initial_viewport: None,
            clear_color: None,
            policy: NonQuiescentCommitPolicy::CommitPartial,
            isolated: false,
            _marker: PhantomData,
        }
    }

    /// Borrows the wrapped [`CoreApp`].
    #[must_use]
    pub const fn core(&self) -> &CoreApp {
        &self.core
    }

    /// Mutably borrows the wrapped [`CoreApp`].
    pub fn core_mut(&mut self) -> &mut CoreApp {
        &mut self.core
    }

    /// Returns the latest assembled [`PaintScene`].
    #[must_use]
    pub fn current_scene(&self) -> &PaintScene {
        krui_host_api::EngineHudExt::current_scene(&self.core)
    }

    /// Returns the error from the most recent frontend turn flush, if any.
    #[must_use]
    pub const fn last_turn_error(&self) -> Option<ui::TurnFlushError> {
        self.driver.last_flush_error()
    }

    fn flush_turn(&mut self) -> bool {
        let events = self.driver.event_queue();
        let ctx_ref = self.ctx.borrow();
        let driver = &mut self.driver;
        let core = &mut self.core;
        core.with_tree_reactive(|tree| {
            let mut view_bridge = ViewTreeBridge::new(tree, events);
            driver.flush_turn_with_bridge(&mut view_bridge, ctx_ref)
                || driver.last_flush_hit_emit_cap()
        })
    }
}

impl<V: ComponentInstance<Ctx>, Ctx, C: Borrow<Ctx>> HostedApp for NativeApp<V, Ctx, C> {
    fn set_waker(&mut self, waker: Arc<dyn UiWaker>) {
        if let Some(sink) = &self.waker_sink {
            sink.update_waker(Arc::clone(&waker));
        }
        self.core.set_waker(waker);
    }

    fn resize(&mut self, size: Size, scale: f32) {
        self.core.resize(size, scale);
    }

    fn configure(&mut self, patch: HostEnvPatch) {
        self.core.configure(patch);
    }

    fn invalidate_damage(&mut self) {
        self.core.invalidate_damage();
    }

    fn trim_idle_memory(&mut self) {
        self.core.trim_idle_memory();
    }

    fn poll(&mut self, now: Timestamp) -> PollOutcome {
        let did_turn = self.flush_turn();
        let mut outcome = self.core.poll(now);
        outcome.needs_frame |= did_turn;
        if did_turn {
            outcome.next_frame = NextFrame::Active;
        }
        outcome
    }

    fn input(&mut self, event: HostInputEvent) -> InputOutcome {
        let out_before = self.core.input(event);
        let did_turn = self.flush_turn();
        let out_after = self.core.take_platform_output();
        let mut platform = out_before.platform;
        platform.merge_from(out_after);
        InputOutcome {
            handled: out_before.handled || did_turn,
            needs_frame: out_before.needs_frame || did_turn,
            platform,
        }
    }

    fn commit(&mut self, now: Timestamp, slot: &mut FrameCommit) {
        let _ = self.flush_turn();
        self.core.commit(now, slot);
    }

    fn run_cold(&mut self, budget: ColdBudget) -> ColdOutcome {
        self.core.run_cold(budget)
    }

    fn note_presented(&mut self, at: Timestamp) {
        self.core.note_presented(at);
    }

    fn semantics(&mut self) -> AccessTree {
        self.core.semantics()
    }

    fn ime_output(&self) -> krui_host_api::ImeOutput {
        self.core.ime_output()
    }
}

impl<V: ComponentInstance<Ctx>, Ctx, C: Borrow<Ctx>> Drop for NativeApp<V, Ctx, C> {
    fn drop(&mut self) {
        let events = self.driver.event_queue();
        let driver = &mut self.driver;
        let core = &mut self.core;
        core.with_tree_reactive(|tree| {
            let mut view_bridge = ViewTreeBridge::new(tree, events);
            driver.unmount_with_bridge(&mut view_bridge);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_core::ElementRoleFlags;
    use krui_host_api::ClipboardRequest;
    use krui_ui_types::{
        BridgeNodeId, DispatchedEvent, EventModifiers, KeyInfo, Mods, RetainedTreeBridge,
        UiDomEventKind,
    };
    use ui::{CompletedJob, ComponentId};

    struct CopyButtonView {
        clicked: bool,
    }

    impl ComponentInstance<()> for CopyButtonView {
        type MountState = (BridgeNodeId, BridgeNodeId);

        fn create(_ctx: &(), _owner_id: ComponentId, _runtime: &RuntimeHandle) -> Self {
            Self { clicked: false }
        }

        fn mount(
            &mut self,
            _owner_id: ComponentId,
            tree: &mut dyn RetainedTreeBridge,
            parent: Option<BridgeNodeId>,
            _ctx: &(),
            runtime: &RuntimeHandle,
        ) -> Self::MountState {
            let root = tree.create_element(parent, "div");
            let btn = tree.create_element(Some(root), "button");
            tree.set_event_listener(
                btn,
                UiDomEventKind::Click,
                EventModifiers::default(),
                runtime.next_event_target_id(),
            );
            (root, btn)
        }

        fn root_node(state: &Self::MountState) -> BridgeNodeId {
            state.0
        }

        fn set_external_classes(
            &mut self,
            _state: &mut Self::MountState,
            _classes: &[&str],
            _tree: &mut dyn RetainedTreeBridge,
        ) {
        }

        fn dispatch_event(
            &mut self,
            _state: &mut Self::MountState,
            _event: &DispatchedEvent,
            _ctx: &(),
            _runtime: &RuntimeHandle,
        ) -> bool {
            self.clicked = true;
            true
        }

        fn apply_completed_job(
            &mut self,
            _state: &mut Self::MountState,
            job: CompletedJob,
        ) -> Option<CompletedJob> {
            Some(job)
        }

        fn drain_child_emits(&mut self, _state: &mut Self::MountState) -> bool {
            false
        }

        fn clear_pending_emits(&mut self, _state: &mut Self::MountState) {}

        fn reconcile(
            &mut self,
            _state: &mut Self::MountState,
            _tree: &mut dyn RetainedTreeBridge,
            _ctx: &(),
            _runtime: &RuntimeHandle,
        ) {
        }

        fn unmount(self, state: Self::MountState, tree: &mut dyn RetainedTreeBridge) {
            tree.unmount(state.0);
        }
    }

    impl ui::RootViewHasNoEmit for CopyButtonView {}

    impl ViewRoot<()> for CopyButtonView {}

    #[test]
    fn native_app_input_preserves_one_shot_clipboard_across_turn_flush() {
        let mut app = NativeApp::<CopyButtonView, ()>::builder(())
            .isolated(true)
            .build();
        let input_id = app.core_mut().with_tree_reactive(|tree| {
            tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT)
        });
        assert!(app.input(HostInputEvent::FocusNode(input_id)).handled);
        drop(app.input(HostInputEvent::TextInput("KRui".into())));
        drop(app.input(HostInputEvent::Key {
            info: KeyInfo::Character {
                logical: "a".into(),
                text: Some("a".into()),
            },
            mods: Mods::NONE.with_ctrl(true),
            repeat: false,
        }));
        let outcome = app.input(HostInputEvent::Key {
            info: KeyInfo::Character {
                logical: "c".into(),
                text: Some("c".into()),
            },
            mods: Mods::NONE.with_ctrl(true),
            repeat: false,
        });
        assert_eq!(
            outcome.platform.clipboard,
            ClipboardRequest::Write("KRui".into())
        );
    }
}
