//! Shared stateless `tiny-skia` geometry, color, path, gradient, and SDF shadow primitives.

use crate::radii::{flatten_arc_to_cubics, normalize_radii_4};
use krui_core::{CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin, PathSegment};
use krui_layout::LayoutRect;
use krui_style::{Affine2, BoxShadow, Color};

const CIRCLE_KAPPA: f32 = 0.552_284_8;

#[derive(Clone, Copy)]
pub(super) struct SkiaPaintCtx<'a> {
    pub(super) opacity: f32,
    pub(super) tx: tiny_skia::Transform,
    pub(super) mask: Option<&'a tiny_skia::Mask>,
}

pub(super) struct SkiaBoxEffectCtx<'a> {
    pub rect: LayoutRect,
    pub scaled_transform: Affine2,
    pub opacity: f32,
    pub border_width: f32,
    pub corner_radii: [f32; 4],
    pub mask: Option<&'a tiny_skia::Mask>,
}

pub(super) fn to_skia_transform(m: Affine2) -> tiny_skia::Transform {
    tiny_skia::Transform::from_row(m.a, m.b, m.c, m.d, m.tx, m.ty)
}

pub(super) fn to_skia_color(c: Color, opacity: f32) -> tiny_skia::Color {
    let a = ((c.a as f32 / 255.0) * opacity.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    tiny_skia::Color::from_rgba(
        c.r as f32 / 255.0,
        c.g as f32 / 255.0,
        c.b as f32 / 255.0,
        a,
    )
    .unwrap_or(tiny_skia::Color::BLACK)
}

pub(super) fn append_round_rect_4_subpath(
    pb: &mut tiny_skia::PathBuilder,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radii: [f32; 4],
) {
    let [tl, tr, br, bl] = normalize_radii_4(w, h, radii);
    if tl <= 0.05 && tr <= 0.05 && br <= 0.05 && bl <= 0.05 {
        pb.move_to(x, y);
        pb.line_to(x + w, y);
        pb.line_to(x + w, y + h);
        pb.line_to(x, y + h);
        pb.close();
        return;
    }
    pb.move_to(x + tl, y);
    pb.line_to(x + w - tr, y);
    if tr > 0.05 {
        let k = tr * CIRCLE_KAPPA;
        pb.cubic_to(x + w - tr + k, y, x + w, y + tr - k, x + w, y + tr);
    }
    pb.line_to(x + w, y + h - br);
    if br > 0.05 {
        let k = br * CIRCLE_KAPPA;
        pb.cubic_to(
            x + w,
            y + h - br + k,
            x + w - br + k,
            y + h,
            x + w - br,
            y + h,
        );
    }
    pb.line_to(x + bl, y + h);
    if bl > 0.05 {
        let k = bl * CIRCLE_KAPPA;
        pb.cubic_to(x + bl - k, y + h, x, y + h - bl + k, x, y + h - bl);
    }
    pb.line_to(x, y + tl);
    if tl > 0.05 {
        let k = tl * CIRCLE_KAPPA;
        pb.cubic_to(x, y + tl - k, x + tl - k, y, x + tl, y);
    }
    pb.close();
}

pub(super) fn build_skia_round_rect_4(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radii: [f32; 4],
) -> Option<tiny_skia::Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut pb = tiny_skia::PathBuilder::new();
    append_round_rect_4_subpath(&mut pb, x, y, w, h, radii);
    pb.finish()
}

pub(super) fn build_skia_round_rect(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
) -> Option<tiny_skia::Path> {
    build_skia_round_rect_4(x, y, w, h, [radius; 4])
}

pub(super) fn fill_skia_path(
    pixmap: &mut tiny_skia::Pixmap,
    path: &tiny_skia::Path,
    color: Color,
    opacity: f32,
    skia_tx: tiny_skia::Transform,
    mask: Option<&tiny_skia::Mask>,
) {
    fill_skia_path_with_rule(
        pixmap,
        path,
        color,
        tiny_skia::FillRule::Winding,
        SkiaPaintCtx {
            opacity,
            tx: skia_tx,
            mask,
        },
    );
}

pub(super) fn fill_skia_path_with_rule(
    pixmap: &mut tiny_skia::Pixmap,
    path: &tiny_skia::Path,
    color: Color,
    rule: tiny_skia::FillRule,
    ctx: SkiaPaintCtx<'_>,
) {
    let SkiaPaintCtx {
        opacity,
        tx: skia_tx,
        mask,
    } = ctx;
    let mut paint = tiny_skia::Paint {
        anti_alias: true,
        ..Default::default()
    };
    paint.set_color(to_skia_color(color, opacity));
    pixmap.fill_path(path, &paint, rule, skia_tx, mask);
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
pub(super) fn stroke_skia_path_styled(
    pixmap: &mut tiny_skia::Pixmap,
    path: &tiny_skia::Path,
    color: Color,
    opacity: f32,
    line_width: f32,
    cap: CanvasLineCap,
    join: CanvasLineJoin,
    skia_tx: tiny_skia::Transform,
    mask: Option<&tiny_skia::Mask>,
) {
    let mut paint = tiny_skia::Paint {
        anti_alias: true,
        ..Default::default()
    };
    paint.set_color(to_skia_color(color, opacity));
    let stroke = tiny_skia::Stroke {
        width: line_width,
        line_cap: match cap {
            CanvasLineCap::Butt => tiny_skia::LineCap::Butt,
            CanvasLineCap::Round => tiny_skia::LineCap::Round,
            CanvasLineCap::Square => tiny_skia::LineCap::Square,
        },
        line_join: match join {
            CanvasLineJoin::Miter => tiny_skia::LineJoin::Miter,
            CanvasLineJoin::Round => tiny_skia::LineJoin::Round,
            CanvasLineJoin::Bevel => tiny_skia::LineJoin::Bevel,
        },
        ..tiny_skia::Stroke::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, skia_tx, mask);
}

pub(super) fn build_skia_path(segments: &[PathSegment]) -> Option<tiny_skia::Path> {
    let mut pb = tiny_skia::PathBuilder::new();
    let mut has_subpath = false;
    for seg in segments {
        match *seg {
            PathSegment::MoveTo(x, y) => {
                pb.move_to(x, y);
                has_subpath = true;
            }
            PathSegment::LineTo(x, y) => {
                pb.line_to(x, y);
                has_subpath = true;
            }
            PathSegment::QuadTo { cx, cy, x, y } => {
                pb.quad_to(cx, cy, x, y);
                has_subpath = true;
            }
            PathSegment::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            } => {
                pb.cubic_to(c1x, c1y, c2x, c2y, x, y);
                has_subpath = true;
            }
            PathSegment::Arc {
                cx,
                cy,
                rx,
                ry,
                start_rad,
                sweep_rad,
                x_rotation_rad,
            } => {
                append_skia_arc(
                    &mut pb,
                    &mut has_subpath,
                    (cx, cy, rx, ry),
                    (start_rad, sweep_rad, x_rotation_rad),
                );
            }
            PathSegment::Close => {
                pb.close();
                has_subpath = false;
            }
        }
    }
    pb.finish()
}

fn append_skia_arc(
    pb: &mut tiny_skia::PathBuilder,
    has_subpath: &mut bool,
    (cx, cy, rx, ry): (f32, f32, f32, f32),
    (start_rad, sweep_rad, x_rotation_rad): (f32, f32, f32),
) {
    let ((sx, sy), cubics) =
        flatten_arc_to_cubics((cx, cy, rx, ry), (start_rad, sweep_rad, x_rotation_rad));
    if *has_subpath {
        pb.line_to(sx, sy);
    } else {
        pb.move_to(sx, sy);
        *has_subpath = true;
    }
    for [c1, c2, end] in cubics {
        pb.cubic_to(c1.0, c1.1, c2.0, c2.1, end.0, end.1);
    }
}

pub(super) fn build_skia_gradient_shader(
    gradient: &CanvasGradient,
    opacity: f32,
) -> Option<tiny_skia::Shader<'static>> {
    match gradient {
        CanvasGradient::Linear {
            x0,
            y0,
            x1,
            y1,
            stops,
        } => {
            let skia_stops = convert_stops(stops, opacity, 0.0, 1.0);
            tiny_skia::LinearGradient::new(
                tiny_skia::Point::from_xy(*x0, *y0),
                tiny_skia::Point::from_xy(*x1, *y1),
                skia_stops,
                tiny_skia::SpreadMode::Pad,
                tiny_skia::Transform::identity(),
            )
        }
        CanvasGradient::Radial {
            x0,
            y0,
            r0,
            x1,
            y1,
            r1,
            stops,
        } => {
            let outer_r = r1.max(*r0).max(1e-3);
            let inner_t = (r0 / outer_r).clamp(0.0, 1.0);
            let skia_stops = convert_stops(stops, opacity, inner_t, 1.0);
            tiny_skia::RadialGradient::new(
                tiny_skia::Point::from_xy(*x0, *y0),
                tiny_skia::Point::from_xy(*x1, *y1),
                outer_r,
                skia_stops,
                tiny_skia::SpreadMode::Pad,
                tiny_skia::Transform::identity(),
            )
        }
    }
}

fn convert_stops(
    stops: &[CanvasGradientStop],
    opacity: f32,
    range_start: f32,
    range_end: f32,
) -> Vec<tiny_skia::GradientStop> {
    let span = (range_end - range_start).max(1e-5);
    let mut out = Vec::with_capacity(stops.len() + 1);
    if range_start > 0.0 {
        if let Some(first) = stops.first() {
            out.push(tiny_skia::GradientStop::new(
                0.0,
                to_skia_color(first.color, opacity),
            ));
        }
    }
    for s in stops {
        let pos = (range_start + s.offset.clamp(0.0, 1.0) * span).clamp(0.0, 1.0);
        out.push(tiny_skia::GradientStop::new(
            pos,
            to_skia_color(s.color, opacity),
        ));
    }
    out
}

#[inline]
pub(super) fn sd_round_rect_prenorm(px: f32, py: f32, hw: f32, hh: f32, nr: [f32; 4]) -> f32 {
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
pub(super) fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() <= 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn project_aabb(
    tx: Affine2,
    (cx, cy): (f32, f32),
    (ext_x, ext_y): (f32, f32),
    (pw, ph): (i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let (scx, scy) = tx.transform_point(cx, cy);
    let rx = tx.a.abs() * ext_x + tx.c.abs() * ext_y;
    let ry = tx.b.abs() * ext_x + tx.d.abs() * ext_y;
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

pub(super) fn row_linear_inner_skip(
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

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
pub(super) fn eval_outer_shadow_prenorm(
    lx: f32,
    ly: f32,
    hw: f32,
    hh: f32,
    (box_nr, sh_nr): ([f32; 4], [f32; 4]),
    sh: BoxShadow,
    blur: f32,
    aa: f32,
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

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
pub(super) fn eval_inset_shadow_prenorm(
    lx: f32,
    ly: f32,
    hw: f32,
    hh: f32,
    (pad_nr, cut_nr): ([f32; 4], [f32; 4]),
    bw: f32,
    sh: BoxShadow,
    blur: f32,
    aa: f32,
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

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
pub(super) fn eval_outer_shadow_cov(
    lx: f32,
    ly: f32,
    hw: f32,
    hh: f32,
    radii: [f32; 4],
    sh: BoxShadow,
    blur: f32,
    aa: f32,
) -> f32 {
    let box_nr = normalize_radii_4(2.0 * hw, 2.0 * hh, radii);
    let sh_hw = (hw + sh.spread_radius).max(0.0);
    let sh_hh = (hh + sh.spread_radius).max(0.0);
    let sh_nr = normalize_radii_4(
        2.0 * sh_hw,
        2.0 * sh_hh,
        radii.map(|r| (r + sh.spread_radius).max(0.0)),
    );
    eval_outer_shadow_prenorm(lx, ly, hw, hh, (box_nr, sh_nr), sh, blur, aa)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
pub(super) fn eval_inset_shadow_cov(
    lx: f32,
    ly: f32,
    hw: f32,
    hh: f32,
    radii: [f32; 4],
    bw: f32,
    sh: BoxShadow,
    blur: f32,
    aa: f32,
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
    eval_inset_shadow_prenorm(lx, ly, hw, hh, (pad_nr, cut_nr), bw, sh, blur, aa)
}
