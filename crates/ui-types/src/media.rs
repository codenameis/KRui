//! Retained raster image (`<img>`), external GPU texture (`ExternalTexture`), and
//! compiled vector `<svg>` template primitives shared across `krui-core` and `krui-web`.

pub(crate) mod image;

use crate::canvas_2d::{
    CanvasCommand, CanvasContext2D, CanvasFillRule, CanvasLineCap, CanvasLineJoin, PathSegment,
};
pub use image::{DecodedImage, ExternalTextureId, ImageId, ImageSource};
use krui_style::{Color, LayoutRect, ObjectFit};
use std::sync::Arc;

/// Vector paint color in a compiled `<svg>` template (explicit CSS color or `currentColor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SvgColor {
    /// Explicit CSS color.
    Explicit(Color),
    /// Inherited from the element's resolved CSS `color`.
    CurrentColor,
}

impl SvgColor {
    /// Resolves `self` against the node's effective text `color`.
    pub const fn resolve(self, current_color: Color) -> Color {
        match self {
            Self::Explicit(c) => c,
            Self::CurrentColor => current_color,
        }
    }
}

/// Single scalable vector drawing operation in a [`SvgVectorTemplate`]'s `viewBox` coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum SvgVectorOp {
    /// Filled rounded rectangle.
    FillRect {
        /// Left X in viewBox coordinates.
        x: f32,
        /// Top Y in viewBox coordinates.
        y: f32,
        /// Width in viewBox coordinates.
        w: f32,
        /// Height in viewBox coordinates.
        h: f32,
        /// Corner radius in viewBox coordinates.
        radius: f32,
        /// Fill color.
        color: SvgColor,
    },
    /// Stroked rectangle.
    StrokeRect {
        /// Left X in viewBox coordinates.
        x: f32,
        /// Top Y in viewBox coordinates.
        y: f32,
        /// Width in viewBox coordinates.
        w: f32,
        /// Height in viewBox coordinates.
        h: f32,
        /// Stroke width in viewBox coordinates.
        line_width: f32,
        /// Stroke color.
        color: SvgColor,
    },
    /// Filled circle.
    FillCircle {
        /// Center X in viewBox coordinates.
        cx: f32,
        /// Center Y in viewBox coordinates.
        cy: f32,
        /// Radius in viewBox coordinates.
        radius: f32,
        /// Fill color.
        color: SvgColor,
    },
    /// Stroked circle.
    StrokeCircle {
        /// Center X in viewBox coordinates.
        cx: f32,
        /// Center Y in viewBox coordinates.
        cy: f32,
        /// Radius in viewBox coordinates.
        radius: f32,
        /// Stroke width in viewBox coordinates.
        line_width: f32,
        /// Stroke color.
        color: SvgColor,
    },
    /// Filled vector path.
    FillPath {
        /// Path segments in viewBox coordinates.
        segments: Vec<PathSegment>,
        /// SVG `fill-rule` parity (`NonZero` or `EvenOdd`).
        fill_rule: CanvasFillRule,
        /// Fill color.
        color: SvgColor,
    },
    /// Stroked vector path.
    StrokePath {
        /// Path segments in viewBox coordinates.
        segments: Vec<PathSegment>,
        /// Stroke width in viewBox coordinates.
        line_width: f32,
        /// Stroke endpoint cap style (`stroke-linecap`).
        line_cap: CanvasLineCap,
        /// Stroke corner join style (`stroke-linejoin`).
        line_join: CanvasLineJoin,
        /// Stroke color.
        color: SvgColor,
    },
}

/// Resolution-independent vector icon template compiled from `<svg>` at compile time or preview mount.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgVectorTemplate {
    /// ViewBox `(min_x, min_y, width, height)`.
    pub view_box: [f32; 4],
    /// Intrinsic CSS `width`/`height` fallback in logical px.
    pub intrinsic_size: (f32, f32),
    /// Ordered vector drawing operations inside `view_box`.
    pub ops: Arc<[SvgVectorOp]>,
}

impl SvgVectorTemplate {
    /// Materializes `self` into scaled [`CanvasCommand`]s for `rect` and `current_color`.
    pub fn to_canvas_commands(&self, rect: LayoutRect, current_color: Color) -> Vec<CanvasCommand> {
        let [vb_x, vb_y, vb_w, vb_h] = self.view_box;
        if !(vb_x.is_finite()
            && vb_y.is_finite()
            && vb_w.is_finite()
            && vb_h.is_finite()
            && rect.x.is_finite()
            && rect.y.is_finite()
            && rect.width.is_finite()
            && rect.height.is_finite()
            && vb_w > 0.0
            && vb_h > 0.0
            && rect.width > 0.0
            && rect.height > 0.0)
        {
            return Vec::new();
        }
        let scale = (rect.width / vb_w).min(rect.height / vb_h);
        let ox = (rect.width - vb_w * scale) * 0.5 - vb_x * scale;
        let oy = (rect.height - vb_h * scale) * 0.5 - vb_y * scale;
        let mut ctx = CanvasContext2D::with_size(rect.width, rect.height);
        let tf = SvgTransform {
            scale,
            ox,
            oy,
            current_color,
        };
        for op in self.ops.iter() {
            emit_scaled_svg_op(&mut ctx, op, tf);
        }
        ctx.into_commands()
    }
}

#[derive(Clone, Copy)]
struct SvgTransform {
    scale: f32,
    ox: f32,
    oy: f32,
    current_color: Color,
}

#[derive(Clone, Copy)]
struct SvgStrokeSpec {
    line_width: f32,
    line_cap: crate::canvas_2d::CanvasLineCap,
    line_join: crate::canvas_2d::CanvasLineJoin,
    color: crate::media::SvgColor,
}

fn emit_scaled_svg_op(ctx: &mut CanvasContext2D, op: &SvgVectorOp, tf: SvgTransform) {
    match op {
        SvgVectorOp::FillPath {
            segments,
            fill_rule,
            color,
        } => emit_fill_path(ctx, segments, *fill_rule, *color, tf),
        SvgVectorOp::StrokePath {
            segments,
            line_width,
            line_cap,
            line_join,
            color,
        } => emit_stroke_path(
            ctx,
            segments,
            SvgStrokeSpec {
                line_width: *line_width,
                line_cap: *line_cap,
                line_join: *line_join,
                color: *color,
            },
            tf,
        ),
        _ => emit_scaled_svg_primitive(ctx, op, tf),
    }
}

fn emit_scaled_svg_primitive(ctx: &mut CanvasContext2D, op: &SvgVectorOp, tf: SvgTransform) {
    match op {
        SvgVectorOp::FillRect {
            x,
            y,
            w,
            h,
            radius,
            color,
        } => {
            ctx.fill_rounded_rect(
                krui_style::LayoutRect {
                    x: x * tf.scale + tf.ox,
                    y: y * tf.scale + tf.oy,
                    width: w * tf.scale,
                    height: h * tf.scale,
                },
                radius * tf.scale,
                color.resolve(tf.current_color),
            );
        }
        SvgVectorOp::StrokeRect {
            x,
            y,
            w,
            h,
            line_width,
            color,
        } => {
            if !(*line_width > 0.0 && line_width.is_finite()) {
                return;
            }
            ctx.stroke_rect(
                krui_style::LayoutRect {
                    x: x * tf.scale + tf.ox,
                    y: y * tf.scale + tf.oy,
                    width: w * tf.scale,
                    height: h * tf.scale,
                },
                (line_width * tf.scale).max(0.05),
                color.resolve(tf.current_color),
            );
        }
        SvgVectorOp::FillCircle {
            cx,
            cy,
            radius,
            color,
        } => ctx.fill_circle(
            cx * tf.scale + tf.ox,
            cy * tf.scale + tf.oy,
            radius * tf.scale,
            color.resolve(tf.current_color),
        ),
        SvgVectorOp::StrokeCircle {
            cx,
            cy,
            radius,
            line_width,
            color,
        } => {
            if !(*line_width > 0.0 && line_width.is_finite()) {
                return;
            }
            ctx.stroke_circle(
                cx * tf.scale + tf.ox,
                cy * tf.scale + tf.oy,
                radius * tf.scale,
                (line_width * tf.scale).max(0.05),
                color.resolve(tf.current_color),
            );
        }
        SvgVectorOp::FillPath { .. } | SvgVectorOp::StrokePath { .. } => {}
    }
}

fn emit_fill_path(
    ctx: &mut CanvasContext2D,
    segments: &[PathSegment],
    fill_rule: crate::canvas_2d::CanvasFillRule,
    color: crate::media::SvgColor,
    tf: SvgTransform,
) {
    ctx.set_fill_rule(fill_rule);
    replay_scaled_path(ctx, segments, tf.scale, tf.ox, tf.oy);
    ctx.fill_path(color.resolve(tf.current_color));
}

fn emit_stroke_path(
    ctx: &mut CanvasContext2D,
    segments: &[PathSegment],
    stroke: SvgStrokeSpec,
    tf: SvgTransform,
) {
    if !(stroke.line_width.is_finite() && stroke.line_width > 0.0) {
        return;
    }
    ctx.set_line_cap(stroke.line_cap);
    ctx.set_line_join(stroke.line_join);
    replay_scaled_path(ctx, segments, tf.scale, tf.ox, tf.oy);
    ctx.stroke_path(
        (stroke.line_width * tf.scale).max(0.05),
        stroke.color.resolve(tf.current_color),
    );
}

fn replay_scaled_path(
    ctx: &mut CanvasContext2D,
    segments: &[PathSegment],
    s: f32,
    ox: f32,
    oy: f32,
) {
    ctx.begin_path();
    for &seg in segments {
        match seg {
            PathSegment::MoveTo(x, y) => ctx.move_to(x * s + ox, y * s + oy),
            PathSegment::LineTo(x, y) => ctx.line_to(x * s + ox, y * s + oy),
            PathSegment::QuadTo { cx, cy, x, y } => {
                ctx.quad_to(cx * s + ox, cy * s + oy, x * s + ox, y * s + oy)
            }
            PathSegment::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            } => ctx.bezier_curve_to(
                [c1x * s + ox, c1y * s + oy],
                [c2x * s + ox, c2y * s + oy],
                [x * s + ox, y * s + oy],
            ),
            PathSegment::Arc {
                cx,
                cy,
                rx,
                ry,
                start_rad,
                sweep_rad,
                x_rotation_rad,
            } => ctx.ellipse_arc(
                [cx * s + ox, cy * s + oy],
                [rx * s, ry * s],
                (start_rad, sweep_rad),
                x_rotation_rad,
            ),
            PathSegment::Close => ctx.close_path(),
        }
    }
}

/// Computes destination rectangle and normalized UV crop `[u0, v0, u1, v1]` for `fit`.
pub fn compute_object_fit_placement(
    box_rect: LayoutRect,
    src_w: f32,
    src_h: f32,
    fit: ObjectFit,
) -> (LayoutRect, [f32; 4]) {
    if !(box_rect.x.is_finite()
        && box_rect.y.is_finite()
        && box_rect.width.is_finite()
        && box_rect.height.is_finite()
        && src_w.is_finite()
        && src_h.is_finite()
        && box_rect.width > 0.0
        && box_rect.height > 0.0
        && src_w > 0.0
        && src_h > 0.0)
    {
        return (box_rect, [0.0, 0.0, 1.0, 1.0]);
    }
    match fit {
        ObjectFit::Fill => (box_rect, [0.0, 0.0, 1.0, 1.0]),
        ObjectFit::Contain | ObjectFit::ScaleDown => {
            let max_scale = if fit == ObjectFit::ScaleDown {
                1.0_f32
            } else {
                f32::INFINITY
            };
            let scale = (box_rect.width / src_w)
                .min(box_rect.height / src_h)
                .min(max_scale);
            let (dw, dh) = (src_w * scale, src_h * scale);
            (
                LayoutRect {
                    x: box_rect.x + (box_rect.width - dw) * 0.5,
                    y: box_rect.y + (box_rect.height - dh) * 0.5,
                    width: dw,
                    height: dh,
                },
                [0.0, 0.0, 1.0, 1.0],
            )
        }
        ObjectFit::Cover => {
            let box_ar = box_rect.width / box_rect.height;
            let src_ar = src_w / src_h;
            if (src_ar - box_ar).abs() < 1e-5 {
                (box_rect, [0.0, 0.0, 1.0, 1.0])
            } else if src_ar > box_ar {
                let vis_u = (box_ar / src_ar).clamp(0.0, 1.0);
                let pad = (1.0 - vis_u) * 0.5;
                (box_rect, [pad, 0.0, 1.0 - pad, 1.0])
            } else {
                let vis_v = (src_ar / box_ar).clamp(0.0, 1.0);
                let pad = (1.0 - vis_v) * 0.5;
                (box_rect, [0.0, pad, 1.0, 1.0 - pad])
            }
        }
        ObjectFit::None => compute_object_fit_none(box_rect, src_w, src_h),
    }
}

fn compute_object_fit_none(box_rect: LayoutRect, src_w: f32, src_h: f32) -> (LayoutRect, [f32; 4]) {
    let (dx, dw, u0, u1) = if src_w <= box_rect.width {
        (box_rect.x + (box_rect.width - src_w) * 0.5, src_w, 0.0, 1.0)
    } else {
        let vis_u = (box_rect.width / src_w).clamp(0.0, 1.0);
        let pad = (1.0 - vis_u) * 0.5;
        (box_rect.x, box_rect.width, pad, 1.0 - pad)
    };
    let (dy, dh, v0, v1) = if src_h <= box_rect.height {
        (
            box_rect.y + (box_rect.height - src_h) * 0.5,
            src_h,
            0.0,
            1.0,
        )
    } else {
        let vis_v = (box_rect.height / src_h).clamp(0.0, 1.0);
        let pad = (1.0 - vis_v) * 0.5;
        (box_rect.y, box_rect.height, pad, 1.0 - pad)
    };
    (
        LayoutRect {
            x: dx,
            y: dy,
            width: dw,
            height: dh,
        },
        [u0, v0, u1, v1],
    )
}
