//! Owned state, cache handles, and lazy pixmap helpers for [`TinySkiaRenderer`].

use super::png_export::save_premultiplied_rgba_png;
use super::tiny_skia_clip_cache::ClipMaskCache;
use super::tiny_skia_glyphs::SkiaGlyphCache;
use super::tiny_skia_images::SkiaImageCache;
use super::tiny_skia_layer_bounds::acquire_pooled_layer_pixmap;
use super::tiny_skia_shadow_cache::ShadowPatchCache;
use krui_scene::GpuResourceLimits;
use krui_style::Color;

/// Pure-Rust CPU rasterizer backend built on `tiny-skia` (Section 3.5).
pub struct TinySkiaRenderer {
    pub(super) pixmap: Option<tiny_skia::Pixmap>,
    pub(super) target_width: u32,
    pub(super) target_height: u32,
    pub(super) mask_cache: ClipMaskCache,
    pub(super) shadow_cache: ShadowPatchCache,
    pub(super) image_cache: SkiaImageCache,
    pub(super) glyph_cache: SkiaGlyphCache,
    pub(super) layer_pool: Vec<(tiny_skia::Pixmap, Option<[u32; 4]>)>,
    pub(super) limits: GpuResourceLimits,
    pub(super) has_rendered: bool,
    pub(super) last_clear: Option<Color>,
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

    pub(super) fn ensure_pixmap(&mut self, width: u32, height: u32) -> bool {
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

    pub(super) fn acquire_layer_pixmap(&mut self, w: u32, h: u32) -> Option<tiny_skia::Pixmap> {
        acquire_pooled_layer_pixmap(&mut self.layer_pool, w, h)
    }
}

pub(super) struct SkiaRenderCaches<'a> {
    pub(super) mask: &'a mut ClipMaskCache,
    pub(super) shadow: &'a mut ShadowPatchCache,
    pub(super) image: &'a mut SkiaImageCache,
    pub(super) glyph: &'a mut SkiaGlyphCache,
}
