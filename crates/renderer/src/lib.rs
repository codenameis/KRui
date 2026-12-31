//! # `krui-renderer`
//!
//! Dual-backend rendering engine (`wgpu` primary GPU + `tiny-skia` CPU fallback),
//! `lyon`-powered `<canvas>` 2D vector tessellator, GPU glyph texture atlas, bounded GPU resource
//! guards (Section 6), and 3D / VR-AR extensibility trait boundaries (Section 3.5, 3.7, 3.10, 3.11).

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

#[cfg(feature = "gpu")]
mod blur_pass;
#[cfg(feature = "gpu")]
mod canvas_cache;
mod damage_expand;
#[cfg(feature = "gpu")]
mod dual_atlas;
#[cfg(feature = "gpu")]
mod external_viewport;
#[cfg(feature = "gpu")]
mod gpu_context;
#[cfg(feature = "gpu")]
mod gradient_lut_cache;
mod hot_path_counters;
#[cfg(all(feature = "gpu", feature = "cpu-fallback"))]
mod hybrid;
#[cfg(feature = "gpu")]
mod image_cache;
#[cfg(feature = "gpu")]
mod lean_instance;
mod png_export;
#[cfg(feature = "gpu")]
mod presenter;
mod radii;
#[cfg(feature = "gpu")]
mod sdf_instance;
#[cfg(feature = "gpu")]
mod sdf_instance_layers;
#[cfg(feature = "gpu")]
mod tessellate;
#[cfg(feature = "gpu")]
mod tessellate_aa;
#[cfg(feature = "gpu")]
mod tessellate_batch;
#[cfg(feature = "gpu")]
mod tessellate_batch_aa;
#[cfg(feature = "gpu")]
mod tessellate_batch_markers;
#[cfg(feature = "gpu")]
mod tessellate_canvas_grad;
#[cfg(feature = "gpu")]
mod tessellate_primitives;
#[cfg(feature = "gpu")]
mod tessellate_vertex;
#[cfg(feature = "cpu-fallback")]
mod tiny_skia_backend;
#[cfg(feature = "gpu")]
mod wgpu_backend;
#[cfg(feature = "gpu")]
mod wgpu_blur_exec;
#[cfg(feature = "gpu")]
mod wgpu_compositor;
#[cfg(feature = "gpu")]
mod wgpu_compositor_effects;
#[cfg(feature = "gpu")]
mod wgpu_compositor_emit;
#[cfg(feature = "gpu")]
mod wgpu_compositor_exec;
#[cfg(feature = "gpu")]
mod wgpu_compositor_media;
#[cfg(feature = "gpu")]
mod wgpu_damage;
#[cfg(feature = "gpu")]
mod wgpu_damage_exec;
#[cfg(feature = "gpu")]
mod wgpu_frame_resources;
#[cfg(feature = "gpu")]
mod wgpu_pipeline;
#[cfg(feature = "gpu")]
mod wgpu_scroll_shift;

use krui_scene::{ActiveBackendKind, FrameRenderStats, PaintScene};
#[cfg(feature = "gpu")]
use std::sync::Arc;

#[cfg(feature = "gpu")]
pub use canvas_cache::{CanvasMeshCache, CanvasTessellateSpec};
#[cfg(feature = "gpu")]
pub use dual_atlas::{
    AtlasPackError, COLOR_ATLAS_LAYERS, DUAL_ATLAS_SIZE, DualGlyphAtlas, GlyphSlot,
    MASK_ATLAS_LAYERS,
};
#[cfg(feature = "gpu")]
pub use external_viewport::{
    ExternalViewport, ExternalViewportConfig, ExternalViewportTargets, ViewportSyncResult,
};
#[cfg(feature = "gpu")]
pub use gpu_context::GpuContext;
pub use hot_path_counters::{
    RendererHotPathSnapshot, renderer_hot_path_counters, reset_renderer_hot_path_counters,
};
#[cfg(feature = "gpu")]
pub use presenter::{SurfacePresenterConfig, WindowSurfacePresenter, select_present_mode};
#[cfg(feature = "gpu")]
pub use sdf_instance::SdfQuadInstance;
#[cfg(feature = "gpu")]
pub use tessellate::GpuVertex;
#[cfg(feature = "cpu-fallback")]
pub use tiny_skia_backend::{
    DamagedRenderReport, TinySkiaRenderer, convert_packed_rgba8_to_rgb565_le_dithered,
    convert_rgba8_to_rgb565_le_dithered,
};
#[cfg(feature = "gpu")]
pub use wgpu_backend::WgpuRenderer;

pub const ATLAS_SIZE: u32 = 1024;
pub(crate) const MAX_LAYER_POOL_DEPTH: usize = 16;

/// Whether the renderer's pipelines and initial atlas pages need prewarming (I7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SurfaceReadiness {
    #[default]
    Ready,
    NeedsPrewarm,
}

impl SurfaceReadiness {
    #[inline]
    #[must_use]
    pub const fn needs_prewarm(self) -> bool {
        matches!(self, Self::NeedsPrewarm)
    }
}

/// Whether a compositor frame was actually presented to the display surface (I2, I7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresentStatus {
    #[default]
    Presented,
    Deferred,
}

/// Summary of the most recent render pass's damage scope for diagnostics and tests (I1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LastDamageSummary {
    pub did_full_redraw: bool,
    pub rendered_area_px: u64,
}

/// Outcome returned by a compositor frame pass for scheduling and recovery (I1, I2, I7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComposeOutcome {
    pub presented_at: krui_ui_types::Timestamp,
    pub pending_glyphs: bool,
    pub active_anims: bool,
    pub readiness: SurfaceReadiness,
    pub status: PresentStatus,
    pub stats: FrameRenderStats,
}

impl ComposeOutcome {
    #[inline]
    #[must_use]
    pub const fn needs_prewarm(&self) -> bool {
        self.readiness.needs_prewarm()
    }

    #[inline]
    #[must_use]
    pub const fn was_presented(&self) -> bool {
        matches!(self.status, PresentStatus::Presented)
    }

    #[inline]
    #[must_use]
    pub const fn needs_retry(&self) -> bool {
        self.needs_prewarm() || !self.was_presented()
    }
}

pub(crate) fn accumulate_pending_damage(
    acc: &mut Vec<krui_ui_types::DamageRect>,
    rect: krui_ui_types::DamageRect,
) {
    if rect.is_empty() {
        return;
    }
    let union_rect = |a: krui_ui_types::DamageRect, b: krui_ui_types::DamageRect| {
        let x0 = a.x.min(b.x);
        let y0 = a.y.min(b.y);
        let x1 = a.x.saturating_add(a.width).max(b.x.saturating_add(b.width));
        let y1 =
            a.y.saturating_add(a.height)
                .max(b.y.saturating_add(b.height));
        krui_ui_types::DamageRect::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
    };
    let is_full = acc.len() >= 64;
    if let Some(last) = acc.last_mut() {
        let u = union_rect(*last, rect);
        let area_u = u64::from(u.width) * u64::from(u.height);
        let area_sum = u64::from(last.width) * u64::from(last.height)
            + u64::from(rect.width) * u64::from(rect.height);
        if is_full || area_u <= area_sum.saturating_mul(2) {
            *last = u;
            return;
        }
    }
    acc.push(rect);
}

pub(crate) fn merge_pending_damage(
    dirty: &[krui_ui_types::DamageRect],
    pending: &[krui_ui_types::DamageRect],
) -> Option<Vec<krui_ui_types::DamageRect>> {
    if pending.is_empty() {
        return None;
    }
    let mut merged = Vec::with_capacity(dirty.len() + pending.len());
    merged.extend_from_slice(dirty);
    merged.extend_from_slice(pending);
    Some(merged)
}

/// Borrowed frame inputs for compositor animation evaluation without mutating the source scene.
#[derive(Clone, Copy)]
pub struct CompositorSceneInput<'a> {
    pub scene: &'a PaintScene,
    pub layers: &'a krui_scene::LayerPropsTable,
    pub anims: &'a krui_scene::CompositorAnimBatch,
    pub now: krui_ui_types::Timestamp,
}

/// Architectural boundary trait for KRui rendering backends (Section 3.5 & Section 12).
pub trait RendererBackend {
    /// Returns which backend implementation is active.
    fn backend_kind(&self) -> ActiveBackendKind;

    /// Returns the shared `Arc<GpuContext>` when backed by `wgpu`, or `None` on CPU fallback.
    #[cfg(feature = "gpu")]
    fn gpu_context(&self) -> Option<Arc<GpuContext>> {
        None
    }

    /// Returns `true` if this backend currently holds an allocated offscreen render target.
    fn has_offscreen_target(&self) -> bool {
        false
    }

    /// Renders `scene` and returns frame statistics.
    fn render_scene(&mut self, scene: &PaintScene) -> FrameRenderStats;

    /// Incrementally renders damaged rectangles and GPU scroll blits when supported by the backend.
    fn render_scene_damaged(
        &mut self,
        scene: &PaintScene,
        dirty: &[krui_ui_types::DamageRect],
        scroll_shifts: &[krui_scene::ScrollShiftHint],
    ) -> FrameRenderStats {
        let _ = (dirty, scroll_shifts);
        self.render_scene(scene)
    }

    /// Evaluates closed-form compositor animations at `now` and renders without mutating `scene`.
    fn compose_scene_with_anims(
        &mut self,
        scene: &PaintScene,
        layers: &krui_scene::LayerPropsTable,
        anims: &krui_scene::CompositorAnimBatch,
        now: krui_ui_types::Timestamp,
    ) -> ComposeOutcome {
        let _ = (layers, anims);
        let stats = self.render_scene(scene);
        ComposeOutcome {
            presented_at: now,
            pending_glyphs: false,
            active_anims: false,
            readiness: SurfaceReadiness::Ready,
            status: PresentStatus::Presented,
            stats,
        }
    }

    /// Evaluates compositor animations at `input.now`, rendering full viewport while active
    /// and incremental damaged rects once settled so settled layers never snap back.
    fn compose_scene_with_anims_damaged(
        &mut self,
        input: CompositorSceneInput<'_>,
        dirty: &[krui_ui_types::DamageRect],
        scroll_shifts: &[krui_scene::ScrollShiftHint],
    ) -> ComposeOutcome {
        let _ = (dirty, scroll_shifts);
        self.compose_scene_with_anims(input.scene, input.layers, input.anims, input.now)
    }

    /// Returns `true` if the most recent render pass left unrasterized deferred glyphs pending (I1).
    fn pending_glyphs(&self) -> bool {
        false
    }

    /// Returns damage coverage metadata for the most recent render pass (I1).
    fn last_damage_summary(&self) -> LastDamageSummary {
        LastDamageSummary::default()
    }

    /// Waits for all submitted GPU work on this backend to complete (no-op on CPU backends).
    fn finish_gpu_work(&mut self) {}

    /// Returns the physical `(width, height)` dimensions of the latest rendered framebuffer.
    fn framebuffer_dimensions(&self) -> Option<(u32, u32)> {
        None
    }

    /// Returns the latest rendered RGBA8 framebuffer (for window presentation, snapshots, and tests),
    /// or `None` if no frame has been rendered yet or readback is unavailable.
    fn framebuffer_rgba(&mut self) -> Option<&[u8]>;
}

mod adaptive;
pub use adaptive::AdaptiveRenderer;
