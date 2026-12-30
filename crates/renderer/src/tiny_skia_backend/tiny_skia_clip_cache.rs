//! Reusable `ClipMaskCache` with dirty-row clearing and interior-unclipped bounding checks
//! for `TinySkiaRenderer`.

use super::tiny_skia_prim::build_skia_round_rect_4;
use crate::radii::effective_radii_4;
use krui_style::LayoutRect;

const MAX_CACHED_CLIP_MASKS: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
struct ClipMaskKey {
    w: u32,
    h: u32,
    q_rect: [u32; 4],
    q_radii: [u32; 4],
}

#[inline]
fn quantize_coord_bits(v: f32) -> u32 {
    let q = if v.abs() <= 1e6 {
        (v * 16.0).round()
    } else {
        v
    };
    if q == 0.0 {
        0.0_f32.to_bits()
    } else {
        q.to_bits()
    }
}

struct CachedClipMask {
    key: ClipMaskKey,
    mask: tiny_skia::Mask,
    dirty_rows: (u32, u32),
    last_tick: u64,
}

#[derive(Default)]
pub(super) struct ClipMaskCache {
    entries: Vec<CachedClipMask>,
    tick: u64,
    hits: u64,
    allocations: u64,
}

impl ClipMaskCache {
    pub fn stats(&self) -> (u64, u64) {
        (self.hits, self.allocations)
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn get_or_build_4_offset(
        &mut self,
        (w, h): (u32, u32),
        (ox, oy): (i32, i32),
        clip: Option<LayoutRect>,
        (clip_radius, clip_radii): (f32, [f32; 4]),
        scale: f32,
    ) -> Option<&tiny_skia::Mask> {
        let rect = clip?;
        if !scale.is_finite()
            || scale <= 0.0
            || !rect.x.is_finite()
            || !rect.y.is_finite()
            || !rect.width.is_finite()
            || !rect.height.is_finite()
            || !clip_radius.is_finite()
            || !clip_radii.iter().all(|r| r.is_finite())
        {
            return None;
        }
        self.tick = self.tick.wrapping_add(1);
        let radii_phys = effective_radii_4(clip_radius, clip_radii).map(|r| (r * scale).max(0.0));
        let rx = rect.x * scale - ox as f32;
        let ry = rect.y * scale - oy as f32;
        let rw = (rect.width * scale).max(0.0);
        let rh = (rect.height * scale).max(0.0);
        let key = ClipMaskKey {
            w,
            h,
            q_rect: [
                quantize_coord_bits(rx),
                quantize_coord_bits(ry),
                quantize_coord_bits(rw),
                quantize_coord_bits(rh),
            ],
            q_radii: radii_phys.map(quantize_coord_bits),
        };
        if let Some(pos) = self.entries.iter().position(|e| e.key == key) {
            self.entries[pos].last_tick = self.tick;
            self.hits += 1;
            return Some(&self.entries[pos].mask);
        }
        let mut mask = self.acquire_mask_slot(w, h)?;
        let y0 = (ry.floor() as i32).saturating_sub(2).clamp(0, h as i32) as u32;
        let y1 = ((ry + rh).ceil() as i32)
            .saturating_add(2)
            .clamp(0, h as i32) as u32;
        if rw > 0.0
            && rh > 0.0
            && let Some(path) = build_skia_round_rect_4(rx, ry, rw, rh, radii_phys)
        {
            mask.fill_path(
                &path,
                tiny_skia::FillRule::Winding,
                true,
                tiny_skia::Transform::identity(),
            );
        }
        self.entries.push(CachedClipMask {
            key,
            mask,
            dirty_rows: (y0, y1.max(y0)),
            last_tick: self.tick,
        });
        self.entries.last().map(|e| &e.mask)
    }

    fn acquire_mask_slot(&mut self, w: u32, h: u32) -> Option<tiny_skia::Mask> {
        if self.entries.len() >= MAX_CACHED_CLIP_MASKS {
            let victim = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.last_tick)
                .map(|(i, _)| i)
                .unwrap_or(0);
            let mut old_entry = self.entries.swap_remove(victim);
            if old_entry.mask.width() == w && old_entry.mask.height() == h {
                let (dy0, dy1) = old_entry.dirty_rows;
                let row_start = (dy0.min(h) as usize) * (w as usize);
                let row_end = (dy1.min(h) as usize) * (w as usize);
                if row_end > row_start {
                    old_entry.mask.data_mut()[row_start..row_end].fill(0);
                }
                return Some(old_entry.mask);
            }
        }
        self.allocations += 1;
        tiny_skia::Mask::new(w, h)
    }
}

/// Returns `true` when `clip` has zero corner radii and pixel-aligned edges so integer
/// bounding-box clamping matches mask clipping with zero `Mask` allocation.
pub(super) fn is_axis_aligned_rect_clip(
    clip: LayoutRect,
    clip_radius: f32,
    clip_radii: [f32; 4],
    scale: f32,
) -> bool {
    let radii = effective_radii_4(clip_radius, clip_radii).map(|r| (r * scale).max(0.0));
    if radii.iter().any(|&r| r > 0.05) {
        return false;
    }
    let edges = [
        clip.x * scale,
        clip.y * scale,
        (clip.x + clip.width) * scale,
        (clip.y + clip.height) * scale,
    ];
    edges.iter().all(|e| (e - e.round()).abs() <= 0.05)
}

/// Returns `true` when `box_aabb_phys` (in tile-local physical coords shifted by `origin`)
/// could partially overlap any clipped boundary or rounded corner.
pub(super) fn aabb_needs_clip_mask_offset(
    clip: Option<LayoutRect>,
    clip_radius: f32,
    clip_radii: [f32; 4],
    (bx0, by0, bx1, by1): (f32, f32, f32, f32),
    scale: f32,
    (ox, oy): (i32, i32),
) -> bool {
    let Some(cr) = clip else {
        return false;
    };
    let cx0 = cr.x * scale - ox as f32;
    let cy0 = cr.y * scale - oy as f32;
    let cx1 = (cr.x + cr.width) * scale - ox as f32;
    let cy1 = (cr.y + cr.height) * scale - oy as f32;
    if bx0 < cx0 + 1.0 || by0 < cy0 + 1.0 || bx1 > cx1 - 1.0 || by1 > cy1 - 1.0 {
        return true;
    }
    let [tl, tr, br, bl] = effective_radii_4(clip_radius, clip_radii).map(|r| (r * scale).max(0.0));
    (tl > 0.05 && bx0 < cx0 + tl + 1.0 && by0 < cy0 + tl + 1.0)
        || (tr > 0.05 && bx1 > cx1 - tr - 1.0 && by0 < cy0 + tr + 1.0)
        || (br > 0.05 && bx1 > cx1 - br - 1.0 && by1 > cy1 - br - 1.0)
        || (bl > 0.05 && bx0 < cx0 + bl + 1.0 && by1 > cy1 - bl - 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_mask_key_avoids_large_negative_collision_and_rejects_non_finite() {
        assert_ne!(quantize_coord_bits(-2e8), quantize_coord_bits(-3e8));
        assert_eq!(quantize_coord_bits(-0.0), quantize_coord_bits(0.0));
        let mut cache = ClipMaskCache::default();
        let bad = LayoutRect {
            x: f32::NAN,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        assert!(
            cache
                .get_or_build_4_offset((64, 64), (0, 0), Some(bad), (0.0, [0.0; 4]), 1.0)
                .is_none()
        );
        assert!(
            cache
                .get_or_build_4_offset(
                    (64, 64),
                    (0, 0),
                    Some(LayoutRect {
                        x: 0.0,
                        y: 0.0,
                        width: 10.0,
                        height: 10.0
                    }),
                    (f32::INFINITY, [0.0; 4]),
                    1.0
                )
                .is_none()
        );
    }
}
