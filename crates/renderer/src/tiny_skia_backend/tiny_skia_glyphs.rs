//! Glyph blitting and premultiplied alpha blending for `TinySkiaRenderer`.

use krui_scene::{DecodedGlyphBitmap, DeferredGlyphSource, PositionedGlyph};
use krui_style::{Affine2, Color, LayoutRect};
use std::collections::HashMap;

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
}

fn compute_clip_pixel_bounds(
    pw: i32,
    ph: i32,
    clip: Option<LayoutRect>,
    scale: f32,
) -> (i32, i32, i32, i32) {
    if let Some(c) = clip {
        let x0 = (c.x * scale).floor() as i32;
        let y0 = (c.y * scale).floor() as i32;
        let x1 = ((c.x + c.width) * scale).ceil() as i32;
        let y1 = ((c.y + c.height) * scale).ceil() as i32;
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

const MAX_GLYPH_CACHE_ENTRIES: usize = 2048;
const MAX_GLYPH_CACHE_BYTES: usize = 8 * 1024 * 1024;

/// Bounded LRU cache of rasterized deferred glyphs across calls and frames in `TinySkiaRenderer`.
#[derive(Default)]
pub(super) struct SkiaGlyphCache {
    entries: HashMap<u64, (u64, DecodedGlyphBitmap)>,
    tick: u64,
    total_bytes: usize,
}

impl SkiaGlyphCache {
    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    fn get_or_insert(
        &mut self,
        glyph_idx: usize,
        cache_key: u64,
        glyph_source: Option<&dyn DeferredGlyphSource>,
    ) -> Option<(&[u8], Option<&[u8]>)> {
        self.tick = self.tick.wrapping_add(1);
        if !self.entries.contains_key(&cache_key) {
            let decoded = glyph_source?.resolve_glyph(glyph_idx, cache_key)?;
            let bytes =
                decoded.alpha_mask.len() + decoded.color_rgba.as_ref().map_or(0, |b| b.len());
            if bytes > MAX_GLYPH_CACHE_BYTES {
                return None;
            }
            while self.entries.len() >= MAX_GLYPH_CACHE_ENTRIES
                || self.total_bytes.saturating_add(bytes) > MAX_GLYPH_CACHE_BYTES
            {
                let Some((&victim, _)) = self.entries.iter().min_by_key(|(_, (t, _))| *t) else {
                    break;
                };
                if let Some((_, old)) = self.entries.remove(&victim) {
                    let old_b =
                        old.alpha_mask.len() + old.color_rgba.as_ref().map_or(0, |b| b.len());
                    self.total_bytes = self.total_bytes.saturating_sub(old_b);
                }
            }
            self.total_bytes = self.total_bytes.saturating_add(bytes);
            self.entries.insert(cache_key, (self.tick, decoded));
        } else if let Some((t, _)) = self.entries.get_mut(&cache_key) {
            *t = self.tick;
        }
        self.entries
            .get(&cache_key)
            .map(|(_, b)| (b.alpha_mask.as_ref(), b.color_rgba.as_deref()))
    }
}

pub(super) fn rasterize_glyphs_skia(
    pixmap: &mut tiny_skia::Pixmap,
    glyph_cache: &mut SkiaGlyphCache,
    params: GlyphBlitParams<'_>,
    run: GlyphRun<'_>,
) {
    let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
    let bounds = compute_clip_pixel_bounds(pw, ph, params.clip, params.scale);
    let clip_box = ClipPixelBounds {
        x0: bounds.0,
        y0: bounds.1,
        x1: bounds.2,
        y1: bounds.3,
    };
    if clip_box.x1 <= clip_box.x0 || clip_box.y1 <= clip_box.y0 {
        return;
    }
    let pixels = pixmap.data_mut();
    if params.transform.is_pure_translation() {
        blit_translated_glyphs(pixels, pw, clip_box, glyph_cache, &params, run);
    } else {
        blit_affine_glyphs(pixels, pw, clip_box, glyph_cache, &params, run);
    }
}

#[inline]
fn adjust_mask_glyph_coverage(cov: f32, fg: Color) -> f32 {
    if cov <= 0.0 || cov >= 1.0 {
        return cov;
    }
    let luma = ((0.2126 * fg.r as f32 + 0.7152 * fg.g as f32 + 0.0722 * fg.b as f32) / 255.0)
        .clamp(0.0, 1.0);
    let gamma_exp = 1.25 + (0.60 - 1.25) * luma;
    cov.powf(gamma_exp)
}

fn sample_glyph_pixel(
    (alpha_mask, color_rgba, glyph_color): (&[u8], Option<&[u8]>, Option<Color>),
    pixel_idx: usize,
    default_fg: Color,
    opacity: f32,
) -> Option<(Color, f32)> {
    if let Some(rgba) = color_rgba {
        let base = pixel_idx * 4;
        let px = rgba.get(base..base + 4)?;
        if px[3] == 0 {
            return None;
        }
        let src = Color {
            r: px[0],
            g: px[1],
            b: px[2],
            a: 255,
        };
        Some((src, (px[3] as f32 / 255.0) * opacity))
    } else {
        let cov = alpha_mask.get(pixel_idx).copied().unwrap_or(0);
        if cov == 0 {
            return None;
        }
        let fg = glyph_color.unwrap_or(default_fg);
        let adj_cov = adjust_mask_glyph_coverage(cov as f32 / 255.0, fg);
        let alpha = adj_cov * (fg.a as f32 / 255.0) * opacity;
        Some((fg, alpha))
    }
}

#[derive(Clone, Copy)]
struct ClipPixelBounds {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

struct GlyphPixelSample<'a> {
    px: i32,
    py: i32,
    alpha_mask: &'a [u8],
    color_rgba: Option<&'a [u8]>,
    glyph_color: Option<Color>,
    idx: usize,
}

fn blit_translated_glyphs(
    pixels: &mut [u8],
    pw: i32,
    clip_box: ClipPixelBounds,
    glyph_cache: &mut SkiaGlyphCache,
    params: &GlyphBlitParams<'_>,
    run: GlyphRun<'_>,
) {
    let ClipPixelBounds {
        x0: clip_x0,
        y0: clip_y0,
        x1: clip_x1,
        y1: clip_y1,
    } = clip_box;
    let ox = params.origin_x + params.transform.tx;
    let oy = params.origin_y + params.transform.ty;
    if !ox.is_finite() || !oy.is_finite() {
        return;
    }
    let ox_phys = (ox * params.scale).round() as i32;
    let oy_phys = (oy * params.scale).round() as i32;
    for (glyph_idx, g) in run.glyphs.iter().enumerate() {
        if g.width == 0 || g.height == 0 {
            continue;
        }
        if !g.x.is_finite() || !g.y.is_finite() {
            continue;
        }
        let gx = ox_phys + (g.x * params.scale).round() as i32;
        let gy = oy_phys + (g.y * params.scale).round() as i32;
        let row_start = clip_y0.saturating_sub(gy).clamp(0, g.height as i32);
        let row_end = clip_y1.saturating_sub(gy).clamp(0, g.height as i32);
        let col_start = clip_x0.saturating_sub(gx).clamp(0, g.width as i32);
        let col_end = clip_x1.saturating_sub(gx).clamp(0, g.width as i32);
        if row_start >= row_end || col_start >= col_end {
            continue;
        }
        let Some((alpha, rgba)) = glyph_cache.get_or_insert(glyph_idx, g.cache_key, run.source)
        else {
            continue;
        };
        for row in row_start..row_end {
            let py = gy + row;
            let row_base = (row as u32 * g.width) as usize;
            for col in col_start..col_end {
                let idx = row_base + col as usize;
                blend_clipped_glyph_px(
                    pixels,
                    pw,
                    GlyphPixelSample {
                        px: gx + col,
                        py,
                        alpha_mask: alpha,
                        color_rgba: rgba,
                        glyph_color: g.glyph_color,
                        idx,
                    },
                    params,
                );
            }
        }
    }
}

fn blit_affine_glyphs(
    pixels: &mut [u8],
    pw: i32,
    clip_box: ClipPixelBounds,
    glyph_cache: &mut SkiaGlyphCache,
    params: &GlyphBlitParams<'_>,
    run: GlyphRun<'_>,
) {
    let ClipPixelBounds {
        x0: clip_x0,
        y0: clip_y0,
        x1: clip_x1,
        y1: clip_y1,
    } = clip_box;
    let eff_tx = Affine2::scale(params.scale, params.scale) * params.transform;
    let Some(inv) = eff_tx.inverse() else {
        return;
    };
    for (glyph_idx, g) in run.glyphs.iter().enumerate() {
        if g.width == 0 || g.height == 0 {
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
        let Some((alpha, rgba)) = glyph_cache.get_or_insert(glyph_idx, g.cache_key, run.source)
        else {
            continue;
        };

        for py in min_y..max_y {
            for px in min_x..max_x {
                let (ux, uy) = inv.transform_point(px as f32 + 0.5, py as f32 + 0.5);
                let col = ((ux - lx) * params.scale).floor() as i32;
                let row = ((uy - ly) * params.scale).floor() as i32;
                if col >= 0 && col < g.width as i32 && row >= 0 && row < g.height as i32 {
                    let idx = (row as u32 * g.width + col as u32) as usize;
                    blend_clipped_glyph_px(
                        pixels,
                        pw,
                        GlyphPixelSample {
                            px,
                            py,
                            alpha_mask: alpha,
                            color_rgba: rgba,
                            glyph_color: g.glyph_color,
                            idx,
                        },
                        params,
                    );
                }
            }
        }
    }
}

fn blend_clipped_glyph_px(
    pixels: &mut [u8],
    pw: i32,
    sample: GlyphPixelSample<'_>,
    params: &GlyphBlitParams<'_>,
) {
    let GlyphPixelSample {
        px,
        py,
        alpha_mask,
        color_rgba,
        glyph_color,
        idx,
    } = sample;
    let Some((src, alpha)) = sample_glyph_pixel(
        (alpha_mask, color_rgba, glyph_color),
        idx,
        params.color,
        params.opacity,
    ) else {
        return;
    };
    let mask_cov = params
        .clip_mask
        .and_then(|m| m.get((py * pw + px) as usize))
        .map_or(1.0, |&v| v as f32 / 255.0);
    if mask_cov > 0.0 {
        let dst_idx = ((py * pw + px) * 4) as usize;
        blend_premultiplied_rgba(&mut pixels[dst_idx..dst_idx + 4], src, alpha * mask_cov);
    }
}

#[inline]
fn blend_premultiplied_rgba(dst: &mut [u8], src: Color, alpha: f32) {
    let sa_u8 = (alpha.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    if sa_u8 == 0 {
        return;
    }
    if sa_u8 == 255 {
        dst[0] = src.r;
        dst[1] = src.g;
        dst[2] = src.b;
        dst[3] = 255;
        return;
    }
    let inv = 255 - sa_u8;
    dst[0] =
        (((src.r as u32 * sa_u8 + 127) / 255) + ((dst[0] as u32 * inv + 127) / 255)).min(255) as u8;
    dst[1] =
        (((src.g as u32 * sa_u8 + 127) / 255) + ((dst[1] as u32 * inv + 127) / 255)).min(255) as u8;
    dst[2] =
        (((src.b as u32 * sa_u8 + 127) / 255) + ((dst[2] as u32 * inv + 127) / 255)).min(255) as u8;
    dst[3] = (sa_u8 + ((dst[3] as u32 * inv + 127) / 255)).min(255) as u8;
}
