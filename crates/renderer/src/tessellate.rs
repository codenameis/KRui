//! Lyon 2D vector tessellation for `<canvas>` commands and physical scissor helpers.

use crate::tessellate_primitives::tessellate_canvas_cmd;
pub use crate::tessellate_vertex::GpuVertex;
use krui_scene::GpuResourceLimits;
use krui_style::{Affine2, LayoutRect};
use lyon_tessellation::{FillTessellator, StrokeTessellator, VertexBuffers};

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

struct TessellationContext {
    mesh: VertexBuffers<GpuVertex, u32>,
    scratch: VertexBuffers<GpuVertex, u32>,
    fill_tess: FillTessellator,
    stroke_tess: StrokeTessellator,
    limits: GpuResourceLimits,
    scale: f32,
    vw: f32,
    vh: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct StandaloneCanvasSpec {
    pub(crate) viewport: LayoutRect,
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
    pub(crate) surface_scale: f32,
    pub(crate) logical_vp: (f32, f32),
}

/// Standalone `lyon` tessellator for `<canvas>` 2D vector commands used by `CanvasMeshCache`.
pub(crate) fn tessellate_canvas_commands_standalone(
    commands: &[krui_ui_types::CanvasCommand],
    spec: StandaloneCanvasSpec,
    limits: GpuResourceLimits,
) -> (Vec<GpuVertex>, Vec<u32>, bool) {
    let StandaloneCanvasSpec {
        viewport,
        transform,
        opacity,
        surface_scale,
        logical_vp: (vw, vh),
    } = spec;
    let limits = limits.normalized();
    let scale = crate::radii::sanitize_scale(surface_scale);
    let mut ctx = TessellationContext {
        mesh: VertexBuffers::with_capacity(256, 768),
        scratch: VertexBuffers::with_capacity(128, 384),
        fill_tess: FillTessellator::new(),
        stroke_tess: StrokeTessellator::new(),
        limits,
        scale,
        vw: vw.max(1.0),
        vh: vh.max(1.0),
    };
    let clamped = tessellate_canvas_batch(&mut ctx, viewport, transform, opacity, commands);
    (ctx.mesh.vertices, ctx.mesh.indices, clamped)
}

fn tessellate_canvas_batch(
    ctx: &mut TessellationContext,
    viewport: LayoutRect,
    transform: Affine2,
    opacity: f32,
    commands: &[krui_ui_types::CanvasCommand],
) -> bool {
    if opacity <= 0.0 {
        return false;
    }
    let s = ctx.scale;
    let base_tx = if transform == Affine2::IDENTITY {
        Affine2 {
            a: s,
            b: 0.0,
            c: 0.0,
            d: s,
            tx: (viewport.x * s).round(),
            ty: (viewport.y * s).round(),
        }
    } else {
        Affine2::scale(s, s) * transform * Affine2::translation(viewport.x, viewport.y)
    };
    let (phys_w, phys_h) = ((ctx.vw * s).max(1.0), (ctx.vh * s).max(1.0));
    let mut local_tx = Affine2::IDENTITY;
    let mut cmd_clamped = false;
    for cmd in commands.iter() {
        if let Some(m) = cmd.as_transform() {
            local_tx = m;
            continue;
        }
        let rem_v = ctx
            .limits
            .max_vertices_per_frame
            .saturating_sub(ctx.mesh.vertices.len());
        let rem_i = ctx
            .limits
            .max_indices_per_frame
            .saturating_sub(ctx.mesh.indices.len());
        let (min_v, min_i) = cmd.min_tessellation_budget();
        if rem_v == 0 || rem_i == 0 || min_v > rem_v || min_i > rem_i {
            cmd_clamped = true;
            break;
        }
        ctx.scratch.vertices.clear();
        ctx.scratch.indices.clear();
        tessellate_canvas_cmd(
            cmd,
            (base_tx * local_tx, opacity, phys_w, phys_h),
            (&mut ctx.fill_tess, &mut ctx.stroke_tess),
            &mut ctx.scratch,
        );
        if !commit_scratch_if_within_limits(&mut ctx.mesh, &ctx.scratch, &ctx.limits) {
            cmd_clamped = true;
            break;
        }
    }
    cmd_clamped
}

fn commit_scratch_if_within_limits(
    mesh: &mut VertexBuffers<GpuVertex, u32>,
    scratch: &VertexBuffers<GpuVertex, u32>,
    limits: &GpuResourceLimits,
) -> bool {
    if scratch.vertices.is_empty() || scratch.indices.is_empty() {
        return true;
    }
    if mesh.vertices.len() + scratch.vertices.len() > limits.max_vertices_per_frame
        || mesh.indices.len() + scratch.indices.len() > limits.max_indices_per_frame
    {
        return false;
    }
    let base = mesh.vertices.len() as u32;
    mesh.vertices.extend_from_slice(&scratch.vertices);
    mesh.indices
        .extend(scratch.indices.iter().map(|&idx| base + idx));
    true
}
