//! Multi-page `DualGlyphAtlas` (`R8Unorm` 2DArray + premultiplied `Rgba8Unorm` 2DArray)
//! with LRU layer eviction so glyphs are never silently dropped when an atlas page fills up.

mod page;

use page::{AtlasLayerPage, fnv1a_glyph_hash, upload_layer_rows};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

#[derive(Default)]
struct U64GlyphCacheHasher(u64);

impl Hasher for U64GlyphCacheHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3) ^ (b as u64);
        }
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = i.wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

type FastGlyphCacheMap = HashMap<u64, GlyphSlot, BuildHasherDefault<U64GlyphCacheHasher>>;

/// Side dimension (in pixels) of each layer in [`DualGlyphAtlas`].
pub const DUAL_ATLAS_SIZE: u32 = 1024;
/// Number of `1024x1024` `R8Unorm` alpha mask layers (`6 MB` total).
pub const MASK_ATLAS_LAYERS: u32 = 6;
/// Number of `1024x1024` `Rgba8Unorm` color emoji layers (`16 MB` total).
pub const COLOR_ATLAS_LAYERS: u32 = 4;

/// Atlas UV rectangle, integer texel rect, and array layer index for a packed glyph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphSlot {
    /// Normalized `[u0, v0, u1, v1]` inside `0..1`.
    pub uv: [f32; 4],
    /// Integer texel bounds `[x0, y0, x1, y1]` inside the target atlas layer.
    pub texel_rect: [u16; 4],
    /// `2DArray` layer index (`0..MASK_ATLAS_LAYERS` or `0..COLOR_ATLAS_LAYERS`).
    pub layer: u32,
    /// `true` when packed in the `Rgba8Unorm` color array, `false` for `R8Unorm`.
    pub is_color: bool,
}

/// Outcome when [`DualGlyphAtlas::try_pack_glyph`] cannot immediately pack a glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtlasPackError {
    /// Glyph has zero dimensions or exceeds the single-page `1024x1024` bound.
    InvalidOrOversized,
    /// All layers of the target array are full; caller must flush/submit GPU work, call
    /// [`DualGlyphAtlas::evict_oldest_page`], and retry.
    AllLayersFull,
}

/// Multi-page `R8Unorm` + `Rgba8Unorm` texture-array glyph packer and LRU cache.
pub struct DualGlyphAtlas {
    mask_dim: u32,
    color_dim: u32,
    mask_pages: Vec<AtlasLayerPage>,
    color_pages: Vec<AtlasLayerPage>,
    mask_cache: FastGlyphCacheMap,
    color_cache: FastGlyphCacheMap,
    epoch: u64,
    evictions: u64,
}

impl Default for DualGlyphAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl DualGlyphAtlas {
    /// Creates a new `DualGlyphAtlas` with lazy-allocated pages up to default caps.
    pub fn new() -> Self {
        Self::with_layer_caps(MASK_ATLAS_LAYERS, COLOR_ATLAS_LAYERS)
    }

    /// Creates a `DualGlyphAtlas` capped at `mask_layers` R8 pages and `color_layers` RGBA8 pages.
    /// Mask layer 0 is pre-allocated immediately so the `(0..4, 0..4)` white corner is reserved.
    pub fn with_layer_caps(mask_layers: u32, color_layers: u32) -> Self {
        Self::with_caps_and_dim(mask_layers, color_layers, DUAL_ATLAS_SIZE)
    }

    /// Creates a `DualGlyphAtlas` with explicit mask layer dimension (`512` or `1024`).
    pub fn with_caps_and_dim(mask_layers: u32, color_layers: u32, mask_dim: u32) -> Self {
        let mask_cap = mask_layers.clamp(1, MASK_ATLAS_LAYERS);
        let color_cap = color_layers.clamp(1, COLOR_ATLAS_LAYERS);
        let eff_mask_dim = mask_dim.clamp(256, DUAL_ATLAS_SIZE);
        let color_dim = DUAL_ATLAS_SIZE;
        let mut mask_pages: Vec<AtlasLayerPage> = (0..mask_cap)
            .map(|idx| AtlasLayerPage::new(eff_mask_dim, 1, idx == 0))
            .collect();
        mask_pages[0].ensure_allocated();
        let color_pages = (0..color_cap)
            .map(|_| AtlasLayerPage::new(color_dim, 4, false))
            .collect();
        Self {
            mask_dim: eff_mask_dim,
            color_dim,
            mask_pages,
            color_pages,
            mask_cache: HashMap::with_capacity_and_hasher(128, BuildHasherDefault::default()),
            color_cache: HashMap::with_capacity_and_hasher(16, BuildHasherDefault::default()),
            epoch: 1,
            evictions: 0,
        }
    }

    /// Returns the side dimension (in pixels) of each `R8Unorm` mask atlas layer.
    pub const fn mask_dim(&self) -> u32 {
        self.mask_dim
    }

    /// Returns the side dimension (in pixels) of each `Rgba8Unorm` color atlas layer.
    pub const fn color_dim(&self) -> u32 {
        self.color_dim
    }

    /// Active GPU array layer count needed to cover all allocated `R8Unorm` mask pages.
    pub fn active_mask_layers(&self) -> u32 {
        self.mask_pages
            .iter()
            .enumerate()
            .rev()
            .find(|(_, p)| p.is_allocated())
            .map_or(1, |(idx, _)| idx as u32 + 1)
    }

    /// Active GPU array layer count needed to cover all allocated `Rgba8Unorm` color pages (`0` until first color glyph).
    pub fn active_color_layers(&self) -> u32 {
        self.color_pages
            .iter()
            .enumerate()
            .rev()
            .find(|(_, p)| p.is_allocated())
            .map_or(0, |(idx, _)| idx as u32 + 1)
    }

    /// Returns `true` once at least one color glyph page has been allocated.
    pub fn has_color_glyphs(&self) -> bool {
        self.color_pages.iter().any(AtlasLayerPage::is_allocated)
    }

    /// Marks every allocated page dirty so its contents re-upload after recreating a resized GPU texture.
    /// Pages whose CPU staging buffer was already released are reset and their cache entries removed.
    pub fn mark_allocated_layers_dirty(&mut self, is_color: bool) {
        let epoch = self.epoch;
        let (pages, cache) = if is_color {
            (&mut self.color_pages, &mut self.color_cache)
        } else {
            (&mut self.mask_pages, &mut self.mask_cache)
        };
        for (layer_idx, page) in pages.iter_mut().enumerate() {
            if page.mark_all_resident_dirty(epoch) {
                let layer_u32 = layer_idx as u32;
                cache.retain(|_, slot| slot.layer != layer_u32);
            }
        }
    }

    /// Total CPU backing + pending tile buffer bytes currently allocated across mask and color pages.
    pub fn allocated_cpu_bytes(&self) -> usize {
        self.mask_pages
            .iter()
            .chain(self.color_pages.iter())
            .map(AtlasLayerPage::cpu_bytes)
            .sum()
    }

    /// Advances the LRU usage epoch at the start of a frame or mid-frame flush.
    pub fn advance_epoch(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
    }

    /// Total number of cached monochrome + color glyphs currently resident across all layers.
    pub fn cached_glyph_count(&self) -> usize {
        self.mask_cache.len() + self.color_cache.len()
    }

    /// Total number of LRU layer evictions performed since creation.
    pub fn eviction_count(&self) -> u64 {
        self.evictions
    }

    /// Looks up or packs a glyph (`R8` mask or straight `RGBA8` color bitmap) into an available layer.
    pub fn try_pack_glyph(
        &mut self,
        cache_key: u64,
        w: u32,
        h: u32,
        is_color: bool,
        raw_bytes: &[u8],
    ) -> Result<GlyphSlot, AtlasPackError> {
        let target_dim = if is_color {
            self.color_dim
        } else {
            self.mask_dim
        };
        if w == 0 || h == 0 || w > target_dim.saturating_sub(4) || h > target_dim.saturating_sub(4)
        {
            return Err(AtlasPackError::InvalidOrOversized);
        }
        let key = if cache_key != 0 {
            cache_key
        } else {
            fnv1a_glyph_hash(w, h, is_color, raw_bytes)
        };
        if let Some(slot) = self.lookup_cached_slot(key, is_color) {
            return Ok(slot);
        }
        self.allocate_and_blit_slot(key, w, h, is_color, raw_bytes)
    }

    pub(crate) fn lookup_cached_slot(&mut self, key: u64, is_color: bool) -> Option<GlyphSlot> {
        if key == 0 {
            return None;
        }
        let slot = if is_color {
            *self.color_cache.get(&key)?
        } else {
            *self.mask_cache.get(&key)?
        };
        let pages = if is_color {
            &mut self.color_pages
        } else {
            &mut self.mask_pages
        };
        if let Some(p) = pages.get_mut(slot.layer as usize) {
            p.last_used_epoch = self.epoch;
        }
        Some(slot)
    }

    fn allocate_and_blit_slot(
        &mut self,
        key: u64,
        w: u32,
        h: u32,
        is_color: bool,
        raw_bytes: &[u8],
    ) -> Result<GlyphSlot, AtlasPackError> {
        let target_dim = if is_color {
            self.color_dim
        } else {
            self.mask_dim
        };
        let pages = if is_color {
            &mut self.color_pages
        } else {
            &mut self.mask_pages
        };
        for (layer_idx, page) in pages.iter_mut().enumerate() {
            let Some((gx, gy)) = page.try_allocate(w, h) else {
                continue;
            };
            page.pack_glyph_pixels((gx, gy), (w, h), is_color, raw_bytes);
            page.last_used_epoch = self.epoch;
            let inv = 1.0 / target_dim as f32;
            let slot = GlyphSlot {
                uv: [
                    gx as f32 * inv,
                    gy as f32 * inv,
                    (gx + w) as f32 * inv,
                    (gy + h) as f32 * inv,
                ],
                texel_rect: [gx as u16, gy as u16, (gx + w) as u16, (gy + h) as u16],
                layer: layer_idx as u32,
                is_color,
            };
            if is_color {
                self.color_cache.insert(key, slot);
            } else {
                self.mask_cache.insert(key, slot);
            }
            return Ok(slot);
        }
        Err(AtlasPackError::AllLayersFull)
    }

    /// Evicts and clears the least-recently-used layer in the target array, returning the evicted layer index.
    pub fn evict_oldest_page(&mut self, is_color: bool) -> u32 {
        self.epoch = self.epoch.wrapping_add(1);
        self.evictions += 1;
        let pages = if is_color {
            &mut self.color_pages
        } else {
            &mut self.mask_pages
        };
        let victim = pages
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| p.last_used_epoch)
            .map(|(i, _)| i)
            .unwrap_or(0);
        pages[victim].reset(self.epoch);
        let victim_u32 = victim as u32;
        if is_color {
            self.color_cache.retain(|_, s| s.layer != victim_u32);
        } else {
            self.mask_cache.retain(|_, s| s.layer != victim_u32);
        }
        victim_u32
    }

    /// Uploads all dirty shelf rows across both `R8` and `RGBA8` `2DArray` GPU textures.
    pub fn upload_dirty_pages(
        &mut self,
        queue: &wgpu::Queue,
        mask_tex: &wgpu::Texture,
        color_tex: &wgpu::Texture,
    ) {
        for (layer, page) in self.mask_pages.iter_mut().enumerate() {
            upload_layer_rows(queue, mask_tex, layer as u32, page);
        }
        for (layer, page) in self.color_pages.iter_mut().enumerate() {
            upload_layer_rows(queue, color_tex, layer as u32, page);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lazy_atlas_allocates_only_first_mask_page_initially() {
        let atlas = DualGlyphAtlas::new();
        assert_eq!(atlas.active_mask_layers(), 1);
        assert_eq!(atlas.active_color_layers(), 0);
        assert!(!atlas.has_color_glyphs());
        assert_eq!(
            atlas.allocated_cpu_bytes(),
            (DUAL_ATLAS_SIZE * DUAL_ATLAS_SIZE) as usize
        );
    }

    #[test]
    fn lazy_color_atlas_grows_only_on_first_color_glyph() {
        let mut atlas = DualGlyphAtlas::with_layer_caps(2, 2);
        let rgba = [255_u8; 4 * 4 * 4];
        let slot = atlas
            .try_pack_glyph(11, 4, 4, true, &rgba)
            .expect("pack first color glyph");
        assert!(slot.is_color);
        assert_eq!(slot.layer, 0);
        assert!(atlas.has_color_glyphs());
        assert_eq!(atlas.active_color_layers(), 1);
        assert_eq!(
            atlas.allocated_cpu_bytes(),
            (DUAL_ATLAS_SIZE * DUAL_ATLAS_SIZE * 5) as usize
        );
    }

    #[test]
    fn mark_allocated_layers_dirty_invalidates_gpu_resident_and_keeps_cpu_staging() {
        let mut atlas = DualGlyphAtlas::with_layer_caps(2, 1);
        let mask = [255_u8; 4 * 4];
        let slot = atlas
            .try_pack_glyph(77, 4, 4, false, &mask)
            .expect("pack mask glyph");
        assert_eq!(slot.layer, 0);
        assert_eq!(atlas.cached_glyph_count(), 1);

        atlas.mark_allocated_layers_dirty(false);
        assert_eq!(atlas.cached_glyph_count(), 1);
        assert!(atlas.mask_pages[0].is_cpu_staging_with_pixels());

        atlas.mask_pages[0].simulate_gpu_resident_for_test();
        atlas.mark_allocated_layers_dirty(false);
        assert_eq!(atlas.cached_glyph_count(), 0);
        assert!(atlas.mask_pages[0].is_cpu_staging_with_pixels());
    }
}
