//! Desktop `krui-winit` + `tokio` convenience launcher (`krui::launch`) and sole `KRUI_*` env parser.

use krui_native::NativeApp;
use krui_scene::{
    GpuApiBackend, GpuPowerPreference, MemoryBudgetProfile, RenderBackendPreference,
    RendererRuntimeConfig,
};
use krui_winit::{EngineSession, run_app_window};
use std::sync::Arc;
use ui::{NonQuiescentCommitPolicy, ViewRoot};

const DEFAULT_WINDOW_WIDTH: u32 = 1024;
const DEFAULT_WINDOW_HEIGHT: u32 = 720;

/// Parses `KRUI_*` renderer environment variables into a pure [`RendererRuntimeConfig`].
#[must_use]
pub fn renderer_config_from_env() -> RendererRuntimeConfig {
    let backend_preference = std::env::var("KRUI_BACKEND")
        .ok()
        .and_then(|raw| RenderBackendPreference::parse_env_token(&raw))
        .unwrap_or_default();
    let power_preference = std::env::var("KRUI_GPU_PREFERENCE")
        .ok()
        .and_then(|raw| GpuPowerPreference::parse_env_token(&raw))
        .unwrap_or_default();
    let api_backend = std::env::var("KRUI_WGPU_BACKEND")
        .ok()
        .and_then(|raw| GpuApiBackend::parse_env_token(&raw))
        .unwrap_or_default();
    let memory_budget = std::env::var("KRUI_LOW_MEMORY")
        .ok()
        .and_then(|raw| MemoryBudgetProfile::parse_low_memory_flag(&raw))
        .unwrap_or_default();
    let verify_damage_parity = std::env::var("KRUI_VERIFY_DAMAGE_PARITY")
        .ok()
        .is_some_and(|raw| {
            let trimmed = raw.trim();
            trimmed.parse::<u8>() == Ok(1)
                || trimmed
                    .to_ascii_lowercase()
                    .parse::<bool>()
                    .unwrap_or(false)
        });
    RendererRuntimeConfig {
        backend_preference,
        power_preference,
        api_backend,
        memory_budget,
        verify_damage_parity,
    }
}

fn build_desktop_session<V: ViewRoot<Ctx> + 'static, Ctx: 'static>(
    ctx: Ctx,
    config: RendererRuntimeConfig,
) -> Result<EngineSession<NativeApp<V, Ctx, Ctx>>, String> {
    let handle = krui_signals::try_tokio_handle()
        .map_err(|err| format!("failed to initialize shared tokio runtime: {err}"))?;
    let app = NativeApp::<V, Ctx, Ctx>::builder(ctx)
        .asset_loader(Arc::new(krui_assets::FsAssetLoader::new()))
        .with_tokio_handle(handle)
        .non_quiescent_policy(NonQuiescentCommitPolicy::CommitPartial)
        .build();
    Ok(EngineSession::with_config(
        app,
        DEFAULT_WINDOW_WIDTH,
        DEFAULT_WINDOW_HEIGHT,
        config,
    ))
}

/// Launches a native desktop window hosting root view `V` bound to owned `ctx`.
pub fn launch<V: ViewRoot<Ctx> + 'static, Ctx: 'static>(ctx: Ctx) {
    launch_with_title::<V, Ctx>("KRui Application", ctx);
}

/// Launches a native desktop window with an explicit window `title`.
pub fn launch_with_title<V: ViewRoot<Ctx> + 'static, Ctx: 'static>(title: &str, ctx: Ctx) {
    if let Err(err) = try_launch_with_title::<V, Ctx>(title, ctx) {
        eprintln!("[krui::launch_with_title] {err}");
    }
}

/// Launches a native desktop window reusing KRui's shared Tokio runtime handle.
pub fn try_launch_with_title<V: ViewRoot<Ctx> + 'static, Ctx: 'static>(
    title: &str,
    ctx: Ctx,
) -> Result<(), String> {
    let session = build_desktop_session::<V, Ctx>(ctx, renderer_config_from_env())?;
    run_app_window(title, session);
    Ok(())
}

/// Launches a native desktop window with an explicit `title` and custom [`krui_winit::WindowEventHooks`].
pub fn launch_with_title_and_hooks<V, Ctx, H>(title: &str, ctx: Ctx, hooks: H)
where
    V: ViewRoot<Ctx> + 'static,
    Ctx: 'static,
    H: krui_winit::WindowEventHooks<NativeApp<V, Ctx, Ctx>>,
{
    if let Err(err) = try_launch_with_title_and_hooks::<V, Ctx, H>(title, ctx, hooks) {
        eprintln!("[krui::launch_with_title_and_hooks] {err}");
    }
}

/// Launches a native desktop window with custom [`krui_winit::WindowEventHooks`].
pub fn try_launch_with_title_and_hooks<V, Ctx, H>(
    title: &str,
    ctx: Ctx,
    hooks: H,
) -> Result<(), String>
where
    V: ViewRoot<Ctx> + 'static,
    Ctx: 'static,
    H: krui_winit::WindowEventHooks<NativeApp<V, Ctx, Ctx>>,
{
    let session = build_desktop_session::<V, Ctx>(ctx, renderer_config_from_env())?;
    krui_winit::run_app_window_with_hooks(title, session, hooks);
    Ok(())
}

/// Runs a headless software-rendered frontend session for `frames` frames without opening a window.
pub fn run_headless<V: ViewRoot<Ctx>, Ctx>(ctx: &Ctx, frames: usize) -> Result<(), String> {
    let handle = krui_signals::try_tokio_handle()
        .map_err(|err| format!("failed to initialize shared tokio runtime: {err}"))?;
    let app = NativeApp::<V, Ctx, &Ctx>::builder(ctx)
        .asset_loader(Arc::new(krui_assets::FsAssetLoader::new()))
        .with_tokio_handle(handle)
        .non_quiescent_policy(NonQuiescentCommitPolicy::CommitPartial)
        .build();
    let config = RendererRuntimeConfig {
        #[cfg(any(feature = "desktop", feature = "desktop-lite"))]
        backend_preference: RenderBackendPreference::ForceTinySkia,
        #[cfg(not(any(feature = "desktop", feature = "desktop-lite")))]
        backend_preference: RenderBackendPreference::Auto,
        ..RendererRuntimeConfig::default()
    };
    let mut session =
        EngineSession::with_config(app, DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT, config);
    krui_winit::run_headless_session(
        &mut session,
        &mut (),
        krui_winit::HeadlessStepConfig {
            frames,
            step_dt_secs: 0.0,
        },
    );
    Ok(())
}
