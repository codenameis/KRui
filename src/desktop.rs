//! Desktop `krui-winit` + `tokio` convenience launcher (`krui::launch`).

use krui_core::RenderBackendPreference;
use krui_native::ViewTreeBridge;
use krui_winit::{run_app_window_with_hooks, EngineSession, WindowEventHooks, WinitWakeHandle};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use ui::{
    AbortToken, AsyncWakeBridge, NonQuiescentCommitPolicy, RuntimeHandle, UiTurnDriver, ViewRoot,
};

const DEFAULT_WINDOW_WIDTH: u32 = 1024;
const DEFAULT_WINDOW_HEIGHT: u32 = 720;

struct TokioWinitBridge {
    tokio_rt: tokio::runtime::Handle,
    wake_handle: Mutex<Option<WinitWakeHandle>>,
}

impl TokioWinitBridge {
    fn new(tokio_rt: tokio::runtime::Handle) -> Self {
        Self {
            tokio_rt,
            wake_handle: Mutex::new(None),
        }
    }

    fn set_wake_handle(&self, handle: WinitWakeHandle) {
        if let Ok(mut guard) = self.wake_handle.lock() {
            *guard = Some(handle);
        }
    }
}

impl AsyncWakeBridge for TokioWinitBridge {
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
        if let Ok(guard) = self.wake_handle.lock() {
            if let Some(handle) = guard.as_ref() {
                handle.wake();
            }
        }
    }
}

impl krui_ui_types::TaskSpawner for TokioWinitBridge {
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

struct DesktopHooks<'a, V: ViewRoot<Ctx>, Ctx> {
    driver: UiTurnDriver<V, Ctx>,
    ctx: &'a Ctx,
    bridge: Arc<TokioWinitBridge>,
}

impl<V: ViewRoot<Ctx>, Ctx> WindowEventHooks for DesktopHooks<'_, V, Ctx> {
    fn on_wake_handle_ready(&mut self, handle: WinitWakeHandle) {
        self.bridge.set_wake_handle(handle);
    }

    fn on_turn_flush(&mut self, session: &mut EngineSession) -> bool {
        let mut view_bridge = ViewTreeBridge::new(&mut session.tree, self.driver.event_queue());
        match self
            .driver
            .try_flush_turn_with_bridge(&mut view_bridge, self.ctx)
        {
            Ok(outcome) => outcome.did_work,
            Err(err) => {
                eprintln!("[krui::desktop] turn flush error: {err:?}");
                true
            }
        }
    }
}

fn build_desktop_session<V: ViewRoot<Ctx>, Ctx>(
    ctx: &Ctx,
    backend: RenderBackendPreference,
) -> Result<(EngineSession, DesktopHooks<'_, V, Ctx>), &'static str> {
    let handle = krui_signals::try_tokio_handle()
        .map_err(|_| "failed to initialize shared tokio runtime")?;
    let bridge = Arc::new(TokioWinitBridge::new(handle));
    let runtime = RuntimeHandle::new(bridge.clone());
    let mut driver: UiTurnDriver<V, Ctx> = UiTurnDriver::new(runtime)
        .with_non_quiescent_policy(NonQuiescentCommitPolicy::CommitPartial);
    let mut session = EngineSession::new(DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT, backend);
    session
        .tree
        .set_asset_loader(Arc::new(krui_assets::FsAssetLoader::new()));
    session.tree.set_task_spawner(bridge.clone());
    let mut view_bridge = ViewTreeBridge::new(&mut session.tree, driver.event_queue());
    driver.mount_with_bridge(&mut view_bridge, ctx);
    Ok((
        session,
        DesktopHooks {
            driver,
            ctx,
            bridge,
        },
    ))
}

/// Launches a native desktop window hosting root view `V` bound statically to `ctx`.
pub fn launch<V: ViewRoot<Ctx>, Ctx>(ctx: &Ctx) {
    launch_with_title::<V, Ctx>("KRui Application", ctx);
}

/// Launches a native desktop window with an explicit window `title`.
pub fn launch_with_title<V: ViewRoot<Ctx>, Ctx>(title: &str, ctx: &Ctx) {
    if let Err(err) = try_launch_with_title::<V, Ctx>(title, ctx) {
        eprintln!("[krui::launch_with_title] {err}");
    }
}

/// Launches a native desktop window reusing KRui's shared Tokio runtime handle.
pub fn try_launch_with_title<V: ViewRoot<Ctx>, Ctx>(
    title: &str,
    ctx: &Ctx,
) -> Result<(), &'static str> {
    let (session, hooks) = build_desktop_session::<V, Ctx>(ctx, RenderBackendPreference::Auto)?;
    run_app_window_with_hooks(title, session, hooks);
    Ok(())
}

/// Runs a headless software-rendered frontend session for `frames` frames without opening a window.
pub fn run_headless<V: ViewRoot<Ctx>, Ctx>(ctx: &Ctx, frames: usize) -> Result<(), &'static str> {
    let (mut session, mut hooks) =
        build_desktop_session::<V, Ctx>(ctx, RenderBackendPreference::ForceTinySkia)?;
    krui_winit::run_headless_session(&mut session, &mut hooks, frames);
    Ok(())
}
