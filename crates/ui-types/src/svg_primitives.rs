//! Shared SVG primitive parsers and vector-op builders (`svg-runtime` feature).
//!
//! Used as the single source of truth by the standalone runtime `.svg` XML parser (`svg_runtime_parse`).

use crate::canvas_2d::{CanvasFillRule, CanvasLineCap, CanvasLineJoin, PathSegment};
use crate::media::{SvgColor, SvgVectorOp};
use krui_style::{Color, LayoutRect};
use std::f32::consts::PI;

/// Inherited SVG presentation paint state shared by compile-time and runtime SVG parsers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SvgPaintState {
    /// Active fill paint (`None` when `fill="none"`).
    pub fill: Option<SvgColor>,
    /// Active stroke paint (`None` when `stroke="none"` or `stroke-width="0"`).
    pub stroke: Option<SvgColor>,
    /// Active stroke width in `viewBox` units.
    pub stroke_width: f32,
    /// Active `stroke-linecap` style.
    pub line_cap: CanvasLineCap,
    /// Active `stroke-linejoin` style.
    pub line_join: CanvasLineJoin,
    /// Active `fill-rule` winding parity.
    pub fill_rule: CanvasFillRule,
}

impl Default for SvgPaintState {
    fn default() -> Self {
        Self {
            fill: Some(SvgColor::CurrentColor),
            stroke: None,
            stroke_width: 1.0,
            line_cap: CanvasLineCap::Butt,
            line_join: CanvasLineJoin::Miter,
            fill_rule: CanvasFillRule::NonZero,
        }
    }
}

#[inline]
fn visible_stroke(paint: SvgPaintState) -> Option<SvgColor> {
    (paint.stroke_width.is_finite() && paint.stroke_width > 0.0)
        .then_some(paint.stroke)
        .flatten()
}

/// Appends fill and stroke operations for an SVG rectangle `rect` to `ops`.
pub fn push_svg_rect_ops(
    ops: &mut Vec<SvgVectorOp>,
    rect: LayoutRect,
    radius: f32,
    paint: SvgPaintState,
) {
    let LayoutRect {
        x,
        y,
        width: w,
        height: h,
    } = rect;
    if let Some(color) = paint.fill {
        ops.push(SvgVectorOp::FillRect {
            x,
            y,
            w,
            h,
            radius,
            color,
        });
    }
    if let Some(color) = visible_stroke(paint) {
        if paint.line_join != CanvasLineJoin::Miter && radius <= 0.05 {
            ops.push(SvgVectorOp::StrokePath {
                segments: vec![
                    PathSegment::MoveTo(x, y),
                    PathSegment::LineTo(x + w, y),
                    PathSegment::LineTo(x + w, y + h),
                    PathSegment::LineTo(x, y + h),
                    PathSegment::Close,
                ],
                line_width: paint.stroke_width,
                line_cap: paint.line_cap,
                line_join: paint.line_join,
                color,
            });
        } else {
            ops.push(SvgVectorOp::StrokeRect {
                x,
                y,
                w,
                h,
                line_width: paint.stroke_width,
                color,
            });
        }
    }
}

/// Appends fill and stroke operations for an SVG circle to `ops`.
pub fn push_svg_circle_ops(
    ops: &mut Vec<SvgVectorOp>,
    cx: f32,
    cy: f32,
    radius: f32,
    paint: SvgPaintState,
) {
    if let Some(color) = paint.fill {
        ops.push(SvgVectorOp::FillCircle {
            cx,
            cy,
            radius,
            color,
        });
    }
    if let Some(color) = visible_stroke(paint) {
        ops.push(SvgVectorOp::StrokeCircle {
            cx,
            cy,
            radius,
            line_width: paint.stroke_width,
            color,
        });
    }
}

/// Appends a stroke operation for an SVG `<line>` segment to `ops`.
pub fn push_svg_line_ops(
    ops: &mut Vec<SvgVectorOp>,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    paint: SvgPaintState,
) {
    if let Some(color) = visible_stroke(paint) {
        ops.push(SvgVectorOp::StrokePath {
            segments: vec![PathSegment::MoveTo(x1, y1), PathSegment::LineTo(x2, y2)],
            line_width: paint.stroke_width,
            line_cap: paint.line_cap,
            line_join: paint.line_join,
            color,
        });
    }
}

/// Builds closed arc [`PathSegment`]s representing an axis-aligned SVG `<ellipse>`.
pub fn build_svg_ellipse_segments(cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<PathSegment> {
    vec![
        PathSegment::MoveTo(cx + rx, cy),
        PathSegment::Arc {
            cx,
            cy,
            rx,
            ry,
            start_rad: 0.0,
            sweep_rad: PI,
            x_rotation_rad: 0.0,
        },
        PathSegment::Arc {
            cx,
            cy,
            rx,
            ry,
            start_rad: PI,
            sweep_rad: PI,
            x_rotation_rad: 0.0,
        },
        PathSegment::Close,
    ]
}

/// Appends fill and stroke path operations for `segments` using `paint`.
pub fn push_svg_path_ops(
    ops: &mut Vec<SvgVectorOp>,
    segments: Vec<PathSegment>,
    paint: SvgPaintState,
) {
    if let Some(color) = paint.fill {
        ops.push(SvgVectorOp::FillPath {
            segments: segments.clone(),
            fill_rule: paint.fill_rule,
            color,
        });
    }
    if let Some(color) = visible_stroke(paint) {
        ops.push(SvgVectorOp::StrokePath {
            segments,
            line_width: paint.stroke_width,
            line_cap: paint.line_cap,
            line_join: paint.line_join,
            color,
        });
    }
}

/// Parses an SVG `stroke-linecap` value (`butt`, `round`, `square`).
pub fn parse_svg_line_cap(raw: &str) -> Result<CanvasLineCap, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "butt" => Ok(CanvasLineCap::Butt),
        "round" => Ok(CanvasLineCap::Round),
        "square" => Ok(CanvasLineCap::Square),
        _ => Err(format!(
            "Invalid SVG `stroke-linecap` `{raw}` (expected `butt`, `round`, or `square`)"
        )),
    }
}

/// Parses an SVG `stroke-linejoin` value (`miter`, `round`, `bevel`).
pub fn parse_svg_line_join(raw: &str) -> Result<CanvasLineJoin, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "miter" => Ok(CanvasLineJoin::Miter),
        "round" => Ok(CanvasLineJoin::Round),
        "bevel" => Ok(CanvasLineJoin::Bevel),
        _ => Err(format!(
            "Invalid SVG `stroke-linejoin` `{raw}` (expected `miter`, `round`, or `bevel`)"
        )),
    }
}

/// Parses an SVG `fill-rule` value (`nonzero`, `evenodd`).
pub fn parse_svg_fill_rule(raw: &str) -> Result<CanvasFillRule, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "nonzero" => Ok(CanvasFillRule::NonZero),
        "evenodd" => Ok(CanvasFillRule::EvenOdd),
        _ => Err(format!(
            "Invalid SVG `fill-rule` `{raw}` (expected `nonzero` or `evenodd`)"
        )),
    }
}

/// Parses `"none"`, `"transparent"`, `"currentColor"`, or any CSS color accepted by [`Color::parse_css`].
pub fn parse_svg_paint(raw: &str) -> Result<Option<SvgColor>, String> {
    let t = raw.trim();
    if t.eq_ignore_ascii_case("none") || t.eq_ignore_ascii_case("transparent") {
        return Ok(None);
    }
    if t.eq_ignore_ascii_case("currentcolor") {
        return Ok(Some(SvgColor::CurrentColor));
    }
    Color::parse_css(t)
        .map(|c| Some(SvgColor::Explicit(c)))
        .ok_or_else(|| format!("Invalid SVG paint color `{raw}`"))
}

/// Parses a finite SVG numeric length (stripping an optional trailing `px`).
pub fn parse_svg_length(raw: &str) -> Result<f32, String> {
    let t = raw.trim().strip_suffix("px").unwrap_or(raw.trim()).trim();
    let val = t
        .parse::<f32>()
        .map_err(|_| format!("Invalid numeric SVG length `{raw}`"))?;
    if !val.is_finite() {
        return Err(format!("Non-finite SVG length `{raw}`"));
    }
    Ok(val)
}

/// Parses an SVG `viewBox="min_x min_y width height"` attribute.
pub fn parse_svg_view_box(raw: &str) -> Result<[f32; 4], String> {
    let nums: Result<Vec<f32>, _> = raw
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(str::parse::<f32>)
        .collect();
    let vals = nums.map_err(|_| format!("Invalid SVG `viewBox` `{raw}`"))?;
    if vals.len() != 4 || vals.iter().any(|v| !v.is_finite()) || vals[2] <= 0.0 || vals[3] <= 0.0 {
        return Err(format!(
            "SVG `viewBox` must be 4 finite numbers `min_x min_y width height` with positive width/height: `{raw}`"
        ));
    }
    Ok([vals[0], vals[1], vals[2], vals[3]])
}

/// Parses an SVG `<polyline>`/`<polygon>` `points="..."` attribute into [`PathSegment`]s.
pub fn parse_svg_points(raw: &str, close: bool) -> Result<Vec<PathSegment>, String> {
    let nums: Result<Vec<f32>, _> = raw
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(str::parse::<f32>)
        .collect();
    let vals = nums.map_err(|_| format!("Invalid SVG `points`: `{raw}`"))?;
    if vals.len() < 4 || !vals.len().is_multiple_of(2) || vals.iter().any(|v| !v.is_finite()) {
        return Err(format!(
            "SVG `points` must contain an even number of >= 4 finite coordinates: `{raw}`"
        ));
    }
    let mut segs = Vec::with_capacity(vals.len() / 2 + 1);
    segs.push(PathSegment::MoveTo(vals[0], vals[1]));
    for &[x, y] in vals[2..].as_chunks::<2>().0 {
        segs.push(PathSegment::LineTo(x, y));
    }
    if close {
        segs.push(PathSegment::Close);
    }
    Ok(segs)
}
