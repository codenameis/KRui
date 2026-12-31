//! Feature-independent damage rectangle expansion for shadows, `backdrop-filter`, and blurred layers.

use krui_scene::DrawPrimitive;
use krui_style::LayoutRect;
use krui_style::{Affine2, BoxShadow};
use krui_ui_types::DamageRect;

/// Returns the Dual-Kawase blur halo padding in physical pixels matching `plan_dual_kawase_steps`.
pub(crate) fn dual_kawase_blur_pad_px(blur_px: f32, scale: f32) -> f32 {
    if !blur_px.is_finite() {
        return 0.0;
    }
    let raw = blur_px.clamp(0.0, 64.0) * scale;
    let r = if raw.is_finite() {
        raw.clamp(0.5, 64.0)
    } else {
        0.5
    };
    (r * 3.0).max(16.0)
}

/// Returns the local-space expansion radius needed for an outer `box-shadow` prior to transform.
pub(crate) fn local_box_shadow_pad(shadow: Option<BoxShadow>) -> f32 {
    const MAX_SHADOW_COORD: f32 = 1e30;
    shadow.filter(|s| !s.inset).map_or(0.0, |s| {
        if !(s.blur_radius.is_finite()
            && s.blur_radius.abs() <= MAX_SHADOW_COORD
            && s.spread_radius.is_finite()
            && s.spread_radius.abs() <= MAX_SHADOW_COORD
            && s.offset_x.is_finite()
            && s.offset_x.abs() <= MAX_SHADOW_COORD
            && s.offset_y.is_finite()
            && s.offset_y.abs() <= MAX_SHADOW_COORD)
        {
            return 0.0;
        }
        s.blur_radius.max(0.0) * 3.0
            + s.spread_radius.abs()
            + s.offset_x.abs().max(s.offset_y.abs())
            + 2.5
    })
}

/// Computes the local-space bounding rectangle of a glyph batch.
pub(crate) fn glyph_batch_bounds(
    origin_x: f32,
    origin_y: f32,
    glyphs: &[krui_scene::PositionedGlyph],
    scale: f32,
) -> Option<LayoutRect> {
    if glyphs.is_empty() {
        return None;
    }
    let inv_scale = 1.0 / crate::radii::sanitize_scale(scale);
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    );
    for g in glyphs {
        let (gx, gy) = (origin_x + g.x, origin_y + g.y);
        if !gx.is_finite() || !gy.is_finite() {
            continue;
        }
        min_x = min_x.min(gx);
        min_y = min_y.min(gy);
        max_x = max_x.max(gx + g.width as f32 * inv_scale);
        max_y = max_y.max(gy + g.height as f32 * inv_scale);
    }
    if !(min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()) {
        return None;
    }
    Some(LayoutRect {
        x: min_x,
        y: min_y,
        width: (max_x - min_x).max(0.0),
        height: (max_y - min_y).max(0.0),
    })
}

/// Expands `rect` by `local_pad` in local space before applying `tx`, then adds `pad_phys` in physical px.
pub(crate) fn transform_padded_bounds_px(
    rect: LayoutRect,
    local_pad: f32,
    tx: Affine2,
    pad_phys: f32,
    vp: (u32, u32),
    scale: f32,
) -> DamageRect {
    let lp = if local_pad.is_finite() {
        local_pad.max(0.0)
    } else {
        0.0
    };
    let padded = LayoutRect {
        x: rect.x - lp,
        y: rect.y - lp,
        width: rect.width.max(0.0) + 2.0 * lp,
        height: rect.height.max(0.0) + 2.0 * lp,
    };
    transform_bounds_px(padded, tx, pad_phys, scale, vp)
}

/// Expands damage rects once for intersecting shadow/outline owners, then to a fixed point
/// for any `backdrop-filter` / layer blur whose Dual-Kawase neighborhood (`(blur*3).max(16) + 4`)
/// overlaps a damaged region.
pub(crate) fn expand_damage_rects(
    prims: &[DrawPrimitive],
    rects: &mut [DamageRect],
    scale: f32,
    vp: (u32, u32),
) {
    let pending: Vec<_> = prims
        .iter()
        .filter_map(|p| classify_prim_expansion(p, scale, vp))
        .collect();
    for _ in 0..pending.len() {
        let mut grew = false;
        for &(core, exp, is_blur) in &pending {
            let trigger = if is_blur { exp } else { core };
            for d in rects.iter_mut() {
                if d.intersects(trigger) {
                    let next = d.union(exp);
                    if next != *d {
                        *d = next;
                        grew = true;
                    }
                }
            }
        }
        if !grew {
            break;
        }
    }
}

fn classify_prim_expansion(
    prim: &DrawPrimitive,
    scale: f32,
    vp: (u32, u32),
) -> Option<(DamageRect, DamageRect, bool)> {
    match prim.bounds_kind() {
        krui_scene::PrimBoundsKind::StyledBox {
            rect,
            transform,
            opacity,
            box_shadow,
            backdrop_blur_px,
            ..
        } if opacity.is_finite() && opacity > 0.0 => {
            let is_blur = backdrop_blur_px.is_finite() && backdrop_blur_px > 0.5;
            let blur_pad = if is_blur {
                dual_kawase_blur_pad_px(backdrop_blur_px, scale) + 4.0
            } else {
                0.0
            };
            let local_sh = local_box_shadow_pad(box_shadow);
            if blur_pad <= 0.0 && local_sh <= 0.0 {
                return None;
            }
            let core = transform_bounds_px(rect, transform, 2.0, scale, vp);
            let exp =
                transform_padded_bounds_px(rect, local_sh, transform, blur_pad.max(2.0), vp, scale);
            Some((core, exp, is_blur))
        }
        krui_scene::PrimBoundsKind::PushLayer {
            bounds,
            perspective,
            filter,
        } if filter.blur_px.is_finite() && filter.blur_px > 0.5 => {
            let pad = dual_kawase_blur_pad_px(filter.blur_px, scale) + 4.0;
            let eff_bounds =
                if let Some((wr, mat)) = perspective {
                    krui_style::compute_projective_quad(mat, wr.x, wr.y, wr.width, wr.height)
                        .map_or(bounds, |q| LayoutRect {
                            x: q.screen_aabb[0],
                            y: q.screen_aabb[1],
                            width: (q.screen_aabb[2] - q.screen_aabb[0]).max(0.0),
                            height: (q.screen_aabb[3] - q.screen_aabb[1]).max(0.0),
                        })
                } else {
                    bounds
                };
            let core = transform_bounds_px(eff_bounds, Affine2::IDENTITY, 2.0, scale, vp);
            let exp = transform_bounds_px(eff_bounds, Affine2::IDENTITY, pad, scale, vp);
            Some((core, exp, true))
        }
        krui_scene::PrimBoundsKind::StyledBox { .. }
        | krui_scene::PrimBoundsKind::TextGlyphs { .. }
        | krui_scene::PrimBoundsKind::CanvasBatch { .. }
        | krui_scene::PrimBoundsKind::Image { .. }
        | krui_scene::PrimBoundsKind::PushLayer { .. }
        | krui_scene::PrimBoundsKind::PopLayer => None,
    }
}

pub(crate) fn transform_bounds_px(
    rect: LayoutRect,
    tx: Affine2,
    pad_phys: f32,
    scale: f32,
    (vw, vh): (u32, u32),
) -> DamageRect {
    let (min_x_f, min_y_f, max_x_f, max_y_f) = if tx.a == 1.0
        && tx.b == 0.0
        && tx.c == 0.0
        && tx.d == 1.0
        && rect.width >= 0.0
        && rect.height >= 0.0
    {
        (
            (rect.x + tx.tx) * scale - pad_phys,
            (rect.y + tx.ty) * scale - pad_phys,
            (rect.x + rect.width + tx.tx) * scale + pad_phys,
            (rect.y + rect.height + tx.ty) * scale + pad_phys,
        )
    } else {
        let pts = [
            tx.transform_point(rect.x, rect.y),
            tx.transform_point(rect.x + rect.width, rect.y),
            tx.transform_point(rect.x + rect.width, rect.y + rect.height),
            tx.transform_point(rect.x, rect.y + rect.height),
        ];
        (
            pts[..4].iter().map(|p| p.0).fold(f32::INFINITY, f32::min) * scale - pad_phys,
            pts[..4].iter().map(|p| p.1).fold(f32::INFINITY, f32::min) * scale - pad_phys,
            pts[..4]
                .iter()
                .map(|p| p.0)
                .fold(f32::NEG_INFINITY, f32::max)
                * scale
                + pad_phys,
            pts[..4]
                .iter()
                .map(|p| p.1)
                .fold(f32::NEG_INFINITY, f32::max)
                * scale
                + pad_phys,
        )
    };
    let min_x = min_x_f.floor().max(0.0) as u32;
    let min_y = min_y_f.floor().max(0.0) as u32;
    let max_x = max_x_f.ceil().max(0.0) as u32;
    let max_y = max_y_f.ceil().max(0.0) as u32;
    DamageRect::new(
        min_x,
        min_y,
        max_x.saturating_sub(min_x),
        max_y.saturating_sub(min_y),
    )
    .clamp_to(vw, vh)
}

/// Merges intersecting damage rectangles in-place until disjoint.
pub(crate) fn merge_overlapping_damage_rects(rects: &mut Vec<DamageRect>) {
    let mut i = 0;
    while i < rects.len() {
        let mut j = i + 1;
        while j < rects.len() {
            if rects[i].intersects(rects[j]) {
                rects[i] = rects[i].union(rects[j]);
                rects.swap_remove(j);
                j = i + 1;
            } else {
                j += 1;
            }
        }
        i += 1;
    }
}

/// Clamps, expands for shadows/blur, and merges overlapping damage rectangles.
#[cfg(feature = "cpu-fallback")]
pub(crate) fn prepare_expanded_damage_rects(
    prims: &[DrawPrimitive],
    dirty_rects: &[DamageRect],
    scale: f32,
    vp: (u32, u32),
) -> Vec<DamageRect> {
    let mut expanded: Vec<DamageRect> = dirty_rects
        .iter()
        .map(|r| r.clamp_to(vp.0, vp.1))
        .filter(|r| !r.is_empty())
        .collect();
    expand_damage_rects(prims, &mut expanded, scale, vp);
    merge_overlapping_damage_rects(&mut expanded);
    expanded
}

/// Returns `true` when summed clamped damage area reaches at least `max_pct` percent of `(vw, vh)`.
#[cfg(feature = "cpu-fallback")]
pub(crate) fn damage_coverage_exceeds_pct(
    rects: &[DamageRect],
    (vw, vh): (u32, u32),
    max_pct: u64,
) -> bool {
    let fb_area = (vw as u64) * (vh as u64);
    let dmg_area: u64 = rects.iter().map(|r| r.clamp_to(vw, vh).area()).sum();
    dmg_area.saturating_mul(100) >= fb_area.saturating_mul(max_pct)
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::{BoxShadow, Color};

    #[test]
    fn expand_damage_rects_preserves_large_box_shadow_with_backdrop_blur() {
        let prims = [DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 100.0,
                y: 80.0,
                width: 60.0,
                height: 40.0,
            },
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::WHITE,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: Some(std::sync::Arc::new(krui_scene::BoxEffects {
                box_shadow: Some(BoxShadow {
                    offset_x: 32.0,
                    offset_y: 28.0,
                    blur_radius: 12.0,
                    spread_radius: 4.0,
                    color: Color::BLACK,
                    inset: false,
                }),
                backdrop_blur_px: 4.0,
                ..krui_scene::BoxEffects::default()
            })),
        }];
        let mut rects = [DamageRect::new(110, 90, 20, 20)];
        expand_damage_rects(&prims, &mut rects, 1.0, (400, 300));
        assert!(rects[0].x <= 28 && rects[0].y <= 8);
        assert!(rects[0].x + rects[0].width >= 232);
        assert!(rects[0].y + rects[0].height >= 192);
    }

    #[test]
    fn expand_damage_rects_converges_across_five_box_cascade() {
        let mk_blur = |x: f32| DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x,
                y: 50.0,
                width: 40.0,
                height: 40.0,
            },
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::WHITE,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: Some(std::sync::Arc::new(krui_scene::BoxEffects {
                backdrop_blur_px: 8.0,
                ..krui_scene::BoxEffects::default()
            })),
        };
        // Reverse order forces 5 sequential passes to propagate damage from box 4 to box 0.
        let prims = [
            mk_blur(40.0),
            mk_blur(100.0),
            mk_blur(160.0),
            mk_blur(220.0),
            mk_blur(280.0),
        ];
        let mut rects = [DamageRect::new(295, 65, 10, 10)];
        expand_damage_rects(&prims, &mut rects, 1.0, (400, 200));
        assert!(rects[0].x <= 20, "cascade stopped early: {:?}", rects[0]);
        assert!(rects[0].x + rects[0].width >= 340);
    }

    #[test]
    fn glyph_batch_bounds_converts_physical_bitmap_dims_to_logical_at_hidpi() {
        let g = krui_scene::PositionedGlyph {
            cache_key: 7,
            x: 10.0,
            y: 20.0,
            width: 40,
            height: 30,
            is_notdef: false,
            is_color: false,
            span_index: 0,
            char_start: 0,
            char_end: 1,
            glyph_color: None,
        };
        let r = glyph_batch_bounds(0.0, 0.0, &[g], 2.0).expect("glyph bounds");
        assert!((r.x - 10.0).abs() < 1e-4);
        assert!((r.y - 20.0).abs() < 1e-4);
        assert!((r.width - 20.0).abs() < 1e-4);
        assert!((r.height - 15.0).abs() < 1e-4);
    }
}
