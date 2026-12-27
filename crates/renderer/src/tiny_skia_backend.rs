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

#[cfg(test)]
use crate::RendererBackend;
use krui_core::GpuResourceLimits;
#[cfg(test)]
use krui_core::{DrawPrimitive, PaintScene};
#[cfg(test)]
use krui_layout::LayoutRect;
#[cfg(test)]
use krui_style::Affine2;
use krui_style::Color;
use tiny_skia_clip_cache::ClipMaskCache;
use tiny_skia_glyphs::SkiaGlyphCache;
use tiny_skia_images::SkiaImageCache;
use tiny_skia_layer_bounds::acquire_pooled_layer_pixmap;
use tiny_skia_shadow_cache::ShadowPatchCache;

/// Pure-Rust CPU rasterizer backend built on `tiny-skia` (Section 3.5).
pub struct TinySkiaRenderer {
    pixmap: Option<tiny_skia::Pixmap>,
    target_width: u32,
    target_height: u32,
    mask_cache: ClipMaskCache,
    shadow_cache: ShadowPatchCache,
    image_cache: SkiaImageCache,
    glyph_cache: SkiaGlyphCache,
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
            glyph_cache: SkiaGlyphCache::default(),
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
        self.image_cache.clear();
        self.glyph_cache.clear();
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
    glyph: &'a mut SkiaGlyphCache,
}

mod scene_dispatch;
use self::scene_dispatch::render_primitive_skia;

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
