//! Feature-independent damage rectangle expansion for shadows, `backdrop-filter`, and blurred layers.

use krui_core::DrawPrimitive;
use krui_layout::LayoutRect;
use krui_style::{Affine2, DamageRect};

/// Expands damage rects once for intersecting shadow/outline owners, then to a fixed point
/// for any `backdrop-filter` / layer blur whose Dual-Kawase neighborhood (`(blur*3).max(16) + 4`)
/// overlaps a damaged region.
pub(crate) fn expand_damage_rects(
    prims: &[DrawPrimitive],
    rects: &mut [DamageRect],
    scale: f32,
    vp: (u32, u32),
) {
    for prim in prims {
        if let Some((core, expanded, false)) = classify_prim_expansion(prim, scale, vp) {
            for d in rects.iter_mut() {
                if d.intersects(core) {
                    *d = d.union(expanded);
                }
            }
        }
    }
    for _ in 0..4 {
        let mut grew = false;
        for prim in prims {
            if let Some((_, blur_bounds, true)) = classify_prim_expansion(prim, scale, vp) {
                for d in rects.iter_mut() {
                    if d.intersects(blur_bounds) && d.union(blur_bounds) != *d {
                        *d = d.union(blur_bounds);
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
    match prim {
        DrawPrimitive::StyledBox {
            rect,
            transform,
            opacity,
            box_shadow,
            backdrop_blur_px,
            ..
        } if *opacity > 0.0 => {
            let is_blur = *backdrop_blur_px > 0.5;
            let blur_pad = if is_blur {
                let r_phys = (*backdrop_blur_px * scale).clamp(0.5, 64.0);
                (r_phys * 3.0).max(16.0) + 4.0
            } else {
                0.0
            };
            let shadow_pad = box_shadow.map_or(0.0, |sh| {
                sh.blur_radius.max(0.0) * 3.0 * scale
                    + sh.spread_radius.abs() * scale
                    + sh.offset_x.abs().max(sh.offset_y.abs()) * scale
                    + 4.0
            });
            let pad = blur_pad.max(shadow_pad);
            if pad <= 0.0 {
                return None;
            }
            let core = transform_bounds_px(*rect, *transform, 2.0, scale, vp);
            let exp = transform_bounds_px(*rect, *transform, pad, scale, vp);
            Some((core, exp, is_blur))
        }
        DrawPrimitive::PushLayer { bounds, filter, .. } if filter.blur_px > 0.5 => {
            let pad = (filter.blur_px * scale * 3.0).max(16.0) + 4.0;
            let core = transform_bounds_px(*bounds, Affine2::IDENTITY, 2.0, scale, vp);
            let exp = transform_bounds_px(*bounds, Affine2::IDENTITY, pad, scale, vp);
            Some((core, exp, true))
        }
        _ => None,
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
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::WHITE,
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            border_radius: 0.0,
            corner_radii: [0.0; 4],
            box_shadow: Some(BoxShadow {
                offset_x: 32.0,
                offset_y: 28.0,
                blur_radius: 12.0,
                spread_radius: 4.0,
                color: Color::BLACK,
                inset: false,
            }),
            backdrop_blur_px: 4.0,
        }];
        let mut rects = [DamageRect::new(110, 90, 20, 20)];
        expand_damage_rects(&prims, &mut rects, 1.0, (400, 300));
        assert!(rects[0].x <= 28 && rects[0].y <= 8);
        assert!(rects[0].x + rects[0].width >= 232);
        assert!(rects[0].y + rects[0].height >= 192);
    }
}
