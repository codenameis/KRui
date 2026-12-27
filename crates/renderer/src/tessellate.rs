//! Lyon 2D vector tessellation for `PaintScene` and `<canvas>` commands.

pub(crate) mod vertex;

use crate::GlyphAtlasPacker;
use krui_core::{GpuResourceLimits, PaintScene};
use krui_layout::LayoutRect;
use lyon_tessellation::{FillTessellator, StrokeTessellator, VertexBuffers};
pub use vertex::GpuVertex;

/// A contiguous index range sharing the same physical scissor rectangle `[x, y, width, height]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuDrawBatch {
    pub index_range: (u32, u32),
    pub scissor: Option<[u32; 4]>,
}

/// Tessellates a `PaintScene` into contiguous `GpuVertex` and `u32` index arrays using `lyon_tessellation`,
/// enforcing `GpuResourceLimits` (Section 3.11 & Section 6).
pub fn tessellate_scene_to_mesh(
    scene: &PaintScene,
    limits: GpuResourceLimits,
) -> (Vec<GpuVertex>, Vec<u32>, usize) {
    let mut dummy_atlas = GlyphAtlasPacker::new();
    tessellate_scene_with_atlas(scene, limits, &mut dummy_atlas)
}

/// Tessellates a `PaintScene` while packing any new `TextGlyphs` bitmaps into `atlas`.
pub fn tessellate_scene_with_atlas(
    scene: &PaintScene,
    limits: GpuResourceLimits,
    atlas: &mut GlyphAtlasPacker,
) -> (Vec<GpuVertex>, Vec<u32>, usize) {
    let (v, i, _, clamped) = tessellate_scene_for_surface_batched(scene, limits, atlas, 0, 0);
    (v, i, clamped)
}

/// Tessellates a `PaintScene` for a physical swapchain surface (`target_phys_w x target_phys_h`)
/// so HiDPI glyphs map 1:1 to physical display pixels.
pub fn tessellate_scene_for_surface(
    scene: &PaintScene,
    limits: GpuResourceLimits,
    atlas: &mut GlyphAtlasPacker,
    target_phys_w: u32,
    target_phys_h: u32,
) -> (Vec<GpuVertex>, Vec<u32>, usize) {
    let (v, i, _, clamped) =
        tessellate_scene_for_surface_batched(scene, limits, atlas, target_phys_w, target_phys_h);
    (v, i, clamped)
}

pub(crate) fn compute_physical_scissor(
    clip: Option<LayoutRect>,
    scale: f32,
    phys_w: u32,
    phys_h: u32,
) -> Option<Option<[u32; 4]>> {
    let Some(r) = clip else {
        return Some(None);
    };
    let x0 = ((r.x * scale).floor().max(0.0) as u32).min(phys_w);
    let y0 = ((r.y * scale).floor().max(0.0) as u32).min(phys_h);
    let x1 = (((r.x + r.width) * scale).ceil().max(0.0) as u32).min(phys_w);
    let y1 = (((r.y + r.height) * scale).ceil().max(0.0) as u32).min(phys_h);
    let sw = x1.saturating_sub(x0);
    let sh = y1.saturating_sub(y0);
    if sw == 0 || sh == 0 {
        None
    } else {
        Some(Some([x0, y0, sw, sh]))
    }
}

/// Tessellates a `PaintScene` into `GpuVertex`/`u32` buffers and groups draw calls into
/// `GpuDrawBatch`es by physical scissor rectangle (`clip: Option<LayoutRect>`).
pub fn tessellate_scene_for_surface_batched(
    scene: &PaintScene,
    limits: GpuResourceLimits,
    atlas: &mut GlyphAtlasPacker,
    target_phys_w: u32,
    target_phys_h: u32,
) -> (Vec<GpuVertex>, Vec<u32>, Vec<GpuDrawBatch>, usize) {
    let surface_scale = if target_phys_w > 0 && target_phys_h > 0 {
        crate::radii::sanitize_scale(scene.scale_factor)
    } else {
        1.0_f32
    };
    tessellate_scene_for_surface_with_scale_batched(
        scene,
        limits,
        atlas,
        target_phys_w,
        target_phys_h,
        surface_scale,
    )
}

pub(super) struct TessellationContext {
    pub(super) mesh: VertexBuffers<GpuVertex, u32>,
    pub(super) scratch: VertexBuffers<GpuVertex, u32>,
    pub(super) fill_tess: FillTessellator,
    pub(super) stroke_tess: StrokeTessellator,
    pub(super) limits: GpuResourceLimits,
    pub(super) scale: f32,
    pub(super) shape_scale: f32,
    pub(super) vw: f32,
    pub(super) vh: f32,
}

/// Tessellates a `PaintScene` for a target surface of `(target_phys_w, target_phys_h)` with an
/// explicit `surface_scale` while preserving the glyph rasterization scale from `scene.scale_factor`.
pub fn tessellate_scene_for_surface_with_scale_batched(
    scene: &PaintScene,
    limits: GpuResourceLimits,
    atlas: &mut GlyphAtlasPacker,
    target_phys_w: u32,
    target_phys_h: u32,
    surface_scale: f32,
) -> (Vec<GpuVertex>, Vec<u32>, Vec<GpuDrawBatch>, usize) {
    let limits = limits.normalized();
    atlas.begin_frame();
    let (scale, phys_w, phys_h) =
        resolve_surface_dimensions(scene, &limits, target_phys_w, target_phys_h, surface_scale);
    let mut ctx = TessellationContext {
        mesh: VertexBuffers::with_capacity(2048, 6144),
        scratch: VertexBuffers::with_capacity(256, 768),
        fill_tess: FillTessellator::new(),
        stroke_tess: StrokeTessellator::new(),
        limits,
        scale,
        shape_scale: crate::radii::sanitize_scale(scene.scale_factor),
        vw: (phys_w as f32) / scale,
        vh: (phys_h as f32) / scale,
    };

    let mut batches: Vec<GpuDrawBatch> = Vec::with_capacity(16);
    let max_cmds = scene
        .primitives
        .len()
        .min(limits.max_draw_commands_per_frame);
    let mut clamped_count = scene.primitives.len().saturating_sub(max_cmds);

    for prim in &scene.primitives[..max_cmds] {
        if ctx.mesh.vertices.len() >= limits.max_vertices_per_frame
            || ctx.mesh.indices.len() >= limits.max_indices_per_frame
        {
            clamped_count += 1;
            continue;
        }
        let Some(scissor) = compute_physical_scissor(prim.clip_rect(), scale, phys_w, phys_h)
        else {
            continue;
        };
        let start_idx = ctx.mesh.indices.len() as u32;
        if tessellate_primitive(&mut ctx, prim, atlas) {
            clamped_count += 1;
        }
        record_draw_batch(
            &mut batches,
            start_idx,
            ctx.mesh.indices.len() as u32,
            scissor,
        );
    }

    (ctx.mesh.vertices, ctx.mesh.indices, batches, clamped_count)
}

fn record_draw_batch(
    batches: &mut Vec<GpuDrawBatch>,
    start_idx: u32,
    end_idx: u32,
    scissor: Option<[u32; 4]>,
) {
    if end_idx <= start_idx {
        return;
    }
    if let Some(last) = batches.last_mut().filter(|b| b.scissor == scissor) {
        last.index_range.1 = end_idx;
    } else {
        batches.push(GpuDrawBatch {
            index_range: (start_idx, end_idx),
            scissor,
        });
    }
}

fn resolve_surface_dimensions(
    scene: &PaintScene,
    limits: &GpuResourceLimits,
    target_phys_w: u32,
    target_phys_h: u32,
    surface_scale: f32,
) -> (f32, u32, u32) {
    if target_phys_w > 0 && target_phys_h > 0 {
        let s = crate::radii::sanitize_scale(surface_scale);
        let pw = target_phys_w.clamp(1, limits.max_viewport_dimension);
        let ph = target_phys_h.clamp(1, limits.max_viewport_dimension);
        (s, pw, ph)
    } else {
        let pw = scene.width.clamp(1, limits.max_viewport_dimension);
        let ph = scene.height.clamp(1, limits.max_viewport_dimension);
        (1.0_f32, pw, ph)
    }
}

mod scene_walk;
use self::scene_walk::tessellate_primitive;
pub(crate) use self::scene_walk::{tessellate_canvas_commands_standalone, StandaloneCanvasSpec};
