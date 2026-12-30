//! Analytical `BoxShadow` (outer & `inset`) rasterizers and SDF helpers for `TinySkiaRenderer`.

use super::tiny_skia_prim::{
    SkiaBoxEffectCtx, eval_inset_shadow_prenorm, eval_outer_shadow_prenorm, project_aabb,
    row_linear_inner_skip,
};
use krui_style::{Affine2, BoxShadow, Color};

const MAX_FINITE_SHADOW_COORD: f32 = 1e30;

#[inline]
pub(super) fn shadow_metrics_in_bounds(s: BoxShadow) -> bool {
    s.blur_radius.is_finite()
        && s.blur_radius.abs() <= MAX_FINITE_SHADOW_COORD
        && s.spread_radius.is_finite()
        && s.spread_radius.abs() <= MAX_FINITE_SHADOW_COORD
        && s.offset_x.is_finite()
        && s.offset_x.abs() <= MAX_FINITE_SHADOW_COORD
        && s.offset_y.is_finite()
        && s.offset_y.abs() <= MAX_FINITE_SHADOW_COORD
}

pub(super) fn render_box_shadow_skia(
    pixmap: &mut tiny_skia::Pixmap,
    shadow_cache: &mut super::tiny_skia_shadow_cache::ShadowPatchCache,
    ctx: &SkiaBoxEffectCtx<'_>,
    shadow: BoxShadow,
) {
    if shadow.color.a == 0 || ctx.opacity <= 0.0 || !shadow_metrics_in_bounds(shadow) {
        return;
    }
    if shadow_cache.try_draw_cached(pixmap, ctx, shadow) {
        return;
    }
    let Some(inv) = ctx.scaled_transform.inverse() else {
        return;
    };
    let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
    let (hw, hh) = (0.5 * ctx.rect.width, 0.5 * ctx.rect.height);
    let (lcx, lcy) = (ctx.rect.x + hw, ctx.rect.y + hh);
    let px_scale = 0.5 * (inv.a.hypot(inv.b) + inv.c.hypot(inv.d)).max(1e-4);
    let blur = shadow.blur_radius.max(0.0);
    let (center, ext) = if shadow.inset {
        ((lcx, lcy), (hw + 2.0 * px_scale, hh + 2.0 * px_scale))
    } else {
        let pad = blur * 2.2 + 2.5 * px_scale;
        (
            (lcx + shadow.offset_x, lcy + shadow.offset_y),
            (
                (hw + shadow.spread_radius).max(0.0) + pad,
                (hh + shadow.spread_radius).max(0.0) + pad,
            ),
        )
    };
    if let Some(aabb) = project_aabb(ctx.scaled_transform, center, ext, (pw, ph)) {
        rasterize_shadow_aabb(pixmap, ctx, shadow, inv, aabb, 0.5 * px_scale);
    }
}

#[derive(Clone, Copy)]
struct ShadowNormRadii {
    outer_box: [f32; 4],
    outer_sh: [f32; 4],
    pad: [f32; 4],
    cut: [f32; 4],
}

impl ShadowNormRadii {
    fn from_ctx(ctx: &SkiaBoxEffectCtx<'_>, sh: BoxShadow) -> Self {
        let (hw, hh) = (0.5 * ctx.rect.width, 0.5 * ctx.rect.height);
        let bw = ctx.border_width;
        let outer_box = crate::radii::normalize_radii_4(2.0 * hw, 2.0 * hh, ctx.corner_radii);
        let sh_hw = (hw + sh.spread_radius).max(0.0);
        let sh_hh = (hh + sh.spread_radius).max(0.0);
        let outer_sh = crate::radii::normalize_radii_4(
            2.0 * sh_hw,
            2.0 * sh_hh,
            ctx.corner_radii.map(|r| (r + sh.spread_radius).max(0.0)),
        );
        let (pad_hw, pad_hh) = ((hw - bw).max(0.0), (hh - bw).max(0.0));
        let raw_pad_r = ctx.corner_radii.map(|r| (r - bw).max(0.0));
        let pad = crate::radii::normalize_radii_4(2.0 * pad_hw, 2.0 * pad_hh, raw_pad_r);
        let cut_hw = (pad_hw - sh.spread_radius).max(0.0);
        let cut_hh = (pad_hh - sh.spread_radius).max(0.0);
        let cut = crate::radii::normalize_radii_4(
            2.0 * cut_hw,
            2.0 * cut_hh,
            raw_pad_r.map(|r| (r - sh.spread_radius).max(0.0)),
        );
        Self {
            outer_box,
            outer_sh,
            pad,
            cut,
        }
    }
}

fn rasterize_shadow_aabb(
    pixmap: &mut tiny_skia::Pixmap,
    ctx: &SkiaBoxEffectCtx<'_>,
    shadow: BoxShadow,
    inv: Affine2,
    (x0, y0, x1, y1): (i32, i32, i32, i32),
    aa: f32,
) {
    let pw = pixmap.width() as i32;
    let (hw, hh) = (0.5 * ctx.rect.width, 0.5 * ctx.rect.height);
    let (lcx, lcy) = (ctx.rect.x + hw, ctx.rect.y + hh);
    let max_r = ctx.corner_radii.into_iter().fold(0.0_f32, f32::max);
    let margin = max_r + aa * 2.0 + 1.0;
    let (ihw, ihh) = (hw - margin, hh - margin);
    let norm = ShadowNormRadii::from_ctx(ctx, shadow);
    for py in y0..y1 {
        let spans = if !shadow.inset {
            match row_linear_inner_skip(inv, py, (lcx, lcy), (ihw, ihh), (x0, x1)) {
                Some((cx0, cx1)) => [(x0, cx0), (cx1, x1)],
                None => [(x0, x1), (x1, x1)],
            }
        } else {
            [(x0, x1), (x1, x1)]
        };
        for (sx, ex) in spans {
            rasterize_shadow_row_span(pixmap, ctx, (shadow, norm), inv, (py, (sx, ex), pw, aa));
        }
    }
}

fn rasterize_shadow_row_span(
    pixmap: &mut tiny_skia::Pixmap,
    ctx: &SkiaBoxEffectCtx<'_>,
    (shadow, norm): (BoxShadow, ShadowNormRadii),
    inv: Affine2,
    (py, (sx, ex), pw, aa): (i32, (i32, i32), i32, f32),
) {
    if sx >= ex {
        return;
    }
    let (hw, hh) = (0.5 * ctx.rect.width, 0.5 * ctx.rect.height);
    let (lcx, lcy) = (ctx.rect.x + hw, ctx.rect.y + hh);
    let blur = shadow.blur_radius.max(0.0);
    let mask_bytes = ctx.mask.map(|m| m.data());
    let base_alpha = (shadow.color.a as f32 / 255.0) * ctx.opacity.clamp(0.0, 1.0);
    let pixels = pixmap.data_mut();
    let (mut ux, mut uy) = inv.transform_point(sx as f32 + 0.5, py as f32 + 0.5);
    let row_off = py * pw;
    for px in sx..ex {
        let p_idx = (row_off + px) as usize;
        let clip_cov = mask_bytes.map_or(1.0, |m| m[p_idx] as f32 / 255.0);
        if clip_cov > 0.0 {
            let (lx, ly) = (ux - lcx, uy - lcy);
            let cov = if shadow.inset {
                eval_inset_shadow_prenorm(
                    (lx, ly),
                    (hw, hh),
                    (norm.pad, norm.cut),
                    (ctx.border_width, blur, aa),
                    shadow,
                )
            } else {
                eval_outer_shadow_prenorm(
                    (lx, ly),
                    (hw, hh),
                    (norm.outer_box, norm.outer_sh),
                    shadow,
                    (blur, aa),
                )
            };
            let alpha = base_alpha * clip_cov * cov;
            if alpha > (0.5 / 255.0) {
                blend_over_premul(&mut pixels[p_idx * 4..p_idx * 4 + 4], shadow.color, alpha);
            }
        }
        ux += inv.a;
        uy += inv.b;
    }
}

#[inline]
fn blend_over_premul(dst: &mut [u8], src: Color, alpha: f32) {
    let sa = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - sa;
    dst[0] = ((src.r as f32 * sa + dst[0] as f32 * inv).clamp(0.0, 255.0) + 0.5) as u8;
    dst[1] = ((src.g as f32 * sa + dst[1] as f32 * inv).clamp(0.0, 255.0) + 0.5) as u8;
    dst[2] = ((src.b as f32 * sa + dst[2] as f32 * inv).clamp(0.0, 255.0) + 0.5) as u8;
    dst[3] = ((255.0 * sa + dst[3] as f32 * inv).clamp(0.0, 255.0) + 0.5) as u8;
}
