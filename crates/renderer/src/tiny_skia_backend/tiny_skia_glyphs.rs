//! Glyph blitting and premultiplied alpha blending for `TinySkiaRenderer`.

use krui_scene::{DecodedGlyphBitmap, DeferredGlyphSource, GlyphResolve, PositionedGlyph};
use krui_style::{Affine2, Color, LayoutRect};
use krui_ui_types::DamageRect;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::sync::OnceLock;

const FX_SEED: u64 = 0x517cc1b727220a95;

#[derive(Default)]
struct FxHasher(u64);

impl Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        let (chunks, rem) = bytes.as_chunks::<8>();
        for c in chunks {
            h = (h.rotate_left(5) ^ u64::from_ne_bytes(*c)).wrapping_mul(FX_SEED);
        }
        for &b in rem {
            h = (h.rotate_left(5) ^ u64::from(b)).wrapping_mul(FX_SEED);
        }
        self.0 = h;
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(FX_SEED);
    }
}

#[derive(Clone, Copy, Default)]
struct FxBuildHasher;

impl BuildHasher for FxBuildHasher {
    type Hasher = FxHasher;

    #[inline]
    fn build_hasher(&self) -> Self::Hasher {
        FxHasher(0)
    }
}

pub(super) fn glyph_gamma_lut() -> &'static [[u8; 256]; 64] {
    static LUT: OnceLock<[[u8; 256]; 64]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [[0_u8; 256]; 64];
        for (bucket, row) in table.iter_mut().enumerate() {
            let luma = ((bucket as f32 + 0.5) / 64.0).clamp(0.0, 1.0);
            let gamma_exp = 1.25 + (0.60 - 1.25) * luma;
            row[0] = 0;
            for (cov, out) in row.iter_mut().enumerate().skip(1) {
                let adj = if cov == 255 {
                    1.0
                } else {
                    (cov as f32 / 255.0).powf(gamma_exp)
                };
                *out = (adj * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        table
    })
}

#[inline]
fn build_effective_alpha_lut(fg: Color, opacity: f32) -> [u8; 256] {
    let luma = ((0.2126 * fg.r as f32 + 0.7152 * fg.g as f32 + 0.0722 * fg.b as f32) / 255.0)
        .clamp(0.0, 1.0);
    let bucket = ((luma * 64.0) as usize).min(63);
    let gamma_row = &glyph_gamma_lut()[bucket];
    let alpha_op_256 = ((fg.a as f32 / 255.0) * opacity.clamp(0.0, 1.0) * 256.0).round() as u32;
    let mut lut = [0_u8; 256];
    for i in 1..256 {
        lut[i] = ((u32::from(gamma_row[i]) * alpha_op_256 + 128) >> 8).min(255) as u8;
    }
    lut
}

/// Per-frame deferred glyph rasterization budget and pending-damage accumulator (I1).
#[derive(Clone, Debug)]
pub(super) struct GlyphBudgetState {
    pub(super) budget: u32,
    pub(super) rastered: u32,
    pub(super) pending: bool,
    pub(super) pending_damage: Vec<DamageRect>,
}

impl Default for GlyphBudgetState {
    fn default() -> Self {
        Self {
            budget: krui_scene::DEFAULT_GLYPH_RASTER_BUDGET,
            rastered: 0,
            pending: false,
            pending_damage: Vec::new(),
        }
    }
}

impl GlyphBudgetState {
    pub(super) fn begin_frame(&mut self) {
        self.rastered = 0;
        self.pending = false;
        self.pending_damage.clear();
    }
}

pub(super) enum SkiaGlyphLookup<'a> {
    Hit(&'a [u8], Option<&'a [u8]>),
    Pending,
    Missing,
}

struct GlyphTarget<'a> {
    pixels: &'a mut [u8],
    pw: i32,
    vp_size: (u32, u32),
    clip_box: ClipPixelBounds,
}

#[derive(Clone, Copy)]
pub(super) struct GlyphRun<'a> {
    pub glyphs: &'a [PositionedGlyph],
    pub source: Option<&'a dyn DeferredGlyphSource>,
}

pub(super) struct GlyphBlitParams<'a> {
    pub origin_x: f32,
    pub origin_y: f32,
    pub clip: Option<LayoutRect>,
    pub clip_mask: Option<&'a [u8]>,
    pub transform: Affine2,
    pub scale: f32,
    pub opacity: f32,
    pub color: Color,
    pub tile_origin: (i32, i32),
    pub full_vp: (u32, u32),
}

fn compute_clip_pixel_bounds(
    pw: i32,
    ph: i32,
    clip: Option<LayoutRect>,
    scale: f32,
    tile_origin: (i32, i32),
) -> (i32, i32, i32, i32) {
    if let Some(c) = clip {
        let x0 = ((c.x * scale).floor() as i32).saturating_sub(tile_origin.0);
        let y0 = ((c.y * scale).floor() as i32).saturating_sub(tile_origin.1);
        let x1 = (((c.x + c.width) * scale).ceil() as i32).saturating_sub(tile_origin.0);
        let y1 = (((c.y + c.height) * scale).ceil() as i32).saturating_sub(tile_origin.1);
        (
            x0.clamp(0, pw),
            y0.clamp(0, ph),
            x1.clamp(0, pw),
            y1.clamp(0, ph),
        )
    } else {
        (0, 0, pw, ph)
    }
}

pub(super) const MAX_GLYPH_CACHE_ENTRIES: usize = 2048;
const MAX_GLYPH_CACHE_BYTES: usize = 8 * 1024 * 1024;

struct GlyphCacheSlot {
    key: u64,
    bytes: usize,
    second_chance: bool,
    bitmap: DecodedGlyphBitmap,
}

/// Bounded O(1)-amortized clock-LRU cache of rasterized deferred glyphs in `TinySkiaRenderer`.
#[derive(Default)]
pub(super) struct SkiaGlyphCache {
    slots: Vec<Option<GlyphCacheSlot>>,
    free_slots: Vec<usize>,
    index: HashMap<u64, usize, FxBuildHasher>,
    clock_hand: usize,
    total_bytes: usize,
}

impl SkiaGlyphCache {
    fn evict_one_clock(&mut self) -> bool {
        let len = self.slots.len();
        if len == 0 {
            return false;
        }
        let max_steps = len.saturating_mul(2);
        for _ in 0..max_steps {
            let idx = self.clock_hand % len;
            self.clock_hand = idx + 1;
            let Some(slot) = self.slots[idx].as_mut() else {
                continue;
            };
            if slot.second_chance {
                slot.second_chance = false;
                continue;
            }
            let key = slot.key;
            let bytes = slot.bytes;
            self.slots[idx] = None;
            self.index.remove(&key);
            self.total_bytes = self.total_bytes.saturating_sub(bytes);
            self.free_slots.push(idx);
            return true;
        }
        false
    }

    pub(super) fn get_or_insert(
        &mut self,
        glyph_idx: usize,
        cache_key: u64,
        glyph_source: Option<&dyn DeferredGlyphSource>,
        budget: &mut GlyphBudgetState,
    ) -> SkiaGlyphLookup<'_> {
        let slot_idx = if let Some(&idx) = self.index.get(&cache_key) {
            if let Some(slot) = self.slots[idx].as_mut() {
                slot.second_chance = true;
            }
            idx
        } else {
            let Some(src) = glyph_source else {
                return SkiaGlyphLookup::Missing;
            };
            if budget.rastered >= budget.budget {
                budget.pending = true;
                return SkiaGlyphLookup::Pending;
            }
            let decoded = match src.resolve_glyph(glyph_idx, cache_key) {
                GlyphResolve::Ready(b) => b,
                GlyphResolve::Pending => {
                    budget.pending = true;
                    return SkiaGlyphLookup::Pending;
                }
                GlyphResolve::Missing => return SkiaGlyphLookup::Missing,
            };
            budget.rastered = budget.rastered.saturating_add(1);
            crate::hot_path_counters::record_glyph_raster();
            let bytes = decoded
                .alpha_mask
                .len()
                .saturating_add(decoded.color_rgba.as_ref().map_or(0, |b| b.len()));
            if bytes > MAX_GLYPH_CACHE_BYTES {
                return SkiaGlyphLookup::Missing;
            }
            while self.index.len() >= MAX_GLYPH_CACHE_ENTRIES
                || self.total_bytes.saturating_add(bytes) > MAX_GLYPH_CACHE_BYTES
            {
                if !self.evict_one_clock() {
                    break;
                }
            }
            let entry = GlyphCacheSlot {
                key: cache_key,
                bytes,
                second_chance: true,
                bitmap: decoded,
            };
            let idx = if let Some(free) = self.free_slots.pop() {
                self.slots[free] = Some(entry);
                free
            } else {
                let idx = self.slots.len();
                self.slots.push(Some(entry));
                idx
            };
            self.total_bytes = self.total_bytes.saturating_add(bytes);
            self.index.insert(cache_key, idx);
            idx
        };
        match self.slots[slot_idx].as_ref() {
            Some(s) => {
                SkiaGlyphLookup::Hit(s.bitmap.alpha_mask.as_ref(), s.bitmap.color_rgba.as_deref())
            }
            None => SkiaGlyphLookup::Missing,
        }
    }
}

pub(super) fn rasterize_glyphs_skia(
    pixmap: &mut tiny_skia::Pixmap,
    glyph_cache: &mut SkiaGlyphCache,
    budget: &mut GlyphBudgetState,
    params: GlyphBlitParams<'_>,
    run: GlyphRun<'_>,
) {
    if !params.opacity.is_finite() || params.opacity <= 0.0 {
        return;
    }
    let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
    let bounds = compute_clip_pixel_bounds(pw, ph, params.clip, params.scale, params.tile_origin);
    let clip_box = ClipPixelBounds {
        x0: bounds.0,
        y0: bounds.1,
        x1: bounds.2,
        y1: bounds.3,
    };
    if clip_box.x1 <= clip_box.x0 || clip_box.y1 <= clip_box.y0 {
        return;
    }
    let target = GlyphTarget {
        pixels: pixmap.data_mut(),
        pw,
        vp_size: params.full_vp,
        clip_box,
    };
    if params.transform.is_pure_translation() {
        blit_translated_glyphs(target, glyph_cache, budget, &params, run);
    } else {
        blit_affine_glyphs(target, glyph_cache, budget, &params, run);
    }
}

fn record_pending_run_damage(
    budget: &mut GlyphBudgetState,
    params: &GlyphBlitParams<'_>,
    run: GlyphRun<'_>,
    vp_size: (u32, u32),
) {
    let Some(local_rect) = crate::damage_expand::glyph_batch_bounds(
        params.origin_x,
        params.origin_y,
        run.glyphs,
        params.scale,
    ) else {
        return;
    };
    let px = crate::damage_expand::transform_padded_bounds_px(
        local_rect,
        0.0,
        params.transform,
        2.0,
        vp_size,
        params.scale,
    );
    let clamped = match params.clip {
        Some(c) => {
            let clip_px = crate::damage_expand::transform_padded_bounds_px(
                c,
                0.0,
                Affine2::IDENTITY,
                1.0,
                vp_size,
                params.scale,
            );
            let x0 = px.x.max(clip_px.x);
            let y0 = px.y.max(clip_px.y);
            let x1 =
                px.x.saturating_add(px.width)
                    .min(clip_px.x.saturating_add(clip_px.width));
            let y1 =
                px.y.saturating_add(px.height)
                    .min(clip_px.y.saturating_add(clip_px.height));
            DamageRect::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
        }
        None => px,
    };
    crate::accumulate_pending_damage(
        &mut budget.pending_damage,
        clamped.clamp_to(vp_size.0, vp_size.1),
    );
}

#[derive(Clone, Copy)]
struct ClipPixelBounds {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

#[derive(Clone, Copy)]
struct GlyphMaskSpan {
    gx: i32,
    gy: i32,
    gw: u32,
    row_start: i32,
    row_end: i32,
    col_start: i32,
    col_end: i32,
}

#[inline]
fn mask_alpha_u8(clip_mask: Option<&[u8]>, idx: usize, sa: u8) -> u32 {
    if sa == 0 {
        return 0;
    }
    match clip_mask.and_then(|m| m.get(idx)) {
        None => u32::from(sa),
        Some(&255) => u32::from(sa),
        Some(&0) => 0,
        Some(&m) => ((u32::from(sa) * u32::from(m) + 127) / 255).min(255),
    }
}

fn blit_mask_glyph_span(
    (pixels, pw): (&mut [u8], i32),
    alpha: &[u8],
    lut: &[u8; 256],
    fg: Color,
    span: GlyphMaskSpan,
    clip_mask: Option<&[u8]>,
) {
    let GlyphMaskSpan {
        gx,
        gy,
        gw,
        row_start,
        row_end,
        col_start,
        col_end,
    } = span;
    match clip_mask {
        None => {
            for row in row_start..row_end {
                let row_base = (gy + row) as usize * pw as usize;
                for col in col_start..col_end {
                    let Some(&cov) = glyph_src_index(row, col, gw).and_then(|i| alpha.get(i))
                    else {
                        continue;
                    };
                    let sa = u32::from(lut[cov as usize]);
                    if sa == 0 {
                        continue;
                    }
                    let d = (row_base + (gx + col) as usize) * 4;
                    if let Ok(dst) = <&mut [u8; 4]>::try_from(&mut pixels[d..d + 4]) {
                        blend_premul_swar(dst, fg.r.into(), fg.g.into(), fg.b.into(), sa);
                    }
                }
            }
        }
        Some(mask) => {
            for row in row_start..row_end {
                let row_base = (gy + row) as usize * pw as usize;
                for col in col_start..col_end {
                    let Some(&cov) = glyph_src_index(row, col, gw).and_then(|i| alpha.get(i))
                    else {
                        continue;
                    };
                    let px_idx = row_base + (gx + col) as usize;
                    let sa = mask_alpha_u8(Some(mask), px_idx, lut[cov as usize]);
                    if sa == 0 {
                        continue;
                    }
                    let d = px_idx * 4;
                    if let Ok(dst) = <&mut [u8; 4]>::try_from(&mut pixels[d..d + 4]) {
                        blend_premul_swar(dst, fg.r.into(), fg.g.into(), fg.b.into(), sa);
                    }
                }
            }
        }
    }
}

fn blit_color_glyph_span(
    pixels: &mut [u8],
    pw: i32,
    rgba: &[u8],
    opacity_256: u32,
    span: GlyphMaskSpan,
    clip_mask: Option<&[u8]>,
) {
    let GlyphMaskSpan {
        gx,
        gy,
        gw,
        row_start,
        row_end,
        col_start,
        col_end,
    } = span;
    for row in row_start..row_end {
        let row_base = (gy + row) as usize * pw as usize;
        for col in col_start..col_end {
            let Some(s) = glyph_src_index(row, col, gw).and_then(|i| i.checked_mul(4)) else {
                continue;
            };
            let Some(px) = rgba.get(s..s + 4) else {
                continue;
            };
            if px[3] == 0 {
                continue;
            }
            let raw_sa = ((u32::from(px[3]) * opacity_256 + 128) >> 8).min(255) as u8;
            let px_idx = row_base + (gx + col) as usize;
            let sa = mask_alpha_u8(clip_mask, px_idx, raw_sa);
            if sa == 0 {
                continue;
            }
            let d = px_idx * 4;
            if let Ok(dst) = <&mut [u8; 4]>::try_from(&mut pixels[d..d + 4]) {
                blend_premul_swar(dst, px[0].into(), px[1].into(), px[2].into(), sa);
            }
        }
    }
}

fn blit_translated_glyphs(
    target: GlyphTarget<'_>,
    glyph_cache: &mut SkiaGlyphCache,
    budget: &mut GlyphBudgetState,
    params: &GlyphBlitParams<'_>,
    run: GlyphRun<'_>,
) {
    let GlyphTarget {
        pixels,
        pw,
        vp_size,
        clip_box:
            ClipPixelBounds {
                x0: clip_x0,
                y0: clip_y0,
                x1: clip_x1,
                y1: clip_y1,
            },
    } = target;
    let (ox, oy) = (
        params.origin_x + params.transform.tx,
        params.origin_y + params.transform.ty,
    );
    if !ox.is_finite() || !oy.is_finite() {
        return;
    }
    let opacity_256 = (params.opacity.clamp(0.0, 1.0) * 256.0).round() as u32;
    let mut cached_fg = params.color;
    let mut cached_lut = build_effective_alpha_lut(cached_fg, params.opacity);
    let mut run_marked_pending = false;
    for (glyph_idx, g) in run.glyphs.iter().enumerate() {
        if g.width == 0
            || g.height == 0
            || g.width > i32::MAX as u32
            || g.height > i32::MAX as u32
            || !g.x.is_finite()
            || !g.y.is_finite()
        {
            continue;
        }
        let gx_f =
            ((ox as f64 + g.x as f64) * params.scale as f64).round() - params.tile_origin.0 as f64;
        let gy_f =
            ((oy as f64 + g.y as f64) * params.scale as f64).round() - params.tile_origin.1 as f64;
        if !(gx_f < clip_x1 as f64
            && gy_f < clip_y1 as f64
            && gx_f + g.width as f64 > clip_x0 as f64
            && gy_f + g.height as f64 > clip_y0 as f64)
        {
            continue;
        }
        let (gx, gy) = (gx_f as i32, gy_f as i32);
        let row_start = clip_y0.saturating_sub(gy).clamp(0, g.height as i32);
        let row_end = clip_y1.saturating_sub(gy).clamp(0, g.height as i32);
        let col_start = clip_x0.saturating_sub(gx).clamp(0, g.width as i32);
        let col_end = clip_x1.saturating_sub(gx).clamp(0, g.width as i32);
        if row_start >= row_end || col_start >= col_end {
            continue;
        }
        let (alpha, rgba) =
            match glyph_cache.get_or_insert(glyph_idx, g.cache_key, run.source, budget) {
                SkiaGlyphLookup::Hit(a, r) => (a, r),
                SkiaGlyphLookup::Pending => {
                    if !run_marked_pending {
                        run_marked_pending = true;
                        record_pending_run_damage(budget, params, run, vp_size);
                    }
                    continue;
                }
                SkiaGlyphLookup::Missing => continue,
            };
        let span = GlyphMaskSpan {
            gx,
            gy,
            gw: g.width,
            row_start,
            row_end,
            col_start,
            col_end,
        };
        if let Some(color_rgba) = rgba {
            blit_color_glyph_span(pixels, pw, color_rgba, opacity_256, span, params.clip_mask);
        } else {
            let fg = g.glyph_color.unwrap_or(params.color);
            if fg != cached_fg {
                cached_fg = fg;
                cached_lut = build_effective_alpha_lut(fg, params.opacity);
            }
            blit_mask_glyph_span((pixels, pw), alpha, &cached_lut, fg, span, params.clip_mask);
        }
    }
}

#[inline]
fn glyph_src_index(row: i32, col: i32, width: u32) -> Option<usize> {
    let col = usize::try_from(col).ok()?;
    usize::try_from(row)
        .ok()
        .and_then(|r| r.checked_mul(width as usize))
        .and_then(|b| b.checked_add(col))
}

fn blit_affine_glyphs(
    target: GlyphTarget<'_>,
    glyph_cache: &mut SkiaGlyphCache,
    budget: &mut GlyphBudgetState,
    params: &GlyphBlitParams<'_>,
    run: GlyphRun<'_>,
) {
    let GlyphTarget {
        pixels,
        pw,
        vp_size,
        clip_box:
            ClipPixelBounds {
                x0: clip_x0,
                y0: clip_y0,
                x1: clip_x1,
                y1: clip_y1,
            },
    } = target;
    let eff_tx = Affine2::translation(
        -(params.tile_origin.0 as f32),
        -(params.tile_origin.1 as f32),
    ) * Affine2::scale(params.scale, params.scale)
        * params.transform;
    let Some(inv) = eff_tx.inverse() else {
        return;
    };
    let opacity_256 = (params.opacity.clamp(0.0, 1.0) * 256.0).round() as u32;
    let mut cached_fg = params.color;
    let mut cached_lut = build_effective_alpha_lut(cached_fg, params.opacity);
    let mut run_marked_pending = false;
    for (glyph_idx, g) in run.glyphs.iter().enumerate() {
        if g.width == 0
            || g.height == 0
            || g.width > i32::MAX as u32
            || g.height > i32::MAX as u32
            || !g.x.is_finite()
            || !g.y.is_finite()
        {
            continue;
        }
        let (lx, ly) = (params.origin_x + g.x, params.origin_y + g.y);
        let (gw, gh) = (
            g.width as f32 / params.scale,
            g.height as f32 / params.scale,
        );
        let (x0, y0) = eff_tx.transform_point(lx, ly);
        let (x1, y1) = eff_tx.transform_point(lx + gw, ly);
        let (x2, y2) = eff_tx.transform_point(lx + gw, ly + gh);
        let (x3, y3) = eff_tx.transform_point(lx, ly + gh);
        if ![lx, ly, x0, y0, x1, y1, x2, y2, x3, y3]
            .into_iter()
            .all(f32::is_finite)
        {
            continue;
        }
        let min_x = (x0.min(x1).min(x2).min(x3).floor() as i32).max(clip_x0);
        let max_x = (x0.max(x1).max(x2).max(x3).ceil() as i32).min(clip_x1);
        let min_y = (y0.min(y1).min(y2).min(y3).floor() as i32).max(clip_y0);
        let max_y = (y0.max(y1).max(y2).max(y3).ceil() as i32).min(clip_y1);
        if min_x >= max_x || min_y >= max_y {
            continue;
        }
        let (alpha, rgba) =
            match glyph_cache.get_or_insert(glyph_idx, g.cache_key, run.source, budget) {
                SkiaGlyphLookup::Hit(a, r) => (a, r),
                SkiaGlyphLookup::Pending => {
                    if !run_marked_pending {
                        run_marked_pending = true;
                        record_pending_run_damage(budget, params, run, vp_size);
                    }
                    continue;
                }
                SkiaGlyphLookup::Missing => continue,
            };
        let fg = g.glyph_color.unwrap_or(params.color);
        if rgba.is_none() && fg != cached_fg {
            cached_fg = fg;
            cached_lut = build_effective_alpha_lut(fg, params.opacity);
        }
        for py in min_y..max_y {
            for px in min_x..max_x {
                let (ux, uy) = inv.transform_point(px as f32 + 0.5, py as f32 + 0.5);
                let col = ((ux - lx) * params.scale).floor() as i32;
                let row = ((uy - ly) * params.scale).floor() as i32;
                if col < 0 || col >= g.width as i32 || row < 0 || row >= g.height as i32 {
                    continue;
                }
                let Some(src_idx) = glyph_src_index(row, col, g.width) else {
                    continue;
                };
                let (src, raw_sa) = if let Some(color_rgba) = rgba {
                    let Some(s) = src_idx.checked_mul(4) else {
                        continue;
                    };
                    let Some(cpx) = color_rgba.get(s..s + 4) else {
                        continue;
                    };
                    if cpx[3] == 0 {
                        continue;
                    }
                    (
                        (u32::from(cpx[0]), u32::from(cpx[1]), u32::from(cpx[2])),
                        ((u32::from(cpx[3]) * opacity_256 + 128) >> 8).min(255) as u8,
                    )
                } else {
                    let cov = alpha.get(src_idx).copied().unwrap_or(0);
                    if cov == 0 {
                        continue;
                    }
                    (
                        (u32::from(fg.r), u32::from(fg.g), u32::from(fg.b)),
                        cached_lut[cov as usize],
                    )
                };
                let dst_px = py as usize * pw as usize + px as usize;
                let sa = mask_alpha_u8(params.clip_mask, dst_px, raw_sa);
                if sa == 0 {
                    continue;
                }
                let d = dst_px * 4;
                if let Ok(dst) = <&mut [u8; 4]>::try_from(&mut pixels[d..d + 4]) {
                    blend_premul_swar(dst, src.0, src.1, src.2, sa);
                }
            }
        }
    }
}

/// Safe SWAR `u64` premultiplied source-over blend matching `(x * s + 127) / 255` with zero divisions.
#[inline(always)]
pub(super) fn blend_premul_swar(dst: &mut [u8; 4], src_r: u32, src_g: u32, src_b: u32, sa: u32) {
    if sa == 0 {
        return;
    }
    if sa == 255 {
        *dst = [src_r as u8, src_g as u8, src_b as u8, 255];
        return;
    }
    const MASK_LO: u64 = 0x00FF_00FF_00FF_00FF;
    const BIAS: u64 = 0x0080_0080_0080_0080;
    let sa64 = u64::from(sa);
    let inv = u64::from(255 - sa);
    let s_rgb = (u64::from(src_b) << 32) | (u64::from(src_g) << 16) | u64::from(src_r);
    let sp = s_rgb * sa64 + BIAS;
    let sp_pm = ((sp + ((sp >> 8) & MASK_LO)) >> 8) & MASK_LO;
    let sp_full = (sa64 << 48) | sp_pm;
    let d_raw = (u64::from(dst[3]) << 48)
        | (u64::from(dst[2]) << 32)
        | (u64::from(dst[1]) << 16)
        | u64::from(dst[0]);
    let dp = d_raw * inv + BIAS;
    let dp_pm = ((dp + ((dp >> 8) & MASK_LO)) >> 8) & MASK_LO;
    let out = sp_full + dp_pm;
    *dst = [
        out as u8,
        (out >> 16) as u8,
        (out >> 32) as u8,
        (out >> 48) as u8,
    ];
}

#[cfg(test)]
impl SkiaGlyphCache {
    pub(super) fn entry_count(&self) -> usize {
        self.index.len()
    }
}
