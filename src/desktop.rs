//! Desktop `krui-winit` + `tokio` convenience launcher (`krui::launch`).

use krui_native::NativeApp;
use krui_scene::RenderBackendPreference;
use krui_winit::{run_app_window, EngineSession};
use std::sync::Arc;
use ui::{NonQuiescentCommitPolicy, ViewRoot};

const DEFAULT_WINDOW_WIDTH: u32 = 1024;
const DEFAULT_WINDOW_HEIGHT: u32 = 720;

fn build_desktop_session<V: ViewRoot<Ctx>, Ctx>(
    ctx: &Ctx,
    backend: RenderBackendPreference,
) -> Result<EngineSession<NativeApp<V, Ctx, &Ctx>>, &'static str> {
    let handle = krui_signals::try_tokio_handle()
        .map_err(|_| "failed to initialize shared tokio runtime")?;
    let app = NativeApp::<V, Ctx, &Ctx>::builder(ctx)
        .asset_loader(Arc::new(krui_assets::FsAssetLoader::new()))
        .with_tokio_handle(handle)
        .non_quiescent_policy(NonQuiescentCommitPolicy::CommitPartial)
        .build();
    Ok(EngineSession::new(
        app,
        DEFAULT_WINDOW_WIDTH,
        DEFAULT_WINDOW_HEIGHT,
        backend,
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
    let session = build_desktop_session::<V, Ctx>(ctx, RenderBackendPreference::Auto)?;
    run_app_window(title, session);
    Ok(())
}

/// Runs a headless software-rendered frontend session for `frames` frames without opening a window.
pub fn run_headless<V: ViewRoot<Ctx>, Ctx>(ctx: &Ctx, frames: usize) -> Result<(), &'static str> {
    let mut session = build_desktop_session::<V, Ctx>(ctx, RenderBackendPreference::ForceTinySkia)?;
    krui_winit::run_headless_session(&mut session, &mut (), frames);
    Ok(())
}
