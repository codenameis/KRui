//! Primitive dispatch and mesh tessellation helpers for `StyledBox`, `<canvas>`, and glyphs.

use super::vertex::{apply_opacity, GpuVertex};
use super::TessellationContext;
use crate::tessellate_primitives::{
    build_rect_lyon_path, push_transformed_textured_quad, tessellate_canvas_cmd, tessellate_fill,
    tessellate_stroke,
};
use crate::GlyphAtlasPacker;
use krui_core::{DrawPrimitive, GpuResourceLimits};
use krui_layout::LayoutRect;
use krui_style::Affine2;
use lyon_tessellation::{FillTessellator, StrokeTessellator, VertexBuffers};

pub(super) fn tessellate_primitive(
    ctx: &mut TessellationContext,
    prim: &DrawPrimitive,
    atlas: &mut GlyphAtlasPacker,
) -> bool {
    match prim {
        DrawPrimitive::StyledBox {
            rect,
            transform,
            opacity,
            background_color,
            border_color,
            border_width,
            border_radius,
            ..
        } => tessellate_styled_box(
            ctx,
            TessBoxArgs {
                rect: *rect,
                transform: *transform,
                opacity: *opacity,
                background_color: *background_color,
                border_color: *border_color,
                border_width: *border_width,
                border_radius: *border_radius,
            },
        ),
        DrawPrimitive::TextGlyphs {
            origin_x,
            origin_y,
            transform,
            opacity,
            color,
            glyphs,
            ..
        } => tessellate_text_glyphs(
            ctx,
            atlas,
            TessTextArgs {
                origin_x: *origin_x,
                origin_y: *origin_y,
                transform: *transform,
                opacity: *opacity,
                color: *color,
            },
            glyphs,
        ),
        DrawPrimitive::CanvasBatch {
            viewport,
            transform,
            opacity,
            commands,
            ..
        } => tessellate_canvas_batch(ctx, *viewport, *transform, *opacity, commands),
        DrawPrimitive::Image { .. } | DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer => {
            false
        }
    }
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
    commands: &[krui_core::CanvasCommand],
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
        shape_scale: scale,
        vw: vw.max(1.0),
        vh: vh.max(1.0),
    };
    let clamped = tessellate_canvas_batch(&mut ctx, viewport, transform, opacity, commands);
    (ctx.mesh.vertices, ctx.mesh.indices, clamped)
}

struct TessBoxArgs {
    rect: LayoutRect,
    transform: Affine2,
    opacity: f32,
    background_color: krui_style::Color,
    border_color: krui_style::Color,
    border_width: f32,
    border_radius: f32,
}

fn tessellate_styled_box(ctx: &mut TessellationContext, args: TessBoxArgs) -> bool {
    let TessBoxArgs {
        rect,
        transform,
        opacity,
        background_color,
        border_color,
        border_width,
        border_radius,
    } = args;
    if opacity <= 0.0 {
        return false;
    }
    let path = build_rect_lyon_path(
        rect.x,
        rect.y,
        rect.width,
        rect.height,
        border_radius,
        transform,
    );
    let mut prim_clamped = false;
    if background_color.a > 0 {
        let col = apply_opacity(background_color, opacity);
        ctx.scratch.vertices.clear();
        ctx.scratch.indices.clear();
        tessellate_fill(
            &path,
            col,
            ctx.vw,
            ctx.vh,
            &mut ctx.fill_tess,
            &mut ctx.scratch,
        );
        if !commit_scratch_if_within_limits(&mut ctx.mesh, &ctx.scratch, &ctx.limits) {
            prim_clamped = true;
        }
    }
    if border_width > 0.0 && border_color.a > 0 {
        let col = apply_opacity(border_color, opacity);
        ctx.scratch.vertices.clear();
        ctx.scratch.indices.clear();
        tessellate_stroke(
            &path,
            border_width,
            col,
            (ctx.vw, ctx.vh),
            &mut ctx.stroke_tess,
            &mut ctx.scratch,
        );
        if !commit_scratch_if_within_limits(&mut ctx.mesh, &ctx.scratch, &ctx.limits) {
            prim_clamped = true;
        }
    }
    prim_clamped
}

fn tessellate_canvas_batch(
    ctx: &mut TessellationContext,
    viewport: LayoutRect,
    transform: Affine2,
    opacity: f32,
    commands: &[krui_core::CanvasCommand],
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

struct TessTextArgs {
    origin_x: f32,
    origin_y: f32,
    transform: Affine2,
    opacity: f32,
    color: krui_style::Color,
}

fn tessellate_text_glyphs(
    ctx: &mut TessellationContext,
    atlas: &mut GlyphAtlasPacker,
    args: TessTextArgs,
    glyphs: &[krui_text::RasterizedGlyph],
) -> bool {
    let TessTextArgs {
        origin_x,
        origin_y,
        transform,
        opacity,
        color,
    } = args;
    if opacity <= 0.0 {
        return false;
    }
    let pure_trans = transform.is_pure_translation();
    let col = apply_opacity(color, opacity);
    let mut glyph_clamped = false;
    for g in glyphs.iter() {
        if ctx.mesh.vertices.len() + 4 > ctx.limits.max_vertices_per_frame
            || ctx.mesh.indices.len() + 6 > ctx.limits.max_indices_per_frame
        {
            glyph_clamped = true;
            break;
        }
        let deferred = if g.alpha_mask.is_empty() {
            let Some(decoded) = krui_text::rasterize_deferred_glyph(g) else {
                continue;
            };
            Some(decoded)
        } else {
            None
        };
        let mask: &[u8] = match deferred.as_ref() {
            Some(d) => d.alpha_mask.as_ref(),
            None => &g.alpha_mask,
        };
        let Some(uv_rect) = atlas.pack_glyph_by_key(g.cache_key, g.width, g.height, mask) else {
            continue;
        };
        let lx = origin_x + g.x;
        let ly = origin_y + g.y;
        let gw = (g.width as f32) / ctx.shape_scale;
        let gh = (g.height as f32) / ctx.shape_scale;
        let corners = if pure_trans {
            let ox_phys = ((origin_x + transform.tx) * ctx.scale).round();
            let oy_phys = ((origin_y + transform.ty) * ctx.scale).round();
            let gx = (ox_phys + (g.x * ctx.scale).round()) / ctx.scale;
            let gy = (oy_phys + (g.y * ctx.scale).round()) / ctx.scale;
            [(gx, gy), (gx + gw, gy), (gx + gw, gy + gh), (gx, gy + gh)]
        } else {
            [
                transform.transform_point(lx, ly),
                transform.transform_point(lx + gw, ly),
                transform.transform_point(lx + gw, ly + gh),
                transform.transform_point(lx, ly + gh),
            ]
        };
        push_transformed_textured_quad(&mut ctx.mesh, corners, uv_rect, col, ctx.vw, ctx.vh);
    }
    glyph_clamped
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
