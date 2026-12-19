//! Low-power CPU rasterizer backend built on `tiny-skia` with cached clip `Mask`s,
//! pooled `PushLayer`/`PopLayer` compositing, exact inset borders, gradients, shadows, and blur.

mod png_export;
mod rgb565_dither;
mod tiny_skia_batch;
mod tiny_skia_blur;
pub(crate) mod tiny_skia_canvas;
mod tiny_skia_clip_cache;
mod tiny_skia_conic;
mod tiny_skia_damage;
mod tiny_skia_effects;
mod tiny_skia_filter;
mod tiny_skia_glyphs;
mod tiny_skia_images;
mod tiny_skia_layer_bounds;
mod tiny_skia_perspective;
mod tiny_skia_prim;
mod tiny_skia_radial;
mod tiny_skia_shadow_cache;
mod tiny_skia_shapes;

pub(crate) use png_export::save_premultiplied_rgba_png;
pub use rgb565_dither::convert_rgba8_to_rgb565_le_dithered;

use crate::RendererBackend;
use krui_core::{
    ActiveBackendKind, DrawPrimitive, FrameRenderStats, GpuResourceLimits, PaintScene,
};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color};
use tiny_skia_blur::render_backdrop_blur_skia;
use tiny_skia_canvas::SkiaCanvasTransform;
use tiny_skia_clip_cache::{aabb_needs_clip_mask, ClipMaskCache};
use tiny_skia_effects::render_box_shadow_skia;
use tiny_skia_filter::{record_offscreen_prim_bounds, step_layer_op_skia, SkiaLayerState};
use tiny_skia_glyphs::{rasterize_glyphs_skia, GlyphBlitParams};
use tiny_skia_images::SkiaImageCache;
use tiny_skia_layer_bounds::acquire_pooled_layer_pixmap;
use tiny_skia_prim::{to_skia_color, SkiaBoxEffectCtx};
use tiny_skia_shadow_cache::ShadowPatchCache;
use tiny_skia_shapes::{paint_styled_box_surfaces_skia, StyledBoxSkiaArgs};

/// Pure-Rust CPU rasterizer backend built on `tiny-skia` (Section 3.5).
pub struct TinySkiaRenderer {
    pixmap: Option<tiny_skia::Pixmap>,
    target_width: u32,
    target_height: u32,
    mask_cache: ClipMaskCache,
    shadow_cache: ShadowPatchCache,
    image_cache: SkiaImageCache,
    layer_pool: Vec<(tiny_skia::Pixmap, Option<[u32; 4]>)>,
    limits: GpuResourceLimits,
    has_rendered: bool,
    last_clear: Option<Color>,
}

impl TinySkiaRenderer {
    /// Creates a new CPU fallback renderer for `(width, height)` bounded by `limits` (pixmap allocated lazily on first render).
    pub fn new(width: u32, height: u32, limits: GpuResourceLimits) -> Self {
        let limits = limits.normalized();
        let w = width.clamp(1, limits.max_viewport_dimension);
        let h = height.clamp(1, limits.max_viewport_dimension);
        Self {
            pixmap: None,
            target_width: w,
            target_height: h,
            mask_cache: ClipMaskCache::default(),
            shadow_cache: ShadowPatchCache::default(),
            image_cache: SkiaImageCache::default(),
            layer_pool: Vec::new(),
            limits,
            has_rendered: false,
            last_clear: None,
        }
    }

    /// Exports the current RGBA framebuffer as a PNG image.
    pub fn save_png(&self, path: impl AsRef<std::path::Path>) -> Result<(), String> {
        let Some(pm) = self.pixmap.as_ref() else {
            return Err("TinySkiaRenderer has not rendered a frame yet".to_owned());
        };
        save_premultiplied_rgba_png(pm.width(), pm.height(), pm.data(), path)
    }

    /// Returns the physical width of the current RGBA framebuffer in pixels.
    pub fn physical_width(&self) -> u32 {
        self.pixmap
            .as_ref()
            .map_or(self.target_width, tiny_skia::Pixmap::width)
    }

    /// Returns the physical height of the current RGBA framebuffer in pixels.
    pub fn physical_height(&self) -> u32 {
        self.pixmap
            .as_ref()
            .map_or(self.target_height, tiny_skia::Pixmap::height)
    }

    /// Returns `(cache_hits, mask_allocations)` for the reusable clip `Mask` LRU cache.
    pub fn clip_mask_stats(&self) -> (u64, u64) {
        self.mask_cache.stats()
    }

    /// Releases idle cached clip/shadow masks and scratch layers while keeping the active framebuffer.
    pub fn trim_idle_resources(&mut self) {
        self.mask_cache.clear();
        self.shadow_cache.clear();
        if self.layer_pool.len() > 1 {
            self.layer_pool.drain(1..);
        }
    }

    fn ensure_pixmap(&mut self, width: u32, height: u32) -> bool {
        let max_dim = self.limits.max_viewport_dimension.max(1);
        let w = width.clamp(1, max_dim);
        let h = height.clamp(1, max_dim);
        self.target_width = w;
        self.target_height = h;
        let needs_alloc = self
            .pixmap
            .as_ref()
            .is_none_or(|pm| pm.width() != w || pm.height() != h);
        if needs_alloc {
            let Some(new_pm) = tiny_skia::Pixmap::new(w, h) else {
                return false;
            };
            self.pixmap = Some(new_pm);
            self.layer_pool.clear();
        }
        true
    }

    fn acquire_layer_pixmap(&mut self, w: u32, h: u32) -> Option<tiny_skia::Pixmap> {
        acquire_pooled_layer_pixmap(&mut self.layer_pool, w, h)
    }
}

struct SkiaRenderCaches<'a> {
    mask: &'a mut ClipMaskCache,
    shadow: &'a mut ShadowPatchCache,
    image: &'a mut SkiaImageCache,
}

impl RendererBackend for TinySkiaRenderer {
    fn backend_kind(&self) -> ActiveBackendKind {
        ActiveBackendKind::TinySkiaCpuFallback
    }

    fn render_scene(&mut self, scene: &PaintScene) -> FrameRenderStats {
        let scale = scene.scale_factor.clamp(1.0, 4.0);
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
        scroll_shifts: &[krui_core::ScrollShiftHint],
    ) -> FrameRenderStats {
        let scale = scene.scale_factor.clamp(1.0, 4.0);
        let phys_w = ((scene.width as f32 * scale).round() as u32).max(1);
        let phys_h = ((scene.height as f32 * scale).round() as u32).max(1);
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
    fn execute_skia_primitives(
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

fn estimate_primitive_mesh_cost(prim: &DrawPrimitive) -> (usize, usize) {
    match prim {
        DrawPrimitive::StyledBox { .. } | DrawPrimitive::Image { .. } => (4, 6),
        DrawPrimitive::TextGlyphs { glyphs, .. } => (glyphs.len() * 4, glyphs.len() * 6),
        DrawPrimitive::CanvasBatch { commands, .. } => (commands.len() * 8, commands.len() * 12),
        DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer => (0, 0),
    }
}

fn render_primitive_skia(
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
        DrawPrimitive::TextGlyphs { .. } => {
            render_text_prim_skia(pixmap, caches.mask, prim, scale, inline_opacity)
        }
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
        _ => (0, 0),
    }
}

fn render_text_prim_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask_cache: &mut ClipMaskCache,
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
    } = prim
    else {
        return (0, 0);
    };
    render_text_glyphs_skia(
        pixmap,
        mask_cache,
        (*origin_x, *origin_y),
        (*clip, *clip_radius, *clip_radii),
        *transform,
        scale,
        *opacity * inline_opacity,
        *color,
        glyphs,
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

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn render_text_glyphs_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask_cache: &mut ClipMaskCache,
    origin: (f32, f32),
    (clip, clip_radius, clip_radii): (Option<LayoutRect>, f32, [f32; 4]),
    transform: Affine2,
    scale: f32,
    opacity: f32,
    color: Color,
    glyphs: &[krui_text::RasterizedGlyph],
) -> (usize, usize) {
    if opacity <= 0.0 || glyphs.is_empty() {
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
    rasterize_glyphs_skia(pixmap, params, glyphs);
    (glyphs.len() * 4, glyphs.len() * 6)
}

fn render_styled_box_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask_cache: &mut ClipMaskCache,
    shadow_cache: &mut ShadowPatchCache,
    a: StyledBoxSkiaArgs,
) {
    if a.rect.width <= 0.0 || a.rect.height <= 0.0 || a.opacity <= 0.0 {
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
    if a.backdrop_blur_px > 0.5 && (a.background_color.a < 255 || a.opacity < 0.999) {
        render_backdrop_blur_skia(pixmap, &eff_ctx, a.backdrop_blur_px, a.scale);
    }
    if let Some(sh) = a.box_shadow.filter(|s| !s.inset) {
        render_box_shadow_skia(pixmap, shadow_cache, &eff_ctx, sh);
    }
    paint_styled_box_surfaces_skia(pixmap, mask, &a);
    if let Some(sh) = a.box_shadow.filter(|s| s.inset) {
        render_box_shadow_skia(pixmap, shadow_cache, &eff_ctx, sh);
    }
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
    aabb_needs_clip_mask(
        a.clip,
        a.clip_radius,
        a.clip_radii,
        (scx - rx, scy - ry, scx + rx, scy + ry),
        a.scale,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixmap_allocates_lazily_until_first_render() {
        let mut r = TinySkiaRenderer::new(128, 96, GpuResourceLimits::default());
        assert_eq!(r.physical_width(), 128);
        assert_eq!(r.physical_height(), 96);
        assert!(r.framebuffer_dimensions().is_none());
        assert!(r.framebuffer_rgba().is_none());
        assert!(r.save_png("unused_before_render.png").is_err());

        let scene = PaintScene::new(
            128,
            96,
            Color {
                r: 12,
                g: 24,
                b: 36,
                a: 255,
            },
        );
        let _ = r.render_scene(&scene);
        assert_eq!(r.framebuffer_dimensions(), Some((128, 96)));
        let fb = r.framebuffer_rgba().expect("rendered framebuffer");
        assert_eq!(fb.len(), 128 * 96 * 4);
        assert_eq!(&fb[0..4], &[12, 24, 36, 255]);
    }

    #[test]
    fn trim_idle_resources_clears_scratch_caches_and_preserves_framebuffer() {
        let mut r = TinySkiaRenderer::new(64, 64, GpuResourceLimits::default());
        let mut scene = PaintScene::new(64, 64, Color::WHITE);
        scene.primitives.push(DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 4.0,
                y: 4.0,
                width: 40.0,
                height: 40.0,
            },
            clip: Some(LayoutRect {
                x: 10.0,
                y: 10.0,
                width: 20.0,
                height: 20.0,
            }),
            clip_radius: 8.0,
            clip_radii: [8.0; 4],
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::BLACK,
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            border_radius: 4.0,
            corner_radii: [4.0; 4],
            box_shadow: None,
            backdrop_blur_px: 0.0,
        });
        let _ = r.render_scene(&scene);
        let (hits_before, allocs_before) = r.clip_mask_stats();
        assert!(allocs_before >= 1);
        r.trim_idle_resources();
        assert!(r.layer_pool.len() <= 1);
        assert!(r.framebuffer_rgba().is_some());
        let _ = r.render_scene(&scene);
        let (hits_after, allocs_after) = r.clip_mask_stats();
        assert_eq!(hits_after, hits_before);
        assert!(allocs_after > allocs_before);
    }
}
