//! Rounded-rect SDF, shadow coverage evaluation, and AABB row-skip helpers.

use crate::radii::normalize_radii_4;
use krui_style::{Affine2, BoxShadow};

#[inline]
pub(in crate::tiny_skia_backend) fn sd_round_rect_prenorm(
    px: f32,
    py: f32,
    hw: f32,
    hh: f32,
    nr: [f32; 4],
) -> f32 {
    let r_sel = match (px > 0.0, py > 0.0) {
        (true, true) => nr[2],
        (true, false) => nr[1],
        (false, true) => nr[3],
        (false, false) => nr[0],
    };
    let r = r_sel.clamp(0.0, hw.min(hh).max(0.0));
    let qx = px.abs() - (hw - r);
    let qy = py.abs() - (hh - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    let dist = if ox > 0.0 && oy > 0.0 {
        (ox * ox + oy * oy).sqrt()
    } else {
        ox + oy
    };
    dist + qx.max(qy).min(0.0) - r
}

#[inline]
fn erf_approx(x: f32) -> f32 {
    let s = if x < 0.0 { -1.0 } else { 1.0 };
    let a = x.abs();
    let t = 1.0 + (0.278_393 + (0.230_389 + 0.078_108 * (a * a)) * a) * a;
    let t2 = t * t;
    s - s / (t2 * t2)
}

#[inline]
pub(in crate::tiny_skia_backend) fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() <= 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(in crate::tiny_skia_backend) fn project_aabb(
    tx: Affine2,
    (cx, cy): (f32, f32),
    (ext_x, ext_y): (f32, f32),
    (pw, ph): (i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let (scx, scy) = tx.transform_point(cx, cy);
    let rx = tx.a.abs() * ext_x + tx.c.abs() * ext_y;
    let ry = tx.b.abs() * ext_x + tx.d.abs() * ext_y;
    if !(scx.is_finite() && scy.is_finite() && rx.is_finite() && ry.is_finite()) {
        return None;
    }
    let x0 = ((scx - rx).floor() as i32).clamp(0, pw);
    let y0 = ((scy - ry).floor() as i32).clamp(0, ph);
    let x1 = ((scx + rx).ceil() as i32).clamp(0, pw);
    let y1 = ((scy + ry).ceil() as i32).clamp(0, ph);
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

fn linear_axis_interval(base: f32, slope: f32, half: f32, lo: &mut f32, hi: &mut f32) -> bool {
    if slope.abs() <= 1e-6 {
        return base.abs() <= half;
    }
    let inv_s = 1.0 / slope;
    let a = (-half - base) * inv_s;
    let b = (half - base) * inv_s;
    *lo = lo.max(a.min(b));
    *hi = hi.min(a.max(b));
    *lo <= *hi
}

pub(in crate::tiny_skia_backend) fn row_linear_inner_skip(
    inv: Affine2,
    py: i32,
    (lcx, lcy): (f32, f32),
    (ihw, ihh): (f32, f32),
    (x0, x1): (i32, i32),
) -> Option<(i32, i32)> {
    if ihw <= 1.0 || ihh <= 1.0 || x0 >= x1 {
        return None;
    }
    let py_f = py as f32 + 0.5;
    let base_x = inv.c * py_f + inv.tx + 0.5 * inv.a - lcx;
    let base_y = inv.d * py_f + inv.ty + 0.5 * inv.b - lcy;
    let (mut lo, mut hi) = (x0 as f32, (x1 - 1) as f32);
    if !linear_axis_interval(base_x, inv.a, ihw, &mut lo, &mut hi)
        || !linear_axis_interval(base_y, inv.b, ihh, &mut lo, &mut hi)
    {
        return None;
    }
    let cx0 = (lo.ceil() as i32).clamp(x0, x1);
    let cx1 = (hi.floor() as i32 + 1).clamp(x0, x1);
    (cx1 > cx0).then_some((cx0, cx1))
}

pub(in crate::tiny_skia_backend) fn eval_outer_shadow_prenorm(
    (lx, ly): (f32, f32),
    (hw, hh): (f32, f32),
    (box_nr, sh_nr): ([f32; 4], [f32; 4]),
    sh: BoxShadow,
    (blur, aa): (f32, f32),
) -> f32 {
    let d_box = sd_round_rect_prenorm(lx, ly, hw, hh, box_nr);
    let outside = smoothstep(-aa, aa, d_box);
    if outside <= 0.0 {
        return 0.0;
    }
    let sh_hw = (hw + sh.spread_radius).max(0.0);
    let sh_hh = (hh + sh.spread_radius).max(0.0);
    let d_sh = sd_round_rect_prenorm(lx - sh.offset_x, ly - sh.offset_y, sh_hw, sh_hh, sh_nr);
    let sh_cov = if blur > 0.25 {
        0.5 - 0.5 * erf_approx(d_sh / (blur * 0.707_106_77).max(0.35))
    } else {
        smoothstep(aa, -aa, d_sh)
    };
    outside * sh_cov
}

pub(in crate::tiny_skia_backend) fn eval_inset_shadow_prenorm(
    (lx, ly): (f32, f32),
    (hw, hh): (f32, f32),
    (pad_nr, cut_nr): ([f32; 4], [f32; 4]),
    (bw, blur, aa): (f32, f32, f32),
    sh: BoxShadow,
) -> f32 {
    let (pad_hw, pad_hh) = ((hw - bw).max(0.0), (hh - bw).max(0.0));
    let inside = smoothstep(
        aa,
        -aa,
        sd_round_rect_prenorm(lx, ly, pad_hw, pad_hh, pad_nr),
    );
    if inside <= 0.0 {
        return 0.0;
    }
    let cut_hw = (pad_hw - sh.spread_radius).max(0.0);
    let cut_hh = (pad_hh - sh.spread_radius).max(0.0);
    let d_cut = sd_round_rect_prenorm(lx - sh.offset_x, ly - sh.offset_y, cut_hw, cut_hh, cut_nr);
    let sh_cov = if blur > 0.25 {
        0.5 + 0.5 * erf_approx(d_cut / (blur * 0.707_106_77).max(0.35))
    } else {
        smoothstep(-aa, aa, d_cut)
    };
    inside * sh_cov
}

pub(in crate::tiny_skia_backend) fn eval_outer_shadow_cov(
    (lx, ly): (f32, f32),
    (hw, hh): (f32, f32),
    radii: [f32; 4],
    sh: BoxShadow,
    (blur, aa): (f32, f32),
) -> f32 {
    let box_nr = normalize_radii_4(2.0 * hw, 2.0 * hh, radii);
    let sh_hw = (hw + sh.spread_radius).max(0.0);
    let sh_hh = (hh + sh.spread_radius).max(0.0);
    let sh_nr = normalize_radii_4(
        2.0 * sh_hw,
        2.0 * sh_hh,
        radii.map(|r| (r + sh.spread_radius).max(0.0)),
    );
    eval_outer_shadow_prenorm((lx, ly), (hw, hh), (box_nr, sh_nr), sh, (blur, aa))
}

pub(in crate::tiny_skia_backend) fn eval_inset_shadow_cov(
    (lx, ly): (f32, f32),
    (hw, hh): (f32, f32),
    radii: [f32; 4],
    (bw, blur, aa): (f32, f32, f32),
    sh: BoxShadow,
) -> f32 {
    let (pad_hw, pad_hh) = ((hw - bw).max(0.0), (hh - bw).max(0.0));
    let raw_pad_r = radii.map(|r| (r - bw).max(0.0));
    let pad_nr = normalize_radii_4(2.0 * pad_hw, 2.0 * pad_hh, raw_pad_r);
    let cut_hw = (pad_hw - sh.spread_radius).max(0.0);
    let cut_hh = (pad_hh - sh.spread_radius).max(0.0);
    let cut_nr = normalize_radii_4(
        2.0 * cut_hw,
        2.0 * cut_hh,
        raw_pad_r.map(|r| (r - sh.spread_radius).max(0.0)),
    );
    eval_inset_shadow_prenorm((lx, ly), (hw, hh), (pad_nr, cut_nr), (bw, blur, aa), sh)
}
