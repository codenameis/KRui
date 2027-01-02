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

/// Interactive headless session supporting frame stepping and PNG framebuffer capture.
pub struct HeadlessSession<'a, V: ViewRoot<Ctx>, Ctx> {
    session: EngineSession<NativeApp<V, Ctx, &'a Ctx>>,
    elapsed_us: u64,
}

impl<'a, V: ViewRoot<Ctx>, Ctx> HeadlessSession<'a, V, Ctx> {
    /// Builds a headless session sized to `width` x `height` using `config`.
    pub fn new(
        ctx: &'a Ctx,
        width: u32,
        height: u32,
        config: RendererRuntimeConfig,
    ) -> Result<Self, String> {
        let handle = krui_signals::try_tokio_handle()
            .map_err(|err| format!("failed to initialize shared tokio runtime: {err}"))?;
        let app = NativeApp::<V, Ctx, &'a Ctx>::builder(ctx)
            .asset_loader(Arc::new(krui_assets::FsAssetLoader::new()))
            .with_tokio_handle(handle)
            .non_quiescent_policy(NonQuiescentCommitPolicy::CommitPartial)
            .build();
        Ok(Self {
            session: EngineSession::with_config(app, width, height, config),
            elapsed_us: 0,
        })
    }

    /// Mutable access to the hosted [`NativeApp`] for input dispatch and semantics queries.
    pub fn app_mut(&mut self) -> &mut NativeApp<V, Ctx, &'a Ctx> {
        self.session.app_mut()
    }

    /// Polls pending work, advances simulation time by `dt_secs`, and renders waiting for GPU work.
    pub fn step_frame(&mut self, dt_secs: f32) {
        let step_dt = if dt_secs.is_finite() && dt_secs > 0.0 {
            dt_secs
        } else {
            0.0
        };
        let _ = self.session.poll_and_step_with_gpu_wait(
            krui_ui_types::Timestamp::from_micros(self.elapsed_us),
            step_dt,
        );
        let step_us = (f64::from(step_dt) * 1_000_000.0).round() as u64;
        self.elapsed_us = self.elapsed_us.saturating_add(step_us);
    }

    /// Returns the most recently rendered RGBA framebuffer bytes when available.
    pub fn framebuffer_rgba(&mut self) -> Option<&[u8]> {
        self.session.framebuffer_rgba()
    }

    /// Saves the most recently rendered framebuffer as a straight-alpha PNG file.
    pub fn save_framebuffer_png(
        &mut self,
        path: impl AsRef<std::path::Path>,
    ) -> Result<(), String> {
        self.session.save_framebuffer_png(path)
    }
}
