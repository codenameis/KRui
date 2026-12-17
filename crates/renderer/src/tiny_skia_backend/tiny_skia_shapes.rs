//! Circular-arc rounded paths, inset border rings, linear gradients,
//! and `<canvas>` path helpers for `TinySkiaRenderer`.

use super::tiny_skia_prim::{
    append_round_rect_4_subpath, build_skia_round_rect, build_skia_round_rect_4, fill_skia_path,
    to_skia_color, to_skia_transform, SkiaPaintCtx,
};
use crate::radii::effective_radii_4;
use krui_core::{CanvasCommand, DrawPrimitive, ResolvedConicGradient, ResolvedRadialGradient};
use krui_layout::LayoutRect;
use krui_style::{Affine2, BoxShadow, Color, LinearGradient};

pub(super) struct StyledBoxSkiaArgs {
    pub rect: LayoutRect,
    pub clip: Option<LayoutRect>,
    pub clip_radius: f32,
    pub clip_radii: [f32; 4],
    pub scaled_transform: Affine2,
    pub scale: f32,
    pub opacity: f32,
    pub background_color: Color,
    pub background_gradient: Option<LinearGradient>,
    pub radial_gradient: Option<ResolvedRadialGradient>,
    pub conic_gradient: Option<ResolvedConicGradient>,
    pub border_color: Color,
    pub border_width: f32,
    pub corner_radii: [f32; 4],
    pub box_shadow: Option<BoxShadow>,
    pub backdrop_blur_px: f32,
}

impl StyledBoxSkiaArgs {
    pub fn from_primitive(prim: &DrawPrimitive, scale: f32, scale_tx: Affine2) -> Option<Self> {
        match prim {
            DrawPrimitive::StyledBox {
                rect,
                clip,
                clip_radius,
                clip_radii,
                transform,
                opacity,
                background_color,
                background_gradient,
                radial_gradient,
                conic_gradient,
                border_color,
                border_width,
                border_radius,
                corner_radii,
                box_shadow,
                backdrop_blur_px,
            } => Some(Self {
                rect: *rect,
                clip: *clip,
                clip_radius: *clip_radius,
                clip_radii: *clip_radii,
                scaled_transform: scale_tx * *transform,
                scale,
                opacity: *opacity,
                background_color: *background_color,
                background_gradient: *background_gradient,
                radial_gradient: *radial_gradient,
                conic_gradient: *conic_gradient,
                border_color: *border_color,
                border_width: *border_width,
                corner_radii: effective_radii_4(*border_radius, *corner_radii),
                box_shadow: *box_shadow,
                backdrop_blur_px: *backdrop_blur_px,
            }),
            _ => None,
        }
    }
}

pub(super) fn fill_gradient_skia(
    pixmap: &mut tiny_skia::Pixmap,
    path: &tiny_skia::Path,
    rect: LayoutRect,
    grad: LinearGradient,
    ctx: SkiaPaintCtx<'_>,
) {
    let SkiaPaintCtx {
        opacity,
        tx: skia_tx,
        mask,
    } = ctx;
    let (sin_a, cos_a) = grad.angle_deg.to_radians().sin_cos();
    let (dx, dy) = (sin_a, -cos_a);
    let (hw, hh) = (0.5 * rect.width, 0.5 * rect.height);
    let half_proj = (dx.abs() * hw + dy.abs() * hh).max(1e-3);
    let (cx, cy) = (rect.x + hw, rect.y + hh);
    let p0 = tiny_skia::Point::from_xy(cx - dx * half_proj, cy - dy * half_proj);
    let mut p1 = tiny_skia::Point::from_xy(cx + dx * half_proj, cy + dy * half_proj);
    let mut stops = Vec::new();
    if !grad.extra_stops.is_empty() {
        grad.extra_stops.with_stops(|raw| {
            let max_p = if grad.repeating {
                raw.last().map_or(1.0, |s| s.position).clamp(1e-4, 1.0)
            } else {
                1.0
            };
            p1 = tiny_skia::Point::from_xy(
                p0.x + (p1.x - p0.x) * max_p,
                p0.y + (p1.y - p0.y) * max_p,
            );
            for s in raw {
                stops.push(tiny_skia::GradientStop::new(
                    (s.position / max_p).clamp(0.0, 1.0),
                    to_skia_color(s.color, opacity),
                ));
            }
        });
    } else {
        let [p0_s, p1_s, p2_s] = grad.stop_positions;
        stops.push(tiny_skia::GradientStop::new(
            p0_s.clamp(0.0, 1.0),
            to_skia_color(grad.start_color, opacity),
        ));
        if let Some(col) = grad.mid_color {
            stops.push(tiny_skia::GradientStop::new(
                p1_s.clamp(0.0, 1.0),
                to_skia_color(col, opacity),
            ));
        }
        stops.push(tiny_skia::GradientStop::new(
            p2_s.clamp(0.0, 1.0),
            to_skia_color(grad.end_color, opacity),
        ));
    }
    let spread = if grad.repeating {
        tiny_skia::SpreadMode::Repeat
    } else {
        tiny_skia::SpreadMode::Pad
    };
    if let Some(shader) =
        tiny_skia::LinearGradient::new(p0, p1, stops, spread, tiny_skia::Transform::identity())
    {
        let paint = tiny_skia::Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        pixmap.fill_path(path, &paint, tiny_skia::FillRule::Winding, skia_tx, mask);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
pub(super) fn fill_inset_border_skia(
    pixmap: &mut tiny_skia::Pixmap,
    rect: LayoutRect,
    radii: [f32; 4],
    bw: f32,
    color: Color,
    opacity: f32,
    skia_tx: tiny_skia::Transform,
    mask: Option<&tiny_skia::Mask>,
) {
    let mut pb = tiny_skia::PathBuilder::new();
    append_round_rect_4_subpath(&mut pb, rect.x, rect.y, rect.width, rect.height, radii);
    let rule = if 2.0 * bw < rect.width.min(rect.height) {
        append_round_rect_4_subpath(
            &mut pb,
            rect.x + bw,
            rect.y + bw,
            rect.width - 2.0 * bw,
            rect.height - 2.0 * bw,
            radii.map(|r| (r - bw).max(0.0)),
        );
        tiny_skia::FillRule::EvenOdd
    } else {
        tiny_skia::FillRule::Winding
    };
    if let Some(ring_path) = pb.finish() {
        let mut paint = tiny_skia::Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(to_skia_color(color, opacity));
        pixmap.fill_path(&ring_path, &paint, rule, skia_tx, mask);
    }
}

fn try_fill_sharp_rect_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask: Option<&tiny_skia::Mask>,
    a: &StyledBoxSkiaArgs,
    skia_tx: tiny_skia::Transform,
) -> bool {
    let tx = a.scaled_transform;
    if a.corner_radii.iter().any(|&r| r > 0.05)
        || a.background_gradient.is_some()
        || a.radial_gradient.is_some()
        || a.conic_gradient.is_some()
        || tx.b.abs() > 1e-5
        || tx.c.abs() > 1e-5
        || tx.a <= 0.0
        || tx.d <= 0.0
    {
        return false;
    }
    if a.background_color.a > 0 {
        let Some(rect) =
            tiny_skia::Rect::from_xywh(a.rect.x, a.rect.y, a.rect.width, a.rect.height)
        else {
            return false;
        };
        let opaque = a.background_color.a == 255 && a.opacity >= 0.999;
        let x0 = tx.a * a.rect.x + tx.tx;
        let y0 = tx.d * a.rect.y + tx.ty;
        let pw = pixmap.width() as f32;
        let ph = pixmap.height() as f32;
        if mask.is_none()
            && opaque
            && x0 <= 0.0
            && y0 <= 0.0
            && x0 + tx.a * a.rect.width >= pw
            && y0 + tx.d * a.rect.height >= ph
        {
            pixmap.fill(to_skia_color(a.background_color, 1.0));
        } else {
            let mut paint = tiny_skia::Paint {
                anti_alias: true,
                ..Default::default()
            };
            paint.set_color(to_skia_color(a.background_color, a.opacity));
            pixmap.fill_rect(rect, &paint, skia_tx, mask);
        }
    }
    true
}

pub(super) fn paint_styled_box_surfaces_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask: Option<&tiny_skia::Mask>,
    a: &StyledBoxSkiaArgs,
) {
    let skia_tx = to_skia_transform(a.scaled_transform);
    if !try_fill_sharp_rect_skia(pixmap, mask, a, skia_tx) {
        let Some(outer_path) = build_skia_round_rect_4(
            a.rect.x,
            a.rect.y,
            a.rect.width,
            a.rect.height,
            a.corner_radii,
        ) else {
            return;
        };
        if a.background_color.a > 0 {
            fill_skia_path(
                pixmap,
                &outer_path,
                a.background_color,
                a.opacity,
                skia_tx,
                mask,
            );
        }
        let ctx = SkiaPaintCtx {
            opacity: a.opacity,
            tx: skia_tx,
            mask,
        };
        if let Some(grad) = a.background_gradient {
            fill_gradient_skia(pixmap, &outer_path, a.rect, grad, ctx);
        }
        if let Some(rg) = a.radial_gradient {
            super::tiny_skia_radial::fill_radial_gradient_skia(
                pixmap,
                &outer_path,
                a.rect,
                rg,
                ctx,
            );
        }
        if let Some(cg) = a.conic_gradient {
            super::tiny_skia_conic::fill_conic_gradient_skia(pixmap, &outer_path, a.rect, cg, ctx);
        }
    }
    if a.border_width > 0.0 && a.border_color.a > 0 {
        fill_inset_border_skia(
            pixmap,
            a.rect,
            a.corner_radii,
            a.border_width,
            a.border_color,
            a.opacity,
            skia_tx,
            mask,
        );
    }
}

pub(super) fn render_canvas_cmd_skia(
    pixmap: &mut tiny_skia::Pixmap,
    cmd: &CanvasCommand,
    skia_tx: tiny_skia::Transform,
    opacity: f32,
    mask: Option<&tiny_skia::Mask>,
) {
    match *cmd {
        CanvasCommand::FillRect {
            x,
            y,
            w,
            h,
            radius,
            color,
        } if w > 0.0 && h > 0.0 => {
            if let Some(p) = build_skia_round_rect(x, y, w, h, radius) {
                fill_skia_path(pixmap, &p, color, opacity, skia_tx, mask);
            }
        }
        CanvasCommand::FillCircle {
            cx,
            cy,
            radius,
            color,
        } if radius > 0.0 => {
            if let Some(p) = tiny_skia::PathBuilder::from_circle(cx, cy, radius) {
                fill_skia_path(pixmap, &p, color, opacity, skia_tx, mask);
            }
        }
        ref other
            if super::tiny_skia_batch::render_canvas_batch_skia(
                pixmap, other, skia_tx, opacity, mask,
            ) => {}
        _ => {
            super::tiny_skia_images::render_canvas_stroke_or_path_skia(
                pixmap, cmd, skia_tx, opacity, mask,
            );
        }
    }
}
