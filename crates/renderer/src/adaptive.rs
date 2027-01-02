//! Adaptive CPU-first / hybrid / GPU renderer facade (`AdaptiveRenderer`).

use crate::RendererBackend;
#[cfg(feature = "cpu-fallback")]
use crate::TinySkiaRenderer;
#[cfg(feature = "gpu")]
use crate::gpu_context::GpuContext;
#[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
use crate::hybrid;
#[cfg(feature = "gpu")]
use crate::wgpu_backend::WgpuRenderer;
use krui_scene::{
    ActiveBackendKind, FrameRenderStats, GpuResourceLimits, PaintScene, RenderBackendPreference,
    RendererRuntimeConfig,
};
#[cfg(feature = "gpu")]
use std::sync::Arc;

#[cfg(not(feature = "cpu-fallback"))]
struct NoopFallbackRenderer;

#[cfg(not(feature = "cpu-fallback"))]
impl RendererBackend for NoopFallbackRenderer {
    fn backend_kind(&self) -> ActiveBackendKind {
        ActiveBackendKind::TinySkiaCpuFallback
    }

    fn render_scene(&mut self, _scene: &PaintScene) -> FrameRenderStats {
        FrameRenderStats::default()
    }

    fn framebuffer_rgba(&mut self) -> Option<&[u8]> {
        None
    }
}

/// High-level renderer wrapper starting in CPU-first hybrid mode or probing `wgpu` first (`Auto`),
/// or forcing `wgpu` / `tiny-skia` when explicitly configured via [`RendererRuntimeConfig`].
pub struct AdaptiveRenderer {
    backend: Box<dyn RendererBackend>,
    runtime_config: RendererRuntimeConfig,
    #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
    hybrid: Option<hybrid::HybridController>,
}

impl AdaptiveRenderer {
    /// Creates an `AdaptiveRenderer`, returning `Err` if `ForceWgpu` is requested and no GPU is available.
    pub fn try_new(
        width: u32,
        height: u32,
        preference: RenderBackendPreference,
        limits: GpuResourceLimits,
    ) -> Result<Self, String> {
        let config = RendererRuntimeConfig {
            backend_preference: preference,
            ..RendererRuntimeConfig::default()
        };
        Self::try_new_with_config(width, height, config, limits)
    }

    /// Creates an `AdaptiveRenderer` using an explicit injected [`RendererRuntimeConfig`].
    pub fn try_new_with_config(
        width: u32,
        height: u32,
        config: RendererRuntimeConfig,
        limits: GpuResourceLimits,
    ) -> Result<Self, String> {
        #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
        let mut hybrid_ctrl: Option<hybrid::HybridController> = None;
        let backend: Box<dyn RendererBackend> = match config.backend_preference {
            #[cfg(feature = "cpu-fallback")]
            RenderBackendPreference::ForceTinySkia | RenderBackendPreference::CpuFallback => {
                Box::new(TinySkiaRenderer::new(width, height, limits))
            }
            #[cfg(not(feature = "cpu-fallback"))]
            RenderBackendPreference::ForceTinySkia | RenderBackendPreference::CpuFallback => {
                return Err(
                    "CPU fallback (`tiny-skia`) requires the `cpu-fallback` feature".to_string(),
                );
            }
            #[cfg(feature = "gpu")]
            RenderBackendPreference::ForceWgpu => {
                let wgpu_renderer =
                    WgpuRenderer::try_new_with_config(width, height, limits, config).ok_or_else(
                        || "ForceWgpu requested, but no wgpu adapter is available".to_string(),
                    )?;
                Box::new(wgpu_renderer)
            }
            #[cfg(not(feature = "gpu"))]
            RenderBackendPreference::ForceWgpu => {
                return Err(
                    "ForceWgpu requested, but `krui-renderer` was built without the `gpu` feature"
                        .to_string(),
                );
            }
            #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
            RenderBackendPreference::Hybrid => {
                hybrid_ctrl = Some(hybrid::HybridController::new_with_config(
                    width, height, limits, config,
                ));
                Box::new(TinySkiaRenderer::new(width, height, limits))
            }
            #[cfg(all(feature = "gpu", not(feature = "cpu-fallback")))]
            RenderBackendPreference::Hybrid => {
                let wgpu_renderer =
                    WgpuRenderer::try_new_with_config(width, height, limits, config).ok_or_else(
                        || "No wgpu adapter available and `cpu-fallback` is disabled".to_string(),
                    )?;
                Box::new(wgpu_renderer)
            }
            #[cfg(all(not(feature = "gpu"), feature = "cpu-fallback"))]
            RenderBackendPreference::Hybrid => {
                Box::new(TinySkiaRenderer::new(width, height, limits))
            }
            #[cfg(all(not(feature = "gpu"), not(feature = "cpu-fallback")))]
            RenderBackendPreference::Hybrid => {
                return Err("No rendering backend enabled (`gpu` or `cpu-fallback`)".to_string());
            }
            #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
            RenderBackendPreference::Auto => {
                match WgpuRenderer::try_new_with_config(width, height, limits, config) {
                    Some(wgpu_renderer) => Box::new(wgpu_renderer),
                    _ => Box::new(TinySkiaRenderer::new(width, height, limits)),
                }
            }
            #[cfg(all(feature = "gpu", not(feature = "cpu-fallback")))]
            RenderBackendPreference::Auto => {
                let wgpu_renderer =
                    WgpuRenderer::try_new_with_config(width, height, limits, config).ok_or_else(
                        || "No wgpu adapter available and `cpu-fallback` is disabled".to_string(),
                    )?;
                Box::new(wgpu_renderer)
            }
            #[cfg(all(not(feature = "gpu"), feature = "cpu-fallback"))]
            RenderBackendPreference::Auto => Box::new(TinySkiaRenderer::new(width, height, limits)),
            #[cfg(all(not(feature = "gpu"), not(feature = "cpu-fallback")))]
            RenderBackendPreference::Auto => {
                return Err("No rendering backend enabled (`gpu` or `cpu-fallback`)".to_string());
            }
        };

        Ok(Self {
            backend,
            runtime_config: config,
            #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
            hybrid: hybrid_ctrl,
        })
    }

    /// Creates a GPU-backed `AdaptiveRenderer` sharing an existing [`GpuContext`] without
    /// allocating an offscreen framebuffer until [`Self::render_scene`] is explicitly called.
    #[cfg(feature = "gpu")]
    pub fn from_shared_gpu_context(
        context: Arc<GpuContext>,
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
    ) -> Self {
        let runtime_config = RendererRuntimeConfig {
            verify_damage_parity: context.verify_damage_parity(),
            ..RendererRuntimeConfig::default()
        };
        Self::from_shared_gpu_context_with_config(context, width, height, limits, runtime_config)
    }

    /// Creates a GPU-backed `AdaptiveRenderer` sharing an existing [`GpuContext`] while
    /// preserving the caller's injected [`RendererRuntimeConfig`].
    #[cfg(feature = "gpu")]
    pub fn from_shared_gpu_context_with_config(
        context: Arc<GpuContext>,
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
        mut runtime_config: RendererRuntimeConfig,
    ) -> Self {
        runtime_config.verify_damage_parity |= context.verify_damage_parity();
        let backend: Box<dyn RendererBackend> = Box::new(WgpuRenderer::from_context(
            context,
            wgpu::TextureFormat::Rgba8Unorm,
            width,
            height,
            limits,
        ));
        Self {
            backend,
            runtime_config,
            #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
            hybrid: None,
        }
    }

    fn new_fallback(
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
        config: RendererRuntimeConfig,
    ) -> Self {
        #[cfg(feature = "cpu-fallback")]
        let backend: Box<dyn RendererBackend> =
            Box::new(TinySkiaRenderer::new(width, height, limits));
        #[cfg(not(feature = "cpu-fallback"))]
        let backend: Box<dyn RendererBackend> = {
            let _ = (width, height, limits);
            Box::new(NoopFallbackRenderer)
        };
        Self {
            backend,
            runtime_config: config,
            #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
            hybrid: None,
        }
    }

    pub fn new(
        width: u32,
        height: u32,
        preference: RenderBackendPreference,
        limits: GpuResourceLimits,
    ) -> Self {
        let config = RendererRuntimeConfig {
            backend_preference: preference,
            ..RendererRuntimeConfig::default()
        };
        Self::new_with_config(width, height, config, limits)
    }

    /// Creates an `AdaptiveRenderer` from `config`, falling back to `TinySkiaRenderer` on probe failure.
    pub fn new_with_config(
        width: u32,
        height: u32,
        config: RendererRuntimeConfig,
        limits: GpuResourceLimits,
    ) -> Self {
        Self::try_new_with_config(width, height, config, limits)
            .unwrap_or_else(|_| Self::new_fallback(width, height, limits, config))
    }

    /// Returns the injected [`RendererRuntimeConfig`] associated with this renderer.
    #[must_use]
    pub const fn runtime_config(&self) -> RendererRuntimeConfig {
        self.runtime_config
    }

    pub fn backend_kind(&self) -> ActiveBackendKind {
        self.backend.backend_kind()
    }

    /// Returns the shared `Arc<GpuContext>` if already initialized (pure non-blocking lookup).
    #[cfg(feature = "gpu")]
    pub fn gpu_context(&self) -> Option<Arc<GpuContext>> {
        let ctx = self.backend.gpu_context();
        #[cfg(feature = "cpu-fallback")]
        {
            ctx.or_else(|| {
                self.hybrid
                    .as_ref()
                    .and_then(hybrid::HybridController::ready_gpu)
            })
        }
        #[cfg(not(feature = "cpu-fallback"))]
        {
            ctx
        }
    }

    /// Ensures `wgpu` is initialized and immediately promotes this renderer if currently in Hybrid CPU mode.
    #[cfg(feature = "gpu")]
    pub fn ensure_gpu_context(&mut self) -> Option<Arc<GpuContext>> {
        if let Some(ctx) = self.backend.gpu_context() {
            return Some(ctx);
        }
        #[cfg(feature = "cpu-fallback")]
        {
            let h = self.hybrid.as_mut()?;
            let ctx = h.ensure_gpu_sync()?;
            h.mark_upgraded();
            let (w, ht, limits) = (h.width, h.height, h.limits);
            self.promote_backend(ctx.clone(), w, ht, limits);
            Some(ctx)
        }
        #[cfg(not(feature = "cpu-fallback"))]
        {
            None
        }
    }

    /// Promotes Hybrid CPU mode to `WgpuRenderer` once a background or on-demand GPU context is ready.
    #[cfg(feature = "gpu")]
    pub fn poll_gpu_upgrade(&mut self) -> bool {
        #[cfg(feature = "cpu-fallback")]
        {
            if self.backend.backend_kind() == ActiveBackendKind::Wgpu {
                return false;
            }
            let Some(h) = self.hybrid.as_mut() else {
                return false;
            };
            let Some(ctx) = h.poll_ready_gpu_upgrade() else {
                return false;
            };
            let (w, ht, limits) = (h.width, h.height, h.limits);
            self.promote_backend(ctx, w, ht, limits);
            true
        }
        #[cfg(not(feature = "cpu-fallback"))]
        {
            false
        }
    }

    #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
    fn promote_backend(
        &mut self,
        ctx: Arc<GpuContext>,
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
    ) {
        self.backend = Box::new(WgpuRenderer::from_context(
            ctx,
            wgpu::TextureFormat::Rgba8Unorm,
            width,
            height,
            limits,
        ));
    }

    /// Returns `true` if the active backend currently holds an allocated offscreen target.
    pub fn has_offscreen_target(&self) -> bool {
        self.backend.has_offscreen_target()
    }

    pub fn render_scene(&mut self, scene: &PaintScene) -> FrameRenderStats {
        #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
        let t0 = {
            self.pre_render_hybrid_sync(scene);
            std::time::Instant::now()
        };
        let stats = self.backend.render_scene(scene);
        #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
        self.post_render_hybrid_record(scene, t0.elapsed().as_micros());
        stats
    }

    /// Incrementally renders `scene` limited to `dirty` rectangles and `scroll_shifts`.
    pub fn render_scene_damaged(
        &mut self,
        scene: &PaintScene,
        dirty: &[krui_ui_types::DamageRect],
        scroll_shifts: &[krui_scene::ScrollShiftHint],
    ) -> FrameRenderStats {
        #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
        let t0 = {
            self.pre_render_hybrid_sync(scene);
            std::time::Instant::now()
        };
        let stats = self
            .backend
            .render_scene_damaged(scene, dirty, scroll_shifts);
        #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
        self.post_render_hybrid_record(scene, t0.elapsed().as_micros());
        stats
    }

    /// Evaluates closed-form compositor animations at `now` without mutating `scene` (I2, I12).
    pub fn compose_scene_with_anims(
        &mut self,
        scene: &PaintScene,
        layers: &krui_scene::LayerPropsTable,
        anims: &krui_scene::CompositorAnimBatch,
        now: krui_ui_types::Timestamp,
    ) -> crate::ComposeOutcome {
        #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
        let t0 = {
            self.pre_render_hybrid_sync(scene);
            std::time::Instant::now()
        };
        let out = self
            .backend
            .compose_scene_with_anims(scene, layers, anims, now);
        #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
        self.post_render_hybrid_record(scene, t0.elapsed().as_micros());
        out
    }

    /// Evaluates compositor animations at `input.now`, rendering full viewport while active
    /// and incremental damaged rects once settled so settled layers never snap back.
    pub fn compose_scene_with_anims_damaged(
        &mut self,
        input: crate::CompositorSceneInput<'_>,
        dirty: &[krui_ui_types::DamageRect],
        scroll_shifts: &[krui_scene::ScrollShiftHint],
    ) -> crate::ComposeOutcome {
        #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
        let t0 = {
            self.pre_render_hybrid_sync(input.scene);
            std::time::Instant::now()
        };
        let out = self
            .backend
            .compose_scene_with_anims_damaged(input, dirty, scroll_shifts);
        #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
        self.post_render_hybrid_record(input.scene, t0.elapsed().as_micros());
        out
    }

    /// Records an externally timed CPU rasterization/present frame so windowed Hybrid presenters
    /// can trigger GPU escalation and promote `AdaptiveRenderer` cleanly.
    pub fn observe_external_cpu_frame(&mut self, scene: &PaintScene, elapsed_us: u128) {
        #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
        if self.backend.backend_kind() == ActiveBackendKind::TinySkiaCpuFallback {
            self.pre_render_hybrid_sync(scene);
            self.post_render_hybrid_record(scene, elapsed_us);
        }
        #[cfg(not(all(feature = "gpu", feature = "cpu-fallback")))]
        let _ = (scene, elapsed_us);
    }

    #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
    fn pre_render_hybrid_sync(&mut self, scene: &PaintScene) {
        let scale = crate::radii::sanitize_scale(scene.scale_factor);
        if let Some(h) = self.hybrid.as_mut() {
            h.width = ((scene.width as f32 * scale).round() as u32).max(1);
            h.height = ((scene.height as f32 * scale).round() as u32).max(1);
        }
        let _ = self.poll_gpu_upgrade();
    }

    #[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
    fn post_render_hybrid_record(&mut self, scene: &PaintScene, elapsed_us: u128) {
        if self.backend.backend_kind() == ActiveBackendKind::TinySkiaCpuFallback
            && let Some(h) = self.hybrid.as_mut()
        {
            if hybrid::HybridController::scene_requires_gpu(scene) {
                h.trigger_async_probe();
            } else {
                h.record_cpu_raster_time(elapsed_us);
            }
        }
    }

    /// Returns `true` if the active backend left deferred glyphs pending rasterization (I1).
    #[must_use]
    pub fn pending_glyphs(&self) -> bool {
        self.backend.pending_glyphs()
    }

    /// Returns damage coverage metadata for the most recent render pass (I1).
    #[must_use]
    pub fn last_damage_summary(&self) -> crate::LastDamageSummary {
        self.backend.last_damage_summary()
    }

    /// Waits for all submitted GPU work on the active backend to complete.
    pub fn finish_gpu_work(&mut self) {
        self.backend.finish_gpu_work();
    }

    /// Returns the physical `(width, height)` dimensions of the latest rendered framebuffer.
    pub fn framebuffer_dimensions(&self) -> Option<(u32, u32)> {
        self.backend.framebuffer_dimensions()
    }

    pub fn framebuffer_rgba(&mut self) -> Option<&[u8]> {
        self.backend.framebuffer_rgba()
    }

    /// Saves the latest rendered framebuffer as a straight-alpha PNG file.
    pub fn save_framebuffer_png(
        &mut self,
        path: impl AsRef<std::path::Path>,
    ) -> Result<(), String> {
        let (width, height) = self
            .framebuffer_dimensions()
            .ok_or_else(|| "no rendered framebuffer dimensions available".to_string())?;
        let rgba = self
            .framebuffer_rgba()
            .ok_or_else(|| "no rendered framebuffer pixels available".to_string())?;
        crate::png_export::save_premultiplied_rgba_png(width, height, rgba, path)
    }
}
