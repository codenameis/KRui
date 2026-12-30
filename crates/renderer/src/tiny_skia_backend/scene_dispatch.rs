//! [`RendererBackend`] implementation and primitive dispatch for [`TinySkiaRenderer`].

use super::renderer_state::{SkiaRenderCaches, TinySkiaRenderer};
use super::tiny_skia_blur::render_backdrop_blur_skia;
use super::tiny_skia_canvas::{self, SkiaCanvasTransform};
use super::tiny_skia_clip_cache::{ClipMaskCache, aabb_needs_clip_mask_offset};
use super::tiny_skia_effects::render_box_shadow_skia;
use super::tiny_skia_filter::{SkiaLayerState, record_offscreen_prim_bounds, step_layer_op_skia};
use super::tiny_skia_glyphs::{GlyphBlitParams, rasterize_glyphs_skia};
use super::tiny_skia_images;
use super::tiny_skia_prim::{SkiaBoxEffectCtx, TileCtx, to_skia_color};
use super::tiny_skia_shadow_cache::ShadowPatchCache;
use super::tiny_skia_shapes::{StyledBoxSkiaArgs, paint_styled_box_surfaces_skia};
use crate::RendererBackend;
use krui_scene::{ActiveBackendKind, DrawPrimitive, FrameRenderStats, PaintScene};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color};

impl RendererBackend for TinySkiaRenderer {
    fn backend_kind(&self) -> ActiveBackendKind {
        ActiveBackendKind::TinySkiaCpuFallback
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
        self.render_composed_damaged_report(input, dirty, scroll_shifts)
            .0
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
        let max_cmds = scene
            .primitives
            .len()
            .min(self.limits.max_draw_commands_per_frame);
        let skip_clear = first_box_covers_viewport_opaque(
            scene.primitives.first(),
            scale,
            (phys_w, phys_h),
            max_cmds > 0,
        );
        if !skip_clear && let Some(pm) = self.pixmap.as_mut() {
            pm.fill(to_skia_color(scene.clear_color, 1.0));
        }
        self.has_rendered = true;
        self.had_active_anims = false;
        self.last_clear = Some(scene.clear_color);
        self.glyph_budget.begin_frame();
        let skipped = scene.primitives.len().saturating_sub(max_cmds);
        let (clamped, verts_eq, idx_eq) =
            self.execute_skia_primitives(&scene.primitives[..max_cmds], scale, skipped);
        if self.layer_pool.len() > 2 {
            self.layer_pool.drain(2..);
        }
        self.last_damage_summary = crate::LastDamageSummary {
            did_full_redraw: true,
            rendered_area_px: u64::from(phys_w) * u64::from(phys_h),
        };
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
        dirty: &[krui_ui_types::DamageRect],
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

    fn pending_glyphs(&self) -> bool {
        TinySkiaRenderer::pending_glyphs(self)
    }

    fn last_damage_summary(&self) -> crate::LastDamageSummary {
        self.last_damage_summary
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
        let tile = TileCtx::full(vp);
        let scale_tx = tile.scale_tx(scale);
        let (mut verts_eq, mut idx_eq) = (0_usize, 0_usize);
        let mut layer_state = SkiaLayerState::new();
        for prim in primitives {
            if step_layer_op_skia(self, prim, &mut layer_state, vp, scale, tile.origin) {
                continue;
            }
            let (est_v, est_i) = estimate_primitive_mesh_cost(prim);
            if verts_eq.saturating_add(est_v) > self.limits.max_vertices_per_frame
                || idx_eq.saturating_add(est_i) > self.limits.max_indices_per_frame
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
                glyph_budget: &mut self.glyph_budget,
            };
            let (v, i) = render_primitive_skia(
                pm,
                &mut caches,
                prim,
                (scale, scale_tx, tile),
                layer_state.inline_opacity,
            );
            record_offscreen_prim_bounds(&mut layer_state.stack, prim, scale, vp, tile.origin);
            verts_eq = verts_eq.saturating_add(v);
            idx_eq = idx_eq.saturating_add(i);
        }
        while !layer_state.stack.is_empty() {
            let pop = DrawPrimitive::PopLayer;
            let _ = step_layer_op_skia(self, &pop, &mut layer_state, vp, scale, tile.origin);
        }
        (clamped, verts_eq, idx_eq)
    }
}

pub(super) fn estimate_primitive_mesh_cost(prim: &DrawPrimitive) -> (usize, usize) {
    match prim {
        DrawPrimitive::StyledBox { .. } | DrawPrimitive::Image { .. } => (4, 6),
        DrawPrimitive::TextGlyphs { glyphs, .. } => (
            glyphs.len().saturating_mul(4),
            glyphs.len().saturating_mul(6),
        ),
        DrawPrimitive::CanvasBatch { commands, .. } => (
            commands.len().saturating_mul(8),
            commands.len().saturating_mul(12),
        ),
        DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer => (0, 0),
    }
}

pub(super) fn render_primitive_skia(
    pixmap: &mut tiny_skia::Pixmap,
    caches: &mut SkiaRenderCaches<'_>,
    prim: &DrawPrimitive,
    (scale, scale_tx, tile): (f32, Affine2, TileCtx),
    inline_opacity: f32,
) -> (usize, usize) {
    if let Some(mut args) = StyledBoxSkiaArgs::from_primitive(prim, scale, scale_tx, tile.origin) {
        args.opacity *= inline_opacity;
        render_styled_box_skia(pixmap, caches.mask, caches.shadow, args);
        return (4, 6);
    }
    match prim {
        DrawPrimitive::TextGlyphs { .. } => {
            render_text_prim_skia(pixmap, caches, prim, scale, tile, inline_opacity)
        }
        DrawPrimitive::CanvasBatch {
            viewport,
            clip,
            transform,
            opacity,
            commands,
        } => {
            let c = clip.as_deref();
            tiny_skia_canvas::render_canvas_batch_skia(
                pixmap,
                caches.mask,
                *viewport,
                (
                    c.map(|e| e.rect),
                    c.map_or(0.0, krui_scene::ClipEntry::max_radius),
                    c.map_or([0.0; 4], |e| e.radii),
                ),
                SkiaCanvasTransform {
                    transform: *transform,
                    scale,
                    scale_tx,
                    tile_origin: tile.origin,
                    opacity: *opacity * inline_opacity,
                },
                commands,
            )
        }
        DrawPrimitive::Image { .. } => render_image_prim_skia(
            pixmap,
            caches,
            prim,
            (scale, scale_tx, tile),
            inline_opacity,
        ),
        DrawPrimitive::StyledBox { .. }
        | DrawPrimitive::PushLayer { .. }
        | DrawPrimitive::PopLayer => (0, 0),
    }
}

fn first_box_covers_viewport_opaque(
    first: Option<&DrawPrimitive>,
    scale: f32,
    (phys_w, phys_h): (u32, u32),
    has_cmds: bool,
) -> bool {
    if !has_cmds {
        return false;
    }
    let Some(p) = first else {
        return false;
    };
    let Some(a) = StyledBoxSkiaArgs::from_primitive(p, scale, Affine2::scale(scale, scale), (0, 0))
    else {
        return false;
    };
    let tx = a.scaled_transform;
    if a.clip.is_some()
        || a.corner_radii.iter().any(|&r| r > 0.05)
        || a.background_gradient.is_some()
        || a.radial_gradient.is_some()
        || a.conic_gradient.is_some()
        || a.box_shadow.is_some()
        || (a.backdrop_blur_px.is_finite() && a.backdrop_blur_px > 0.5)
        || a.background_color.a < 255
        || a.opacity < 0.999
        || tx.b.abs() > 1e-5
        || tx.c.abs() > 1e-5
        || tx.a <= 0.0
        || tx.d <= 0.0
    {
        return false;
    }
    let x0 = tx.a * a.rect.x + tx.tx;
    let y0 = tx.d * a.rect.y + tx.ty;
    let x1 = x0 + tx.a * a.rect.width;
    let y1 = y0 + tx.d * a.rect.height;
    x0 <= 0.0 && y0 <= 0.0 && x1 >= phys_w as f32 && y1 >= phys_h as f32
}

fn render_text_prim_skia(
    pixmap: &mut tiny_skia::Pixmap,
    caches: &mut SkiaRenderCaches<'_>,
    prim: &DrawPrimitive,
    scale: f32,
    tile: TileCtx,
    inline_opacity: f32,
) -> (usize, usize) {
    let DrawPrimitive::TextGlyphs {
        origin_x,
        origin_y,
        clip,
        transform,
        opacity,
        color,
        glyphs,
        glyph_source,
    } = prim
    else {
        return (0, 0);
    };
    let c = clip.as_deref();
    render_text_glyphs_skia(
        pixmap,
        caches,
        GlyphClipPlacement {
            origin: (*origin_x, *origin_y),
            clip: c.map(|e| e.rect),
            clip_radius: c.map_or(0.0, krui_scene::ClipEntry::max_radius),
            clip_radii: c.map_or([0.0; 4], |e| e.radii),
        },
        (*transform, scale, *opacity * inline_opacity, *color, tile),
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
    (scale, scale_tx, tile): (f32, Affine2, TileCtx),
    inline_opacity: f32,
) -> (usize, usize) {
    let DrawPrimitive::Image {
        rect,
        clip,
        transform,
        opacity,
        payload,
    } = prim
    else {
        return (0, 0);
    };
    let c = clip.as_deref();
    tiny_skia_images::render_image_skia(
        pixmap,
        caches.mask,
        caches.image,
        tiny_skia_images::ImageSkiaArgs {
            rect: *rect,
            uv_rect: payload.uv_rect,
            clip: c.map(|e| e.rect),
            clip_radius: c.map_or(0.0, krui_scene::ClipEntry::max_radius),
            clip_radii: c.map_or([0.0; 4], |e| e.radii),
            transform: *transform,
            opacity: *opacity * inline_opacity,
            border_radius: payload.border_radius,
            scale,
            scale_tx,
            tile_origin: tile.origin,
            source: &payload.source,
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
    caches: &mut SkiaRenderCaches<'_>,
    placement: GlyphClipPlacement,
    (transform, scale, opacity, color, tile): (Affine2, f32, f32, Color, TileCtx),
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
            caches.mask.get_or_build_4_offset(
                (pixmap.width(), pixmap.height()),
                tile.origin,
                clip,
                (clip_radius, clip_radii),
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
        tile_origin: tile.origin,
        full_vp: tile.full_vp,
    };
    rasterize_glyphs_skia(pixmap, caches.glyph, caches.glyph_budget, params, run);
    (run.glyphs.len() * 4, run.glyphs.len() * 6)
}

fn render_styled_box_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask_cache: &mut ClipMaskCache,
    shadow_cache: &mut ShadowPatchCache,
    mut a: StyledBoxSkiaArgs,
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
    if let Some(c) = a.clip
        && a.border_width <= 0.0
        && a.corner_radii.iter().all(|&r| r <= 0.05)
        && a.background_gradient.is_none()
        && a.radial_gradient.is_none()
        && a.conic_gradient.is_none()
        && a.box_shadow.is_none()
        && (!a.backdrop_blur_px.is_finite() || a.backdrop_blur_px <= 0.5)
        && a.scaled_transform.b.abs() <= 1e-5
        && a.scaled_transform.c.abs() <= 1e-5
        && a.scaled_transform.a > 1e-5
        && a.scaled_transform.d > 1e-5
        && super::tiny_skia_clip_cache::is_axis_aligned_rect_clip(
            c,
            a.clip_radius,
            a.clip_radii,
            a.scale,
        )
    {
        let tx = a.scaled_transform;
        let cx0 = ((c.x * a.scale - a.tile_origin.0 as f32) - tx.tx) / tx.a;
        let cy0 = ((c.y * a.scale - a.tile_origin.1 as f32) - tx.ty) / tx.d;
        let cx1 = (((c.x + c.width) * a.scale - a.tile_origin.0 as f32) - tx.tx) / tx.a;
        let cy1 = (((c.y + c.height) * a.scale - a.tile_origin.1 as f32) - tx.ty) / tx.d;
        let nx0 = a.rect.x.max(cx0);
        let ny0 = a.rect.y.max(cy0);
        let nx1 = (a.rect.x + a.rect.width).min(cx1);
        let ny1 = (a.rect.y + a.rect.height).min(cy1);
        if nx1 <= nx0 || ny1 <= ny0 {
            return;
        }
        a.rect = LayoutRect {
            x: nx0,
            y: ny0,
            width: nx1 - nx0,
            height: ny1 - ny0,
        };
        a.clip = None;
    }
    let mask = if box_needs_clip_mask(&a) {
        mask_cache.get_or_build_4_offset(
            (pixmap.width(), pixmap.height()),
            a.tile_origin,
            a.clip,
            (a.clip_radius, a.clip_radii),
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
    if let Some(sh) = a
        .box_shadow
        .filter(|s| !s.inset && super::tiny_skia_effects::shadow_metrics_in_bounds(*s))
    {
        let pad = sh.blur_radius.max(0.0) * 2.2 + 3.0;
        ext_x += sh.spread_radius.max(0.0) + sh.offset_x.abs() + pad;
        ext_y += sh.spread_radius.max(0.0) + sh.offset_y.abs() + pad;
    }
    let rx = tx.a.abs() * ext_x + tx.c.abs() * ext_y;
    let ry = tx.b.abs() * ext_x + tx.d.abs() * ext_y;
    if !(scx.is_finite() && scy.is_finite() && rx.is_finite() && ry.is_finite()) {
        return true;
    }
    aabb_needs_clip_mask_offset(
        a.clip,
        a.clip_radius,
        a.clip_radii,
        (scx - rx, scy - ry, scx + rx, scy + ry),
        a.scale,
        a.tile_origin,
    )
}
