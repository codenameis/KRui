//! Primary `wgpu` GPU backend powered by shared `Arc<GpuContext>` and SDF quad instancing.

mod readback;
use readback::{
    DEFAULT_READBACK_TIMEOUT, INTERACTIVE_READBACK_TIMEOUT, compute_readback_layout,
    copy_mapped_staging_to_pixels, ensure_offscreen_target_ref, ensure_readback_staging_buf_ref,
    submit_readback_copy,
};

use crate::RendererBackend;
use crate::gpu_context::GpuContext;
use crate::wgpu_compositor::{scene_uses_backdrop_blur, scene_uses_stencil_clip};
use crate::wgpu_damage::{DamagePlan, plan_damage_render};
use crate::wgpu_damage_exec::{DamagedRenderTarget, composite_scene_damaged};
use crate::wgpu_frame_resources::{RootLoadOp, WgpuFrameResources};
use krui_scene::{
    ActiveBackendKind, FrameRenderStats, GpuResourceLimits, PaintScene, RendererRuntimeConfig,
    ScrollShiftHint,
};
use krui_style::Color;
use krui_ui_types::DamageRect;
use krui_ui_types::ExternalTextureId;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComposeAnimState {
    Idle,
    Active,
}

/// Primary GPU-accelerated renderer powered by `wgpu` (Vulkan/DX12/Metal/GLES/WebGPU).
pub struct WgpuRenderer {
    context: Arc<GpuContext>,
    resources: Option<WgpuFrameResources>,
    target_format: wgpu::TextureFormat,
    offscreen_target: Option<(wgpu::Texture, wgpu::TextureView)>,
    offscreen_backing_size: (u32, u32),
    target_size: (u32, u32),
    limits: GpuResourceLimits,
    has_rendered: bool,
    last_composed_clear: Option<Color>,
    readback_dirty: bool,
    readback_pixels: Vec<u8>,
    readback_staging_buf: Option<(wgpu::Buffer, u64)>,
    readback_staging_allocations: usize,
    readback_timeout: std::time::Duration,
    readiness: crate::SurfaceReadiness,
    anim_state: ComposeAnimState,
    composed_scene: Option<PaintScene>,
    last_damage_summary: crate::LastDamageSummary,
}

impl WgpuRenderer {
    /// Probes the system for a `wgpu` adapter and creates a GPU renderer with default [`RendererRuntimeConfig`].
    pub fn try_new(width: u32, height: u32, limits: GpuResourceLimits) -> Option<Self> {
        Self::try_new_with_config(width, height, limits, RendererRuntimeConfig::default())
    }

    /// Probes the system for a `wgpu` adapter using an explicit injected [`RendererRuntimeConfig`].
    pub fn try_new_with_config(
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
        config: RendererRuntimeConfig,
    ) -> Option<Self> {
        let ctx = GpuContext::try_new_with_config(config)?;
        Some(Self::from_context(
            ctx,
            wgpu::TextureFormat::Rgba8Unorm,
            width,
            height,
            limits,
        ))
    }

    /// Probes the system for a `wgpu` adapter with an explicit [`wgpu::PowerPreference`].
    pub fn try_new_with_power_preference(
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
        power_preference: wgpu::PowerPreference,
    ) -> Option<Self> {
        let ctx = GpuContext::try_new_with_power_preference(power_preference)?;
        Some(Self::from_context(
            ctx,
            wgpu::TextureFormat::Rgba8Unorm,
            width,
            height,
            limits,
        ))
    }

    /// Constructs a `WgpuRenderer` sharing an existing `Arc<GpuContext>`.
    pub fn from_context(
        context: Arc<GpuContext>,
        target_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
    ) -> Self {
        let limits = limits.normalized();
        let max_dim = limits
            .max_viewport_dimension
            .max(1)
            .min(context.device().limits().max_texture_dimension_2d.max(1));
        let vw = width.clamp(1, max_dim);
        let vh = height.clamp(1, max_dim);
        Self {
            context,
            resources: None,
            target_format,
            offscreen_target: None,
            offscreen_backing_size: (0, 0),
            target_size: (vw, vh),
            limits,
            has_rendered: false,
            last_composed_clear: None,
            readback_dirty: true,
            readback_pixels: Vec::new(),
            readback_staging_buf: None,
            readback_staging_allocations: 0,
            readback_timeout: DEFAULT_READBACK_TIMEOUT,
            readiness: crate::SurfaceReadiness::Ready,
            anim_state: ComposeAnimState::Idle,
            composed_scene: None,
            last_damage_summary: crate::LastDamageSummary::default(),
        }
    }

    /// Constructs a `WgpuRenderer` directly from an external host's `wgpu::Device` and `wgpu::Queue`.
    pub fn from_device(
        device: wgpu::Device,
        queue: wgpu::Queue,
        target_format: wgpu::TextureFormat,
    ) -> Self {
        Self::from_device_with_size(
            device,
            queue,
            target_format,
            800,
            600,
            GpuResourceLimits::default(),
        )
    }

    /// Constructs a `WgpuRenderer` from an external `wgpu::Device` with explicit initial dimensions.
    pub fn from_device_with_size(
        device: wgpu::Device,
        queue: wgpu::Queue,
        target_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        limits: GpuResourceLimits,
    ) -> Self {
        let ctx = GpuContext::from_device(device, queue);
        Self::from_context(ctx, target_format, width, height, limits)
    }

    /// Returns the shared `Arc<GpuContext>` backing this renderer.
    pub fn shared_context(&self) -> &Arc<GpuContext> {
        &self.context
    }

    /// Returns a reference to the underlying `wgpu::Device`.
    pub fn device(&self) -> &wgpu::Device {
        self.context.device()
    }

    /// Returns a reference to the underlying `wgpu::Queue`.
    pub fn queue(&self) -> &wgpu::Queue {
        self.context.queue()
    }

    /// Returns the configured external target `wgpu::TextureFormat`.
    pub fn target_format(&self) -> wgpu::TextureFormat {
        self.target_format
    }

    /// Returns the physical target size `(width, height)` in pixels.
    pub fn target_size(&self) -> (u32, u32) {
        self.target_size
    }

    /// Registers an external host `wgpu::TextureView` for [`ExternalTextureId`] slots.
    pub fn register_external_texture(&self, id: ExternalTextureId, view: &wgpu::TextureView) {
        self.context.register_external_texture(id, view);
    }

    /// Removes a previously registered [`ExternalTextureId`] binding.
    pub fn unregister_external_texture(&self, id: ExternalTextureId) {
        self.context.unregister_external_texture(id);
    }

    /// Returns `(cache_hits, cache_misses)` for the `<canvas>` LRU mesh cache.
    pub fn canvas_cache_stats(&self) -> (u64, u64) {
        self.resources
            .as_ref()
            .map_or((0, 0), |res| res.canvas_cache.stats())
    }

    /// Returns the number of GPU staging buffer allocations performed for readback.
    pub fn readback_staging_allocations(&self) -> usize {
        self.readback_staging_allocations
    }

    /// Returns `true` when the lazy CPU-readback offscreen target texture has been allocated.
    pub fn has_offscreen_target(&self) -> bool {
        self.offscreen_target.is_some()
    }

    /// Renders `scene` directly into an external host's `wgpu::TextureView` (clearing with `scene.clear_color`).
    pub fn render_to_view(
        &mut self,
        scene: &PaintScene,
        view: &wgpu::TextureView,
        size: (u32, u32),
        scale_factor: f32,
    ) -> FrameRenderStats {
        self.render_to_view_internal(scene, view, size, scale_factor, true)
    }

    /// Renders `scene` as a HUD overlay on top of an external host's `wgpu::TextureView`
    /// (`wgpu::LoadOp::Load`), preserving existing 3D engine or video pixels underneath.
    pub fn render_overlay_to_view(
        &mut self,
        scene: &PaintScene,
        view: &wgpu::TextureView,
        size: (u32, u32),
        scale_factor: f32,
    ) -> FrameRenderStats {
        self.render_to_view_internal(scene, view, size, scale_factor, false)
    }

    fn effective_max_dim(&self) -> u32 {
        self.limits.max_viewport_dimension.max(1).min(
            self.context
                .device()
                .limits()
                .max_texture_dimension_2d
                .max(1),
        )
    }

    fn render_to_view_internal(
        &mut self,
        scene: &PaintScene,
        view: &wgpu::TextureView,
        size: (u32, u32),
        scale_factor: f32,
        clear_root: bool,
    ) -> FrameRenderStats {
        let max_dim = self.effective_max_dim();
        let vw = size.0.clamp(1, max_dim);
        let vh = size.1.clamp(1, max_dim);
        let surface_scale = crate::radii::sanitize_scale(scale_factor);
        let res = self.resources.get_or_insert_with(|| {
            WgpuFrameResources::new(self.context.device(), &self.context.frame_bgl)
        });
        let stats = res.composite_scene_with_load(
            &self.context,
            scene,
            crate::wgpu_compositor::CompositeTarget {
                out_view: view,
                out_format: self.target_format,
                out_is_sampleable: false,
                vp_size: (vw, vh),
                surface_scale,
                limits: self.limits,
            },
            if clear_root {
                RootLoadOp::Clear
            } else {
                RootLoadOp::Preserve
            },
        );
        crate::gpu_context::poll_device_maintenance(self.context.device());
        stats
    }

    /// Configures the synchronous GPU readback poll timeout.
    pub fn set_readback_timeout(&mut self, timeout: std::time::Duration) {
        self.readback_timeout = timeout;
    }

    /// Reads the GPU color target back into CPU RGBA8 memory using `self.readback_timeout`.
    pub fn try_readback_framebuffer(&mut self) -> Result<&[u8], String> {
        self.try_readback_framebuffer_with_timeout(self.readback_timeout)
    }

    /// Reads the GPU color target back into CPU RGBA8 memory with an explicit poll `timeout`.
    pub fn try_readback_framebuffer_with_timeout(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<&[u8], String> {
        if !self.has_rendered {
            return Err("No frame has been rendered yet".to_string());
        }
        if !self.readback_dirty {
            return Ok(&self.readback_pixels);
        }
        let (vw, vh) = self.target_size;
        let layout = compute_readback_layout(vw, vh)?;
        let (bytes_per_row, required_bytes) = (layout.bytes_per_row, layout.required_bytes);
        self.readback_pixels.resize(layout.pixel_bytes, 0);
        let readback_buf = ensure_readback_staging_buf_ref(
            &mut self.readback_staging_buf,
            &mut self.readback_staging_allocations,
            self.context.device(),
            required_bytes,
        );
        submit_readback_copy(
            &self.context,
            self.offscreen_target.as_ref().map(|(tex, _)| tex),
            readback_buf,
            (vw, vh, bytes_per_row),
        );
        if let Err(msg) = copy_mapped_staging_to_pixels(
            &self.context,
            &mut self.readback_pixels,
            readback_buf,
            (vw, vh, bytes_per_row, required_bytes),
            timeout,
        ) {
            self.readback_dirty = true;
            if let Some((buf, _)) = self.readback_staging_buf.take() {
                buf.destroy();
            }
            return Err(msg);
        }
        self.readback_dirty = false;
        Ok(&self.readback_pixels)
    }

    /// Reads the GPU color target back into CPU RGBA8 memory and returns the pixel slice.
    pub fn readback_framebuffer(&mut self) -> Option<&[u8]> {
        self.try_readback_framebuffer().ok()
    }

    /// Renders `scene` via `wgpu`, reads back the attachment, and saves it as a PNG file.
    pub fn render_and_save_png(
        &mut self,
        scene: &PaintScene,
        path: impl AsRef<std::path::Path>,
    ) -> Result<(), String> {
        if scene.width == 0 || scene.height == 0 {
            return Err("Cannot render empty PaintScene (width or height is 0)".to_string());
        }
        if !scene.scale_factor.is_finite() || scene.scale_factor <= 0.0 {
            return Err(format!(
                "Invalid PaintScene scale_factor: {}",
                scene.scale_factor
            ));
        }
        let _stats = self.render_scene(scene);
        if !self.has_rendered || self.offscreen_target.is_none() {
            return Err("wgpu render_scene produced no offscreen target".to_string());
        }
        let (vw, vh) = self.target_size;
        if vw == 0 || vh == 0 {
            return Err(format!("Rendered target has zero dimension: ({vw}, {vh})"));
        }
        let rgba = self.try_readback_framebuffer()?;
        crate::png_export::save_premultiplied_rgba_png(vw, vh, rgba, path)
    }

    /// Prewarms all shader pipelines, blur pipelines/targets, and initial atlas pages ahead of the hot path (H3, H4, I7).
    pub fn prewarm(&mut self) {
        self.context.prewarm(self.target_format);
        let res = self.resources.get_or_insert_with(|| {
            WgpuFrameResources::new(self.context.device(), &self.context.frame_bgl)
        });
        if !self.context.memory_budget().is_low_memory {
            let vp = (self.target_size.0.max(1), self.target_size.1.max(1));
            let _ = res.blur_targets.ensure(
                self.context.device(),
                self.context.blur(),
                &self.context.aux_bgl,
                vp,
                16,
            );
        }
        self.last_composed_clear = None;
        self.readiness = crate::SurfaceReadiness::Ready;
    }

    /// Returns `true` when device/surface loss requires re-running [`Self::prewarm`] before composing (I7).
    #[must_use]
    pub const fn needs_prewarm(&self) -> bool {
        self.readiness.needs_prewarm()
    }

    /// Configures the per-frame deferred glyph rasterization budget (I1).
    pub fn set_glyph_raster_budget(&mut self, budget: u32) {
        let res = self.resources.get_or_insert_with(|| {
            WgpuFrameResources::new(self.context.device(), &self.context.frame_bgl)
        });
        res.glyph_raster_budget = budget;
    }

    /// Returns the active per-frame deferred glyph rasterization budget.
    #[must_use]
    pub fn glyph_raster_budget(&self) -> u32 {
        self.resources
            .as_ref()
            .map_or(krui_scene::DEFAULT_GLYPH_RASTER_BUDGET, |r| {
                r.glyph_raster_budget
            })
    }

    /// Returns `true` if the most recent compose pass left unrasterized glyphs pending (I1).
    #[must_use]
    pub fn pending_glyphs(&self) -> bool {
        self.resources.as_ref().is_some_and(|r| r.pending_glyphs)
    }

    /// Evaluates closed-form compositor animations at `now` and renders without mutating `scene` (I2, I12).
    pub fn compose_scene_with_anims(
        &mut self,
        scene: &PaintScene,
        layers: &krui_scene::LayerPropsTable,
        anims: &krui_scene::CompositorAnimBatch,
        now: krui_ui_types::Timestamp,
    ) -> crate::ComposeOutcome {
        self.compose_scene_internal(
            crate::CompositorSceneInput {
                scene,
                layers,
                anims,
                now,
            },
            None,
        )
    }

    /// Evaluates compositor animations at `input.now`, rendering full viewport while active
    /// and incremental damaged rects once settled so settled layers never snap back.
    pub fn compose_scene_with_anims_damaged(
        &mut self,
        input: crate::CompositorSceneInput<'_>,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> crate::ComposeOutcome {
        self.compose_scene_internal(input, Some((dirty, scroll_shifts)))
    }

    fn compose_scene_internal(
        &mut self,
        input: crate::CompositorSceneInput<'_>,
        partial: Option<(&[DamageRect], &[ScrollShiftHint])>,
    ) -> crate::ComposeOutcome {
        let had_active = self.anim_state == ComposeAnimState::Active;
        let (active_anims, stats) =
            if input.anims.is_empty() || input.scene.prim_layer_ids.is_empty() {
                let stats = match partial {
                    Some((dirty, shifts)) if !had_active => {
                        RendererBackend::render_scene_damaged(self, input.scene, dirty, shifts)
                    }
                    _ => RendererBackend::render_scene(self, input.scene),
                };
                (false, stats)
            } else {
                let mut scratch = self.composed_scene.take().unwrap_or_else(|| {
                    PaintScene::new(
                        input.scene.width,
                        input.scene.height,
                        input.scene.clear_color,
                    )
                });
                let active = krui_scene::apply_compositor_anims_to_scene(
                    input.scene,
                    &mut scratch,
                    input.layers,
                    input.anims,
                    input.now,
                );
                let stats = match partial {
                    Some((dirty, shifts)) if !active && !had_active => {
                        RendererBackend::render_scene_damaged(self, &scratch, dirty, shifts)
                    }
                    _ => RendererBackend::render_scene(self, &scratch),
                };
                self.composed_scene = Some(scratch);
                (active, stats)
            };
        self.anim_state = if active_anims {
            ComposeAnimState::Active
        } else {
            ComposeAnimState::Idle
        };
        crate::ComposeOutcome {
            presented_at: input.now,
            pending_glyphs: self.pending_glyphs(),
            active_anims,
            readiness: self.readiness,
            status: crate::PresentStatus::Presented,
            stats,
        }
    }

    /// Returns the number of `queue.submit()` calls executed during the most recent rendered frame.
    #[must_use]
    pub fn last_frame_submit_count(&self) -> u32 {
        self.resources
            .as_ref()
            .map_or(0, |r| r.last_frame_submit_count)
    }

    /// Incrementally renders `dirty` rectangles and `scroll_shifts` onto the persistent
    /// offscreen target, falling back cleanly to full repaint when invalid or `>= 65%` covered.
    pub fn render_scene_damaged(
        &mut self,
        scene: &PaintScene,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> FrameRenderStats {
        let max_dim = self.effective_max_dim();
        let scale = crate::radii::sanitize_scale(scene.scale_factor);
        let vw = ((scene.width as f32 * scale).round() as u32).clamp(1, max_dim);
        let vh = ((scene.height as f32 * scale).round() as u32).clamp(1, max_dim);
        let exact_size = scene_uses_backdrop_blur(&scene.primitives)
            || scene_uses_stencil_clip(&scene.primitives);
        let size_matches = self.offscreen_target.is_some()
            && offscreen_size_matches_for_damage(
                self.target_size,
                self.offscreen_backing_size,
                (vw, vh),
                exact_size,
            );
        if self.anim_state == ComposeAnimState::Active
            || (self.pending_glyphs() && !scroll_shifts.is_empty())
        {
            return RendererBackend::render_scene(self, scene);
        }
        let merged_dirty = self
            .resources
            .as_ref()
            .and_then(|r| crate::merge_pending_damage(dirty, &r.pending_glyph_damage));
        let eff_dirty = merged_dirty.as_deref().unwrap_or(dirty);
        let plan = plan_damage_render(
            scene,
            eff_dirty,
            scroll_shifts,
            (vw, vh, self.limits.max_draw_commands_per_frame),
            scale,
            size_matches.then_some(self.last_composed_clear).flatten(),
        );
        match plan {
            DamagePlan::NoOp => {
                if self.pending_glyphs() {
                    return RendererBackend::render_scene(self, scene);
                }
                if let Some(res) = self.resources.as_mut() {
                    res.last_frame_submit_count = 0;
                }
                self.last_damage_summary = crate::LastDamageSummary::default();
                FrameRenderStats {
                    backend_kind: ActiveBackendKind::Wgpu,
                    draw_primitives_submitted: 0,
                    draw_primitives_clamped: 0,
                    vertices_generated: 0,
                    indices_generated: 0,
                }
            }
            DamagePlan::FullRepaint => RendererBackend::render_scene(self, scene),
            DamagePlan::Partial { rects, shifts } => {
                let (tex, view) = ensure_offscreen_target_ref(
                    &mut self.offscreen_target,
                    &mut self.offscreen_backing_size,
                    (
                        &mut self.target_size,
                        &mut self.last_composed_clear,
                        &mut self.readback_dirty,
                    ),
                    &mut self.resources,
                    (&self.context, vw, vh, max_dim, exact_size),
                );
                let res = self.resources.get_or_insert_with(|| {
                    WgpuFrameResources::new(self.context.device(), &self.context.frame_bgl)
                });
                let stats = composite_scene_damaged(
                    res,
                    &self.context,
                    scene,
                    DamagedRenderTarget {
                        texture: tex,
                        view,
                        view_cache_key: None,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        vp_size: (vw, vh),
                        surface_scale: scale,
                    },
                    (&rects, &shifts),
                    self.limits,
                );
                crate::gpu_context::poll_device_maintenance(self.context.device());
                self.has_rendered = true;
                self.last_composed_clear = Some(scene.clear_color);
                self.readback_dirty = true;
                self.last_damage_summary = crate::LastDamageSummary {
                    did_full_redraw: false,
                    rendered_area_px: rects.iter().map(|r| r.clamp_to(vw, vh).area()).sum(),
                };
                if self.context.verify_damage_parity() {
                    let ctx = self.context.clone();
                    let limits = self.limits;
                    if let Some(px) = self.readback_framebuffer().map(<[u8]>::to_vec) {
                        verify_offscreen_parity_if_enabled(&ctx, scene, &px, limits);
                    }
                }
                stats
            }
        }
    }
}

impl Drop for WgpuRenderer {
    fn drop(&mut self) {
        if let Some((tex, view)) = self.offscreen_target.take() {
            drop(view);
            tex.destroy();
        }
        if let Some((buf, _)) = self.readback_staging_buf.take() {
            buf.destroy();
        }
    }
}

impl RendererBackend for WgpuRenderer {
    fn backend_kind(&self) -> ActiveBackendKind {
        ActiveBackendKind::Wgpu
    }

    fn gpu_context(&self) -> Option<Arc<GpuContext>> {
        Some(self.context.clone())
    }

    fn has_offscreen_target(&self) -> bool {
        self.offscreen_target.is_some()
    }

    fn compose_scene_with_anims(
        &mut self,
        scene: &PaintScene,
        layers: &krui_scene::LayerPropsTable,
        anims: &krui_scene::CompositorAnimBatch,
        now: krui_ui_types::Timestamp,
    ) -> crate::ComposeOutcome {
        Self::compose_scene_with_anims(self, scene, layers, anims, now)
    }

    fn compose_scene_with_anims_damaged(
        &mut self,
        input: crate::CompositorSceneInput<'_>,
        dirty: &[krui_ui_types::DamageRect],
        scroll_shifts: &[krui_scene::ScrollShiftHint],
    ) -> crate::ComposeOutcome {
        Self::compose_scene_with_anims_damaged(self, input, dirty, scroll_shifts)
    }

    fn render_scene(&mut self, scene: &PaintScene) -> FrameRenderStats {
        self.anim_state = ComposeAnimState::Idle;
        let max_dim = self.effective_max_dim();
        let scale = crate::radii::sanitize_scale(scene.scale_factor);
        let vw = ((scene.width as f32 * scale).round() as u32).clamp(1, max_dim);
        let vh = ((scene.height as f32 * scale).round() as u32).clamp(1, max_dim);
        let exact_size = scene_uses_backdrop_blur(&scene.primitives)
            || scene_uses_stencil_clip(&scene.primitives);
        let (_, target_view) = ensure_offscreen_target_ref(
            &mut self.offscreen_target,
            &mut self.offscreen_backing_size,
            (
                &mut self.target_size,
                &mut self.last_composed_clear,
                &mut self.readback_dirty,
            ),
            &mut self.resources,
            (&self.context, vw, vh, max_dim, exact_size),
        );
        let res = self.resources.get_or_insert_with(|| {
            WgpuFrameResources::new(self.context.device(), &self.context.frame_bgl)
        });
        let stats = res.composite_scene(
            &self.context,
            scene,
            crate::wgpu_compositor::CompositeTarget {
                out_view: target_view,
                out_format: wgpu::TextureFormat::Rgba8Unorm,
                out_is_sampleable: true,
                vp_size: (vw, vh),
                surface_scale: scale,
                limits: self.limits,
            },
        );
        crate::gpu_context::poll_device_maintenance(self.context.device());
        self.has_rendered = true;
        self.last_composed_clear = Some(scene.clear_color);
        self.readback_dirty = true;
        self.last_damage_summary = crate::LastDamageSummary {
            did_full_redraw: true,
            rendered_area_px: u64::from(vw) * u64::from(vh),
        };
        stats
    }

    fn render_scene_damaged(
        &mut self,
        scene: &PaintScene,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> FrameRenderStats {
        WgpuRenderer::render_scene_damaged(self, scene, dirty, scroll_shifts)
    }

    fn pending_glyphs(&self) -> bool {
        WgpuRenderer::pending_glyphs(self)
    }

    fn last_damage_summary(&self) -> crate::LastDamageSummary {
        self.last_damage_summary
    }

    fn framebuffer_dimensions(&self) -> Option<(u32, u32)> {
        self.has_rendered.then_some(self.target_size)
    }

    fn framebuffer_rgba(&mut self) -> Option<&[u8]> {
        let timeout = self.readback_timeout.min(INTERACTIVE_READBACK_TIMEOUT);
        self.try_readback_framebuffer_with_timeout(timeout).ok()
    }

    fn finish_gpu_work(&mut self) {
        if self
            .context
            .device()
            .poll(wgpu::PollType::wait_indefinitely())
            .is_err()
        {
            // Device lost while flushing GPU queue; subsequent frame acquisition recovers.
        }
    }
}

fn offscreen_size_matches_for_damage(
    target_size: (u32, u32),
    backing_size: (u32, u32),
    vp: (u32, u32),
    exact_size: bool,
) -> bool {
    target_size == vp && (!exact_size || backing_size == vp)
}

/// Checks incremental framebuffer parity against a full render when enabled in `GpuContext` config.
fn verify_offscreen_parity_if_enabled(
    ctx: &Arc<GpuContext>,
    scene: &PaintScene,
    damaged_rgba: &[u8],
    limits: GpuResourceLimits,
) {
    if !ctx.verify_damage_parity() {
        return;
    }
    let mut reference = WgpuRenderer::from_context(
        ctx.clone(),
        wgpu::TextureFormat::Rgba8Unorm,
        scene.width,
        scene.height,
        limits,
    );
    let _ = RendererBackend::render_scene(&mut reference, scene);
    if let Some(ref_rgba) = reference.readback_framebuffer() {
        let max_diff = ref_rgba
            .iter()
            .zip(damaged_rgba.iter())
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        if max_diff > 0 || ref_rgba.len() != damaged_rgba.len() {
            eprintln!(
                "[krui-renderer] verify_damage_parity mismatch: max_diff={max_diff}, len=({}, {})",
                damaged_rgba.len(),
                ref_rgba.len()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::offscreen_size_matches_for_damage;

    #[test]
    fn non_64_viewport_forces_full_repaint_when_exact_backing_required() {
        let f = offscreen_size_matches_for_damage;
        assert!(f((200, 150), (256, 192), (200, 150), false));
        assert!(!f((200, 150), (256, 192), (200, 150), true));
        assert!(f((200, 150), (200, 150), (200, 150), true));
    }
}
