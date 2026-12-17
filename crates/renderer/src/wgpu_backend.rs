//! Primary `wgpu` GPU backend powered by shared `Arc<GpuContext>` and SDF quad instancing.

mod readback;
use readback::{
    copy_mapped_staging_to_pixels, ensure_offscreen_target_ref, ensure_readback_staging_buf_ref,
    submit_readback_copy,
};

use crate::gpu_context::{resolve_gpu_power_preference, GpuContext};
use crate::wgpu_compositor::{
    scene_uses_backdrop_blur, scene_uses_stencil_clip, RootLoadOp, WgpuFrameResources,
};
use crate::wgpu_damage::{plan_damage_render, DamagePlan};
use crate::wgpu_damage_exec::{
    composite_scene_damaged, damage_parity_env_enabled, verify_offscreen_parity_if_enabled,
    DamagedRenderTarget,
};
use crate::RendererBackend;
use krui_core::{
    ActiveBackendKind, ExternalTextureId, FrameRenderStats, GpuResourceLimits, PaintScene,
    ScrollShiftHint,
};
use krui_style::{Color, DamageRect};
use std::sync::Arc;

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
}

impl WgpuRenderer {
    /// Probes the system for a `wgpu` adapter and creates a GPU renderer with a new [`GpuContext`].
    pub fn try_new(width: u32, height: u32, limits: GpuResourceLimits) -> Option<Self> {
        Self::try_new_with_power_preference(
            width,
            height,
            limits,
            resolve_gpu_power_preference(wgpu::PowerPreference::HighPerformance),
        )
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
        let vw = width.clamp(1, limits.max_viewport_dimension);
        let vh = height.clamp(1, limits.max_viewport_dimension);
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

    fn render_to_view_internal(
        &mut self,
        scene: &PaintScene,
        view: &wgpu::TextureView,
        size: (u32, u32),
        scale_factor: f32,
        clear_root: bool,
    ) -> FrameRenderStats {
        let max_dim = self.limits.max_viewport_dimension.max(1);
        let vw = size.0.clamp(1, max_dim);
        let vh = size.1.clamp(1, max_dim);
        let surface_scale = scale_factor.clamp(1.0, 4.0);
        let res = self
            .resources
            .get_or_insert_with(|| WgpuFrameResources::new(self.context.device()));
        let stats = res.composite_scene_with_load(
            &self.context,
            scene,
            view,
            self.target_format,
            false,
            if clear_root {
                RootLoadOp::Clear
            } else {
                RootLoadOp::Preserve
            },
            (vw, vh),
            surface_scale,
            self.limits,
        );
        let _ = self.context.device().poll(wgpu::PollType::Poll);
        stats
    }

    /// Reads the GPU color target back into CPU RGBA8 memory and returns the pixel slice.
    pub fn readback_framebuffer(&mut self) -> Option<&[u8]> {
        if !self.has_rendered {
            return None;
        }
        if !self.readback_dirty {
            return Some(&self.readback_pixels);
        }
        let (vw, vh) = self.target_size;
        self.readback_pixels.resize((vw * vh * 4) as usize, 0);
        let bytes_per_row = (vw * 4 + 255) & !255;
        let required_bytes = (bytes_per_row * vh) as u64;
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
        copy_mapped_staging_to_pixels(
            &self.context,
            &mut self.readback_pixels,
            readback_buf,
            (vw, vh, bytes_per_row, required_bytes),
        );
        self.readback_dirty = false;
        Some(&self.readback_pixels)
    }

    /// Renders `scene` via `wgpu`, reads back the attachment, and saves it as a PNG file.
    pub fn render_and_save_png(
        &mut self,
        scene: &PaintScene,
        path: impl AsRef<std::path::Path>,
    ) -> Result<(), String> {
        let _ = self.render_scene(scene);
        let (vw, vh) = self.target_size;
        let rgba = self
            .readback_framebuffer()
            .ok_or("No rendered framebuffer available")?;
        crate::tiny_skia_backend::save_premultiplied_rgba_png(vw, vh, rgba, path)
    }

    /// Incrementally renders `dirty` rectangles and `scroll_shifts` onto the persistent
    /// offscreen target, falling back cleanly to full repaint when invalid or `>= 65%` covered.
    pub fn render_scene_damaged(
        &mut self,
        scene: &PaintScene,
        dirty: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> FrameRenderStats {
        let max_dim = self.limits.max_viewport_dimension.max(1);
        let scale = scene.scale_factor.clamp(1.0, 4.0);
        let vw = ((scene.width as f32 * scale).round() as u32).clamp(1, max_dim);
        let vh = ((scene.height as f32 * scale).round() as u32).clamp(1, max_dim);
        let size_matches = self.offscreen_target.is_some() && self.target_size == (vw, vh);
        let plan = plan_damage_render(
            scene,
            dirty,
            scroll_shifts,
            (vw, vh),
            scale,
            size_matches.then_some(self.last_composed_clear).flatten(),
        );
        match plan {
            DamagePlan::NoOp => FrameRenderStats {
                backend_kind: ActiveBackendKind::Wgpu,
                draw_primitives_submitted: 0,
                draw_primitives_clamped: 0,
                vertices_generated: 0,
                indices_generated: 0,
            },
            DamagePlan::FullRepaint => RendererBackend::render_scene(self, scene),
            DamagePlan::Partial { rects, shifts } => {
                let exact_size = scene_uses_backdrop_blur(&scene.primitives)
                    || scene_uses_stencil_clip(&scene.primitives);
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
                let res = self
                    .resources
                    .get_or_insert_with(|| WgpuFrameResources::new(self.context.device()));
                let stats = composite_scene_damaged(
                    res,
                    &self.context,
                    scene,
                    DamagedRenderTarget {
                        texture: tex,
                        view,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        vp_size: (vw, vh),
                        surface_scale: scale,
                    },
                    (&rects, &shifts),
                    self.limits,
                );
                let _ = self.context.device().poll(wgpu::PollType::Poll);
                self.has_rendered = true;
                self.last_composed_clear = Some(scene.clear_color);
                self.readback_dirty = true;
                if damage_parity_env_enabled() {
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

    fn render_scene(&mut self, scene: &PaintScene) -> FrameRenderStats {
        let max_dim = self.limits.max_viewport_dimension.max(1);
        let scale = scene.scale_factor.clamp(1.0, 4.0);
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
        let res = self
            .resources
            .get_or_insert_with(|| WgpuFrameResources::new(self.context.device()));
        let stats = res.composite_scene(
            &self.context,
            scene,
            target_view,
            wgpu::TextureFormat::Rgba8Unorm,
            true,
            (vw, vh),
            scale,
            self.limits,
        );
        let _ = self.context.device().poll(wgpu::PollType::Poll);
        self.has_rendered = true;
        self.last_composed_clear = Some(scene.clear_color);
        self.readback_dirty = true;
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

    fn framebuffer_dimensions(&self) -> Option<(u32, u32)> {
        self.has_rendered.then_some(self.target_size)
    }

    fn framebuffer_rgba(&mut self) -> Option<&[u8]> {
        self.readback_framebuffer()
    }

    fn finish_gpu_work(&mut self) {
        let _ = self
            .context
            .device()
            .poll(wgpu::PollType::wait_indefinitely());
    }
}
