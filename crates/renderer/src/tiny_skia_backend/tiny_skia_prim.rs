//! Shared stateless `tiny-skia` geometry, color, path, gradient, and SDF shadow primitives.

use crate::radii::{flatten_arc_to_cubics, normalize_radii_4};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color};
use krui_ui_types::{
    CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin, PathSegment,
};

const CIRCLE_KAPPA: f32 = 0.552_284_8;

#[derive(Clone, Copy)]
pub(super) struct TileCtx {
    pub(super) origin: (i32, i32),
    pub(super) full_vp: (u32, u32),
}

impl TileCtx {
    pub(super) const fn full(full_vp: (u32, u32)) -> Self {
        Self {
            origin: (0, 0),
            full_vp,
        }
    }

    pub(super) fn scale_tx(self, scale: f32) -> Affine2 {
        Affine2::translation(-(self.origin.0 as f32), -(self.origin.1 as f32))
            * Affine2::scale(scale, scale)
    }
}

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
    let a = ((c.a as f32 / 255.0) * crate::radii::clamp01_finite(opacity)).clamp(0.0, 1.0);
    tiny_skia::Color::from_rgba(
        c.r as f32 / 255.0,
        c.g as f32 / 255.0,
        c.b as f32 / 255.0,
        a,
    )
    .unwrap_or(tiny_skia::Color::TRANSPARENT)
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

pub(super) fn stroke_skia_path_styled(
    pixmap: &mut tiny_skia::Pixmap,
    path: &tiny_skia::Path,
    (color, line_width, cap, join): (Color, f32, CanvasLineCap, CanvasLineJoin),
    ctx: SkiaPaintCtx<'_>,
) {
    if !line_width.is_finite() || line_width <= 0.0 {
        return;
    }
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
            let (start, end, skia_stops) = if *r0 > *r1 {
                let rev: Vec<_> = stops
                    .iter()
                    .rev()
                    .map(|s| CanvasGradientStop {
                        offset: 1.0 - s.offset,
                        color: s.color,
                    })
                    .collect();
                (
                    tiny_skia::Point::from_xy(*x1, *y1),
                    tiny_skia::Point::from_xy(*x0, *y0),
                    convert_stops(&rev, opacity, (*r1 / outer_r).clamp(0.0, 1.0), 1.0),
                )
            } else {
                let inner_t = (r0 / outer_r).clamp(0.0, 1.0);
                (
                    tiny_skia::Point::from_xy(*x0, *y0),
                    tiny_skia::Point::from_xy(*x1, *y1),
                    convert_stops(stops, opacity, inner_t, 1.0),
                )
            };
            tiny_skia::RadialGradient::new(
                start,
                end,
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
    if range_start > 0.0
        && let Some(first) = stops.first()
    {
        out.push(tiny_skia::GradientStop::new(
            0.0,
            to_skia_color(first.color, opacity),
        ));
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

mod effects;
pub(super) use self::effects::{
    eval_inset_shadow_cov, eval_inset_shadow_prenorm, eval_outer_shadow_cov,
    eval_outer_shadow_prenorm, project_aabb, row_linear_inner_skip, sd_round_rect_prenorm,
    smoothstep,
};
