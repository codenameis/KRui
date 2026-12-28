//! [`RendererBackend`] implementation and primitive dispatch for [`TinySkiaRenderer`].

use super::renderer_state::{SkiaRenderCaches, TinySkiaRenderer};
use super::tiny_skia_blur::render_backdrop_blur_skia;
use super::tiny_skia_canvas::{self, SkiaCanvasTransform};
use super::tiny_skia_clip_cache::{aabb_needs_clip_mask, ClipMaskCache};
use super::tiny_skia_effects::render_box_shadow_skia;
use super::tiny_skia_filter::{record_offscreen_prim_bounds, step_layer_op_skia, SkiaLayerState};
use super::tiny_skia_glyphs::{rasterize_glyphs_skia, GlyphBlitParams, SkiaGlyphCache};
use super::tiny_skia_images;
use super::tiny_skia_prim::{to_skia_color, SkiaBoxEffectCtx};
use super::tiny_skia_shadow_cache::ShadowPatchCache;
use super::tiny_skia_shapes::{paint_styled_box_surfaces_skia, StyledBoxSkiaArgs};
use crate::RendererBackend;
use krui_scene::{ActiveBackendKind, DrawPrimitive, FrameRenderStats, PaintScene};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color};

impl RendererBackend for TinySkiaRenderer {
    fn backend_kind(&self) -> ActiveBackendKind {
        ActiveBackendKind::TinySkiaCpuFallback
    }

    fn render_scene(&mut self, scene: &PaintScene) -> FrameRenderStats {
        let scale = crate::radii::sanitize_scale(scene.scale_factor);
        let phys_w = ((scene.width as f32 * scale).round() as u32).max(1);
        let phys_h = ((scene.height as f32 * scale).round() as u32).max(1);
        if !self.ensure_pixmap(phys_w, phys_h) {
            return FrameRenderStats {
                backend_kind: ActiveBackendKind::TinySkiaCpuFallback,
                draw_primitives_submitted: 0,
                draw_primitives_clamped: scene.primitives.len(),
                vertices_generated: 0,
                indices_generated: 0,
            };
        }
        if let Some(pm) = self.pixmap.as_mut() {
            pm.fill(to_skia_color(scene.clear_color, 1.0));
        }
        self.has_rendered = true;
        self.last_clear = Some(scene.clear_color);
        let max_cmds = scene
            .primitives
            .len()
            .min(self.limits.max_draw_commands_per_frame);
        let skipped = scene.primitives.len().saturating_sub(max_cmds);
        let (clamped, verts_eq, idx_eq) =
            self.execute_skia_primitives(&scene.primitives[..max_cmds], scale, skipped);
        if self.layer_pool.len() > 2 {
            self.layer_pool.drain(2..);
        }
        FrameRenderStats {
            backend_kind: ActiveBackendKind::TinySkiaCpuFallback,
            draw_primitives_submitted: max_cmds.saturating_sub(clamped.saturating_sub(skipped)),
            draw_primitives_clamped: clamped,
            vertices_generated: verts_eq,
            indices_generated: idx_eq,
        }
    }

    fn render_scene_damaged(
        &mut self,
        scene: &PaintScene,
        dirty: &[krui_style::DamageRect],
        scroll_shifts: &[krui_scene::ScrollShiftHint],
    ) -> FrameRenderStats {
        let scale = crate::radii::sanitize_scale(scene.scale_factor);
        let max_dim = self.limits.max_viewport_dimension.max(1);
        let phys_w = ((scene.width as f32 * scale).round() as u32).clamp(1, max_dim);
        let phys_h = ((scene.height as f32 * scale).round() as u32).clamp(1, max_dim);
        let dims_match = self
            .pixmap
            .as_ref()
            .is_some_and(|pm| pm.width() == phys_w && pm.height() == phys_h);
        if self.has_rendered && dims_match && self.last_clear == Some(scene.clear_color) {
            return TinySkiaRenderer::render_scene_damaged_with_shifts(
                self,
                scene,
                dirty,
                scroll_shifts,
            );
        }
        self.render_scene(scene)
    }

    fn framebuffer_dimensions(&self) -> Option<(u32, u32)> {
        if !self.has_rendered {
            return None;
        }
        self.pixmap.as_ref().map(|pm| (pm.width(), pm.height()))
    }

    fn framebuffer_rgba(&mut self) -> Option<&[u8]> {
        if !self.has_rendered {
            return None;
        }
        self.pixmap.as_ref().map(tiny_skia::Pixmap::data)
    }
}

impl TinySkiaRenderer {
    pub(super) fn execute_skia_primitives(
        &mut self,
        primitives: &[DrawPrimitive],
        scale: f32,
        mut clamped: usize,
    ) -> (usize, usize, usize) {
        let Some(vp) = self.pixmap.as_ref().map(|pm| (pm.width(), pm.height())) else {
            return (clamped, 0, 0);
        };
        let scale_tx = Affine2::scale(scale, scale);
        let (mut verts_eq, mut idx_eq) = (0_usize, 0_usize);
        let mut layer_state = SkiaLayerState::new();
        for prim in primitives {
            if step_layer_op_skia(self, prim, &mut layer_state, vp, scale) {
                continue;
            }
            let (est_v, est_i) = estimate_primitive_mesh_cost(prim);
            if verts_eq + est_v > self.limits.max_vertices_per_frame
                || idx_eq + est_i > self.limits.max_indices_per_frame
            {
                clamped += 1;
                continue;
            }
            let Some(pm) = self.pixmap.as_mut() else {
                continue;
            };
            let mut caches = SkiaRenderCaches {
                mask: &mut self.mask_cache,
                shadow: &mut self.shadow_cache,
                image: &mut self.image_cache,
                glyph: &mut self.glyph_cache,
            };
            let (v, i) = render_primitive_skia(
                pm,
                &mut caches,
                prim,
                scale,
                scale_tx,
                layer_state.inline_opacity,
            );
            record_offscreen_prim_bounds(&mut layer_state.stack, prim, scale, vp);
            verts_eq += v;
            idx_eq += i;
        }
        while !layer_state.stack.is_empty() {
            let pop = DrawPrimitive::PopLayer;
            let _ = step_layer_op_skia(self, &pop, &mut layer_state, vp, scale);
        }
        (clamped, verts_eq, idx_eq)
    }
}

pub(super) fn estimate_primitive_mesh_cost(prim: &DrawPrimitive) -> (usize, usize) {
    match prim {
        DrawPrimitive::StyledBox { .. } | DrawPrimitive::Image { .. } => (4, 6),
        DrawPrimitive::TextGlyphs { glyphs, .. } => (glyphs.len() * 4, glyphs.len() * 6),
        DrawPrimitive::CanvasBatch { commands, .. } => (commands.len() * 8, commands.len() * 12),
        DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer => (0, 0),
    }
}

pub(super) fn render_primitive_skia(
    pixmap: &mut tiny_skia::Pixmap,
    caches: &mut SkiaRenderCaches<'_>,
    prim: &DrawPrimitive,
    scale: f32,
    scale_tx: Affine2,
    inline_opacity: f32,
) -> (usize, usize) {
    if let Some(mut args) = StyledBoxSkiaArgs::from_primitive(prim, scale, scale_tx) {
        args.opacity *= inline_opacity;
        render_styled_box_skia(pixmap, caches.mask, caches.shadow, args);
        return (4, 6);
    }
    match prim {
        DrawPrimitive::TextGlyphs { .. } => render_text_prim_skia(
            pixmap,
            caches.mask,
            caches.glyph,
            prim,
            scale,
            inline_opacity,
        ),
        DrawPrimitive::CanvasBatch {
            viewport,
            clip,
            clip_radius,
            clip_radii,
            transform,
            opacity,
            commands,
        } => tiny_skia_canvas::render_canvas_batch_skia(
            pixmap,
            caches.mask,
            *viewport,
            (*clip, *clip_radius, *clip_radii),
            SkiaCanvasTransform {
                transform: *transform,
                scale,
                scale_tx,
                opacity: *opacity * inline_opacity,
            },
            commands,
        ),
        DrawPrimitive::Image { .. } => {
            render_image_prim_skia(pixmap, caches, prim, scale, scale_tx, inline_opacity)
        }
        DrawPrimitive::StyledBox { .. }
        | DrawPrimitive::PushLayer { .. }
        | DrawPrimitive::PopLayer => (0, 0),
    }
}

fn render_text_prim_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask_cache: &mut ClipMaskCache,
    glyph_cache: &mut SkiaGlyphCache,
    prim: &DrawPrimitive,
    scale: f32,
    inline_opacity: f32,
) -> (usize, usize) {
    let DrawPrimitive::TextGlyphs {
        origin_x,
        origin_y,
        clip,
        clip_radius,
        clip_radii,
        transform,
        opacity,
        color,
        glyphs,
        glyph_source,
    } = prim
    else {
        return (0, 0);
    };
    render_text_glyphs_skia(
        pixmap,
        mask_cache,
        glyph_cache,
        GlyphClipPlacement {
            origin: (*origin_x, *origin_y),
            clip: *clip,
            clip_radius: *clip_radius,
            clip_radii: *clip_radii,
        },
        (*transform, scale, *opacity * inline_opacity, *color),
        super::tiny_skia_glyphs::GlyphRun {
            glyphs,
            source: glyph_source.as_deref(),
        },
    )
}

fn render_image_prim_skia(
    pixmap: &mut tiny_skia::Pixmap,
    caches: &mut SkiaRenderCaches<'_>,
    prim: &DrawPrimitive,
    scale: f32,
    scale_tx: Affine2,
    inline_opacity: f32,
) -> (usize, usize) {
    let DrawPrimitive::Image {
        rect,
        uv_rect,
        clip,
        clip_radius,
        clip_radii,
        transform,
        opacity,
        border_radius,
        source,
    } = prim
    else {
        return (0, 0);
    };
    tiny_skia_images::render_image_skia(
        pixmap,
        caches.mask,
        caches.image,
        tiny_skia_images::ImageSkiaArgs {
            rect: *rect,
            uv_rect: *uv_rect,
            clip: *clip,
            clip_radius: *clip_radius,
            clip_radii: *clip_radii,
            transform: *transform,
            opacity: *opacity * inline_opacity,
            border_radius: *border_radius,
            scale,
            scale_tx,
            source,
        },
    )
}

struct GlyphClipPlacement {
    origin: (f32, f32),
    clip: Option<LayoutRect>,
    clip_radius: f32,
    clip_radii: [f32; 4],
}

fn render_text_glyphs_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask_cache: &mut ClipMaskCache,
    glyph_cache: &mut SkiaGlyphCache,
    placement: GlyphClipPlacement,
    (transform, scale, opacity, color): (Affine2, f32, f32, Color),
    run: super::tiny_skia_glyphs::GlyphRun<'_>,
) -> (usize, usize) {
    let GlyphClipPlacement {
        origin,
        clip,
        clip_radius,
        clip_radii,
    } = placement;
    if !opacity.is_finite() || opacity <= 0.0 || run.glyphs.is_empty() {
        return (0, 0);
    }
    let has_round_clip =
        clip.is_some() && (clip_radius > 0.0 || clip_radii.iter().any(|&r| r > 0.0));
    let mask = has_round_clip
        .then(|| {
            mask_cache.get_or_build_4(
                (pixmap.width(), pixmap.height()),
                clip,
                clip_radius,
                clip_radii,
                scale,
            )
        })
        .flatten();
    let params = GlyphBlitParams {
        origin_x: origin.0,
        origin_y: origin.1,
        clip,
        clip_mask: mask.map(tiny_skia::Mask::data),
        transform,
        scale,
        opacity,
        color,
    };
    rasterize_glyphs_skia(pixmap, glyph_cache, params, run);
    (run.glyphs.len() * 4, run.glyphs.len() * 6)
}

fn render_styled_box_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask_cache: &mut ClipMaskCache,
    shadow_cache: &mut ShadowPatchCache,
    a: StyledBoxSkiaArgs,
) {
    if !(a.rect.x.is_finite()
        && a.rect.y.is_finite()
        && a.rect.width.is_finite()
        && a.rect.height.is_finite())
        || a.rect.width <= 0.0
        || a.rect.height <= 0.0
        || !a.opacity.is_finite()
        || a.opacity <= 0.0
    {
        return;
    }
    let mask = if box_needs_clip_mask(&a) {
        mask_cache.get_or_build_4(
            (pixmap.width(), pixmap.height()),
            a.clip,
            a.clip_radius,
            a.clip_radii,
            a.scale,
        )
    } else {
        None
    };
    let eff_ctx = SkiaBoxEffectCtx {
        rect: a.rect,
        scaled_transform: a.scaled_transform,
        opacity: a.opacity,
        border_width: a.border_width.max(0.0),
        corner_radii: a.corner_radii,
        mask,
    };
    if a.backdrop_blur_px.is_finite()
        && a.backdrop_blur_px > 0.5
        && (a.background_color.a < 255 || a.opacity < 0.999)
    {
        render_backdrop_blur_skia(pixmap, &eff_ctx, a.backdrop_blur_px, a.scale);
    }
    if let Some(sh) = a.box_shadow.filter(|s| !s.inset) {
        render_box_shadow_skia(pixmap, shadow_cache, &eff_ctx, sh);
    }
    paint_styled_box_surfaces_skia(pixmap, mask, shadow_cache, &a);
}

fn box_needs_clip_mask(a: &StyledBoxSkiaArgs) -> bool {
    if a.clip.is_none() {
        return false;
    }
    let hw = 0.5 * a.rect.width;
    let hh = 0.5 * a.rect.height;
    let (lcx, lcy) = (a.rect.x + hw, a.rect.y + hh);
    let (scx, scy) = a.scaled_transform.transform_point(lcx, lcy);
    let tx = a.scaled_transform;
    let mut ext_x = hw + 2.0;
    let mut ext_y = hh + 2.0;
    if let Some(sh) = a.box_shadow.filter(|s| !s.inset) {
        let pad = sh.blur_radius.max(0.0) * 2.2 + 3.0;
        ext_x += sh.spread_radius.max(0.0) + sh.offset_x.abs() + pad;
        ext_y += sh.spread_radius.max(0.0) + sh.offset_y.abs() + pad;
    }
    let rx = tx.a.abs() * ext_x + tx.c.abs() * ext_y;
    let ry = tx.b.abs() * ext_x + tx.d.abs() * ext_y;
    if !(scx.is_finite() && scy.is_finite() && rx.is_finite() && ry.is_finite()) {
        return true;
    }
    aabb_needs_clip_mask(
        a.clip,
        a.clip_radius,
        a.clip_radii,
        (scx - rx, scy - ry, scx + rx, scy + ry),
        a.scale,
    )
}
