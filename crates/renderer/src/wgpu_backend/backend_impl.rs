//! [`RendererBackend`] implementation and damage backing-size check for [`WgpuRenderer`].

use super::readback::ensure_offscreen_target_ref;
use super::WgpuRenderer;
use crate::gpu_context::GpuContext;
use crate::wgpu_compositor::{
    scene_uses_backdrop_blur, scene_uses_stencil_clip, WgpuFrameResources,
};
use crate::RendererBackend;
use krui_core::{ActiveBackendKind, FrameRenderStats, PaintScene, ScrollShiftHint};
use krui_style::DamageRect;
use std::sync::Arc;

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
        let timeout = self
            .readback_timeout
            .min(super::INTERACTIVE_READBACK_TIMEOUT);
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

pub(super) fn offscreen_size_matches_for_damage(
    target_size: (u32, u32),
    backing_size: (u32, u32),
    vp: (u32, u32),
    exact_size: bool,
) -> bool {
    target_size == vp && (!exact_size || backing_size == vp)
}
