//! Runtime standalone `.svg` XML parser (`svg-runtime` feature, zero `krui-compiler` dep).

use crate::asset_loader::MAX_SVG_ASSET_BYTES;
use crate::canvas_2d::{CanvasFillRule, CanvasLineCap, CanvasLineJoin, PathSegment};
use crate::media::{SvgColor, SvgVectorOp, SvgVectorTemplate};
use crate::svg_runtime_path::parse_runtime_svg_path;
use crate::svg_runtime_xml::{
    consume_closing_tag, find_attr, parse_open_tag, skip_until_closing_tag, skip_ws_comments_pis,
    OpenTag,
};
use krui_style::Color;
use std::f32::consts::PI;
use std::sync::Arc;

const MAX_SVG_DEPTH: usize = 64;

#[derive(Clone, Copy)]
struct PaintInherit {
    fill: Option<SvgColor>,
    stroke: Option<SvgColor>,
    stroke_width: f32,
    line_cap: CanvasLineCap,
    line_join: CanvasLineJoin,
    fill_rule: CanvasFillRule,
}

/// Parses standalone SVG XML markup into an [`SvgVectorTemplate`], safely ignoring scripts/styles.
pub fn parse_svg_markup_to_template(svg_text: &str) -> Result<SvgVectorTemplate, String> {
    if svg_text.len() > MAX_SVG_ASSET_BYTES {
        return Err("SVG asset exceeds 2 MiB size limit".to_string());
    }
    let mut cursor = 0usize;
    let root = find_svg_root(svg_text, &mut cursor)?;
    let (view_box, intrinsic_size, base_paint) = extract_root_svg_state(&root.attrs);
    let mut ops = Vec::new();
    if !root.self_closing {
        parse_children(svg_text, &mut cursor, 0, base_paint, &mut ops)?;
    }
    Ok(SvgVectorTemplate {
        view_box,
        intrinsic_size,
        ops: Arc::from(ops),
    })
}

fn find_svg_root(src: &str, cursor: &mut usize) -> Result<OpenTag, String> {
    while *cursor < src.len() {
        skip_ws_comments_pis(src, cursor)?;
        if *cursor >= src.len() {
            break;
        }
        if !src[*cursor..].starts_with('<') {
            if let Some(next_lt) = src[*cursor..].find('<') {
                *cursor += next_lt;
                continue;
            }
            break;
        }
        let open = parse_open_tag(src, cursor)?;
        if open.tag.eq_ignore_ascii_case("svg") {
            return Ok(open);
        }
        if !open.self_closing {
            skip_until_closing_tag(src, cursor, &open.tag, 0);
        }
    }
    Err("missing root `<svg>` element".to_string())
}

fn extract_root_svg_state(attrs: &[(String, String)]) -> ([f32; 4], (f32, f32), PaintInherit) {
    let w_attr = find_attr(attrs, "width").and_then(parse_len);
    let h_attr = find_attr(attrs, "height").and_then(parse_len);
    let vb = find_attr(attrs, "viewBox")
        .and_then(parse_view_box)
        .unwrap_or([
            0.0,
            0.0,
            w_attr.unwrap_or(24.0).max(1.0),
            h_attr.unwrap_or(24.0).max(1.0),
        ]);
    let intrinsic = (
        w_attr.unwrap_or(vb[2]).max(1.0),
        h_attr.unwrap_or(vb[3]).max(1.0),
    );
    let base = apply_paint_attrs(
        attrs,
        PaintInherit {
            fill: Some(SvgColor::CurrentColor),
            stroke: None,
            stroke_width: 1.0,
            line_cap: CanvasLineCap::Butt,
            line_join: CanvasLineJoin::Miter,
            fill_rule: CanvasFillRule::NonZero,
        },
    );
    (vb, intrinsic, base)
}

fn parse_children(
    src: &str,
    cursor: &mut usize,
    depth: usize,
    inherit: PaintInherit,
    ops: &mut Vec<SvgVectorOp>,
) -> Result<(), String> {
    if depth > MAX_SVG_DEPTH {
        return Err("SVG nesting exceeds safe limit".to_string());
    }
    while *cursor < src.len() {
        skip_ws_comments_pis(src, cursor)?;
        if *cursor >= src.len() {
            break;
        }
        let rest = &src[*cursor..];
        if rest.starts_with("</") {
            consume_closing_tag(src, cursor);
            break;
        }
        if !rest.starts_with('<') {
            if let Some(next_lt) = rest.find('<') {
                *cursor += next_lt;
                continue;
            }
            break;
        }
        let open = parse_open_tag(src, cursor)?;
        dispatch_child_element(src, cursor, &open, depth, inherit, ops)?;
    }
    Ok(())
}

fn dispatch_child_element(
    src: &str,
    cursor: &mut usize,
    open: &OpenTag,
    depth: usize,
    inherit: PaintInherit,
    ops: &mut Vec<SvgVectorOp>,
) -> Result<(), String> {
    let tag = open.tag.to_ascii_lowercase();
    if matches!(
        tag.as_str(),
        "script" | "style" | "foreignobject" | "defs" | "title" | "desc" | "metadata"
    ) {
        if !open.self_closing {
            skip_until_closing_tag(src, cursor, &tag, 0);
        }
        return Ok(());
    }
    let paint = apply_paint_attrs(&open.attrs, inherit);
    if tag == "g" || tag == "svg" {
        if !open.self_closing {
            parse_children(src, cursor, depth + 1, paint, ops)?;
        }
        return Ok(());
    }
    emit_shape_element(&tag, &open.attrs, paint, ops)?;
    if !open.self_closing {
        skip_until_closing_tag(src, cursor, &tag, 0);
    }
    Ok(())
}

fn emit_shape_element(
    tag: &str,
    attrs: &[(String, String)],
    paint: PaintInherit,
    ops: &mut Vec<SvgVectorOp>,
) -> Result<(), String> {
    match tag {
        "path" => {
            if let Some(d) = find_attr(attrs, "d") {
                let segs = parse_runtime_svg_path(d)?;
                push_fill_stroke_path(ops, segs, paint);
            }
        }
        "rect" => emit_rect(attrs, paint, ops),
        "circle" => emit_circle(attrs, paint, ops),
        "ellipse" => emit_ellipse(attrs, paint, ops),
        "line" => emit_line(attrs, paint, ops),
        "polyline" | "polygon" => {
            if let Some(pts) = find_attr(attrs, "points") {
                if let Some(segs) = parse_points(pts, tag == "polygon") {
                    push_fill_stroke_path(ops, segs, paint);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn emit_rect(attrs: &[(String, String)], paint: PaintInherit, ops: &mut Vec<SvgVectorOp>) {
    let x = find_attr(attrs, "x").and_then(parse_len).unwrap_or(0.0);
    let y = find_attr(attrs, "y").and_then(parse_len).unwrap_or(0.0);
    let Some(w) = find_attr(attrs, "width").and_then(parse_len) else {
        return;
    };
    let Some(h) = find_attr(attrs, "height").and_then(parse_len) else {
        return;
    };
    if w < 0.0 || h < 0.0 {
        return;
    }
    let rx = find_attr(attrs, "rx").and_then(parse_len);
    let ry = find_attr(attrs, "ry").and_then(parse_len);
    let radius = rx.or(ry).unwrap_or(0.0).max(0.0);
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
    if let Some(color) = paint.stroke {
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

fn emit_circle(attrs: &[(String, String)], paint: PaintInherit, ops: &mut Vec<SvgVectorOp>) {
    let cx = find_attr(attrs, "cx").and_then(parse_len).unwrap_or(0.0);
    let cy = find_attr(attrs, "cy").and_then(parse_len).unwrap_or(0.0);
    let Some(r) = find_attr(attrs, "r").and_then(parse_len) else {
        return;
    };
    if r < 0.0 {
        return;
    }
    if let Some(color) = paint.fill {
        ops.push(SvgVectorOp::FillCircle {
            cx,
            cy,
            radius: r,
            color,
        });
    }
    if let Some(color) = paint.stroke {
        ops.push(SvgVectorOp::StrokeCircle {
            cx,
            cy,
            radius: r,
            line_width: paint.stroke_width,
            color,
        });
    }
}

fn emit_ellipse(attrs: &[(String, String)], paint: PaintInherit, ops: &mut Vec<SvgVectorOp>) {
    let cx = find_attr(attrs, "cx").and_then(parse_len).unwrap_or(0.0);
    let cy = find_attr(attrs, "cy").and_then(parse_len).unwrap_or(0.0);
    let Some(rx) = find_attr(attrs, "rx").and_then(parse_len) else {
        return;
    };
    let Some(ry) = find_attr(attrs, "ry").and_then(parse_len) else {
        return;
    };
    if rx < 0.0 || ry < 0.0 {
        return;
    }
    let segs = vec![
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
    ];
    push_fill_stroke_path(ops, segs, paint);
}

fn emit_line(attrs: &[(String, String)], paint: PaintInherit, ops: &mut Vec<SvgVectorOp>) {
    let x1 = find_attr(attrs, "x1").and_then(parse_len).unwrap_or(0.0);
    let y1 = find_attr(attrs, "y1").and_then(parse_len).unwrap_or(0.0);
    let x2 = find_attr(attrs, "x2").and_then(parse_len).unwrap_or(0.0);
    let y2 = find_attr(attrs, "y2").and_then(parse_len).unwrap_or(0.0);
    if let Some(color) = paint.stroke {
        ops.push(SvgVectorOp::StrokePath {
            segments: vec![PathSegment::MoveTo(x1, y1), PathSegment::LineTo(x2, y2)],
            line_width: paint.stroke_width,
            line_cap: paint.line_cap,
            line_join: paint.line_join,
            color,
        });
    }
}

fn push_fill_stroke_path(
    ops: &mut Vec<SvgVectorOp>,
    segments: Vec<PathSegment>,
    paint: PaintInherit,
) {
    if let Some(color) = paint.fill {
        ops.push(SvgVectorOp::FillPath {
            segments: segments.clone(),
            fill_rule: paint.fill_rule,
            color,
        });
    }
    if let Some(color) = paint.stroke {
        ops.push(SvgVectorOp::StrokePath {
            segments,
            line_width: paint.stroke_width,
            line_cap: paint.line_cap,
            line_join: paint.line_join,
            color,
        });
    }
}

fn apply_paint_attrs(attrs: &[(String, String)], base: PaintInherit) -> PaintInherit {
    let mut out = base;
    for (k, v) in attrs {
        match k.as_str() {
            "fill" => out.fill = parse_paint(v),
            "stroke" => out.stroke = parse_paint(v),
            "stroke-width" => {
                if let Some(sw) = parse_len(v).filter(|w| *w >= 0.0) {
                    out.stroke_width = sw;
                }
            }
            "stroke-linecap" => match v.trim().to_ascii_lowercase().as_str() {
                "round" => out.line_cap = CanvasLineCap::Round,
                "square" => out.line_cap = CanvasLineCap::Square,
                "butt" => out.line_cap = CanvasLineCap::Butt,
                _ => {}
            },
            "stroke-linejoin" => match v.trim().to_ascii_lowercase().as_str() {
                "round" => out.line_join = CanvasLineJoin::Round,
                "bevel" => out.line_join = CanvasLineJoin::Bevel,
                "miter" => out.line_join = CanvasLineJoin::Miter,
                _ => {}
            },
            "fill-rule" => match v.trim().to_ascii_lowercase().as_str() {
                "evenodd" => out.fill_rule = CanvasFillRule::EvenOdd,
                "nonzero" => out.fill_rule = CanvasFillRule::NonZero,
                _ => {}
            },
            _ => {}
        }
    }
    if out.stroke_width == 0.0 {
        out.stroke = None;
    }
    out
}

fn parse_paint(raw: &str) -> Option<SvgColor> {
    let t = raw.trim();
    if t.eq_ignore_ascii_case("none") || t.eq_ignore_ascii_case("transparent") {
        return None;
    }
    if t.eq_ignore_ascii_case("currentcolor") {
        return Some(SvgColor::CurrentColor);
    }
    Color::parse_css(t).map(SvgColor::Explicit)
}

fn parse_len(raw: &str) -> Option<f32> {
    let t = raw.trim().strip_suffix("px").unwrap_or(raw.trim()).trim();
    t.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn parse_view_box(raw: &str) -> Option<[f32; 4]> {
    let vals: Vec<f32> = raw
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    if vals.len() == 4 && vals.iter().all(|v| v.is_finite()) && vals[2] > 0.0 && vals[3] > 0.0 {
        Some([vals[0], vals[1], vals[2], vals[3]])
    } else {
        None
    }
}

fn parse_points(raw: &str, close: bool) -> Option<Vec<PathSegment>> {
    let vals: Vec<f32> = raw
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    if vals.len() < 4 || !vals.len().is_multiple_of(2) || vals.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mut segs = Vec::with_capacity(vals.len() / 2 + 1);
    segs.push(PathSegment::MoveTo(vals[0], vals[1]));
    for &[x, y] in vals[2..].as_chunks::<2>().0 {
        segs.push(PathSegment::LineTo(x, y));
    }
    if close {
        segs.push(PathSegment::Close);
    }
    Some(segs)
}
