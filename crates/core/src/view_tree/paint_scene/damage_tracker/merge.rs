//! Glyph bounds, transform clamping, snapshot diffing, and damage rect coalescing.

use super::{PRIMITIVE_AA_PAD_PX, TrackedPrimSnap};
use krui_style::Affine2;
use krui_style::LayoutRect;
use krui_ui_types::DamageRect;

pub(super) fn glyph_run_world_rect(
    origin_x: f32,
    origin_y: f32,
    transform: Affine2,
    glyphs: &[krui_scene::PositionedGlyph],
    scale: f32,
) -> Option<(LayoutRect, Affine2, f32)> {
    let safe_scale = if scale.is_finite() {
        scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let inv_scale = 1.0 / safe_scale;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    );
    for g in glyphs {
        let gx = origin_x + g.x;
        let gy = origin_y + g.y;
        if !gx.is_finite() || !gy.is_finite() {
            continue;
        }
        min_x = min_x.min(gx);
        min_y = min_y.min(gy);
        max_x = max_x.max(gx + g.width as f32 * inv_scale);
        max_y = max_y.max(gy + g.height as f32 * inv_scale);
    }
    min_x.is_finite().then_some((
        LayoutRect {
            x: min_x,
            y: min_y,
            width: (max_x - min_x).max(0.0),
            height: (max_y - min_y).max(0.0),
        },
        transform,
        PRIMITIVE_AA_PAD_PX,
    ))
}

pub(super) fn transform_and_clamp(
    r: LayoutRect,
    tx: Affine2,
    pad_logical: f32,
    scale: f32,
    max_w: u32,
    max_h: u32,
) -> DamageRect {
    let (min_x, min_y, max_x, max_y) = if tx.a == 1.0
        && tx.b == 0.0
        && tx.c == 0.0
        && tx.d == 1.0
        && r.width >= 0.0
        && r.height >= 0.0
    {
        (
            (r.x - pad_logical + tx.tx) * scale,
            (r.y - pad_logical + tx.ty) * scale,
            (r.x + r.width + pad_logical + tx.tx) * scale,
            (r.y + r.height + pad_logical + tx.ty) * scale,
        )
    } else {
        let corners = [
            tx.transform_point(r.x - pad_logical, r.y - pad_logical),
            tx.transform_point(r.x + r.width + pad_logical, r.y - pad_logical),
            tx.transform_point(r.x + r.width + pad_logical, r.y + r.height + pad_logical),
            tx.transform_point(r.x - pad_logical, r.y + r.height + pad_logical),
        ];
        (
            corners.iter().map(|c| c.0).fold(f32::INFINITY, f32::min) * scale,
            corners.iter().map(|c| c.1).fold(f32::INFINITY, f32::min) * scale,
            corners
                .iter()
                .map(|c| c.0)
                .fold(f32::NEG_INFINITY, f32::max)
                * scale,
            corners
                .iter()
                .map(|c| c.1)
                .fold(f32::NEG_INFINITY, f32::max)
                * scale,
        )
    };
    let x0 = (min_x.floor().max(0.0) as u32).min(max_w);
    let y0 = (min_y.floor().max(0.0) as u32).min(max_h);
    let x1 = (max_x.ceil().max(0.0) as u32).min(max_w);
    let y1 = (max_y.ceil().max(0.0) as u32).min(max_h);
    DamageRect::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
}

fn push_coalesced_rect(dirty: &mut Vec<DamageRect>, r: DamageRect) {
    if r.is_empty() {
        return;
    }
    if let Some(last) = dirty.last_mut()
        && last.intersects(r)
    {
        *last = last.union(r);
        return;
    }
    dirty.push(r);
}

pub(super) fn diff_snapshots(
    prev: &[Option<TrackedPrimSnap>],
    cur: &[Option<TrackedPrimSnap>],
    max_rects: u8,
    split_area_ratio_x10: u16,
) -> Vec<DamageRect> {
    let mut dirty = Vec::new();
    let shared = prev.len().min(cur.len());
    for (a_slot, b_slot) in prev.iter().zip(cur.iter()) {
        match (a_slot, b_slot) {
            (Some(a), Some(b)) if a != b => {
                push_coalesced_rect(&mut dirty, a.bounds.union(b.bounds));
            }
            (Some(a), None) => push_coalesced_rect(&mut dirty, a.bounds),
            (None, Some(b)) => push_coalesced_rect(&mut dirty, b.bounds),
            _ => {}
        }
    }
    for s in prev.iter().skip(shared).flatten() {
        push_coalesced_rect(&mut dirty, s.bounds);
    }
    for s in cur.iter().skip(shared).flatten() {
        push_coalesced_rect(&mut dirty, s.bounds);
    }
    merge_damage_rects(&mut dirty, max_rects.max(1) as usize, split_area_ratio_x10);
    dirty
}

pub(crate) fn merge_damage_rects(
    rects: &mut Vec<DamageRect>,
    cap: usize,
    split_area_ratio_x10: u16,
) {
    let mut i = 0;
    while i < rects.len() {
        let mut j = i + 1;
        let mut grew = false;
        while j < rects.len() {
            if rects[i].intersects(rects[j]) {
                rects[i] = rects[i].union(rects[j]);
                rects.swap_remove(j);
                grew = true;
            } else {
                j += 1;
            }
        }
        if !grew {
            i += 1;
        }
    }
    if split_area_ratio_x10 > 10 {
        let ratio = u64::from(split_area_ratio_x10);
        let mut i = 0;
        while i < rects.len() {
            let mut j = i + 1;
            let mut merged = false;
            while j < rects.len() {
                let u = rects[i].union(rects[j]);
                let sum_area = rects[i].area().saturating_add(rects[j].area());
                if u.area().saturating_mul(10) <= sum_area.saturating_mul(ratio) {
                    rects[i] = u;
                    rects.swap_remove(j);
                    merged = true;
                } else {
                    j += 1;
                }
            }
            if !merged {
                i += 1;
            }
        }
    }
    if rects.len() > cap.max(1) {
        let mut total = DamageRect::default();
        for r in rects.iter() {
            total = total.union(*r);
        }
        rects.clear();
        if !total.is_empty() {
            rects.push(total);
        }
    }
}
