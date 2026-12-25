//! Runtime standalone `.svg` XML parser (`svg-runtime` feature).

use crate::asset_loader::MAX_SVG_ASSET_BYTES;
use crate::media::{SvgVectorOp, SvgVectorTemplate};
use crate::svg_primitives::{
    build_svg_ellipse_segments, parse_svg_fill_rule, parse_svg_length, parse_svg_line_cap,
    parse_svg_line_join, parse_svg_paint, parse_svg_points, parse_svg_view_box,
    push_svg_circle_ops, push_svg_line_ops, push_svg_path_ops, push_svg_rect_ops, SvgPaintState,
};
use crate::svg_runtime_path::parse_svg_path_data;
use crate::svg_runtime_xml::{
    consume_closing_tag, find_attr, parse_open_tag, skip_until_closing_tag, skip_ws_comments_pis,
    OpenTag,
};
use std::sync::Arc;

const MAX_SVG_DEPTH: usize = 64;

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
        let Some(rest) = src.get(*cursor..) else {
            break;
        };
        if !rest.starts_with('<') {
            if let Some(next_lt) = rest.find('<') {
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

fn extract_root_svg_state(attrs: &[(String, String)]) -> ([f32; 4], (f32, f32), SvgPaintState) {
    let w_attr = find_attr(attrs, "width").and_then(|v| parse_svg_length(v).ok());
    let h_attr = find_attr(attrs, "height").and_then(|v| parse_svg_length(v).ok());
    let vb = find_attr(attrs, "viewBox")
        .and_then(|v| parse_svg_view_box(v).ok())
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
    let base = apply_paint_attrs(attrs, SvgPaintState::default());
    (vb, intrinsic, base)
}

fn parse_children(
    src: &str,
    cursor: &mut usize,
    depth: usize,
    inherit: SvgPaintState,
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
        let Some(rest) = src.get(*cursor..) else {
            break;
        };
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
    inherit: SvgPaintState,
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
    paint: SvgPaintState,
    ops: &mut Vec<SvgVectorOp>,
) -> Result<(), String> {
    match tag {
        "path" => {
            if let Some(d) = find_attr(attrs, "d") {
                let segs = parse_svg_path_data(d)?;
                push_svg_path_ops(ops, segs, paint);
            }
        }
        "rect" => emit_rect(attrs, paint, ops),
        "circle" => emit_circle(attrs, paint, ops),
        "ellipse" => emit_ellipse(attrs, paint, ops),
        "line" => emit_line(attrs, paint, ops),
        "polyline" | "polygon" => {
            if let Some(pts) = find_attr(attrs, "points") {
                if let Ok(segs) = parse_svg_points(pts, tag == "polygon") {
                    push_svg_path_ops(ops, segs, paint);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn emit_rect(attrs: &[(String, String)], paint: SvgPaintState, ops: &mut Vec<SvgVectorOp>) {
    let x = find_attr(attrs, "x")
        .and_then(|v| parse_svg_length(v).ok())
        .unwrap_or(0.0);
    let y = find_attr(attrs, "y")
        .and_then(|v| parse_svg_length(v).ok())
        .unwrap_or(0.0);
    let Some(w) = find_attr(attrs, "width").and_then(|v| parse_svg_length(v).ok()) else {
        return;
    };
    let Some(h) = find_attr(attrs, "height").and_then(|v| parse_svg_length(v).ok()) else {
        return;
    };
    if w < 0.0 || h < 0.0 {
        return;
    }
    let rx = find_attr(attrs, "rx").and_then(|v| parse_svg_length(v).ok());
    let ry = find_attr(attrs, "ry").and_then(|v| parse_svg_length(v).ok());
    let radius = rx.or(ry).unwrap_or(0.0).max(0.0);
    push_svg_rect_ops(
        ops,
        krui_style::LayoutRect {
            x,
            y,
            width: w,
            height: h,
        },
        radius,
        paint,
    );
}

fn emit_circle(attrs: &[(String, String)], paint: SvgPaintState, ops: &mut Vec<SvgVectorOp>) {
    let cx = find_attr(attrs, "cx")
        .and_then(|v| parse_svg_length(v).ok())
        .unwrap_or(0.0);
    let cy = find_attr(attrs, "cy")
        .and_then(|v| parse_svg_length(v).ok())
        .unwrap_or(0.0);
    let Some(r) = find_attr(attrs, "r").and_then(|v| parse_svg_length(v).ok()) else {
        return;
    };
    if r < 0.0 {
        return;
    }
    push_svg_circle_ops(ops, cx, cy, r, paint);
}

fn emit_ellipse(attrs: &[(String, String)], paint: SvgPaintState, ops: &mut Vec<SvgVectorOp>) {
    let cx = find_attr(attrs, "cx")
        .and_then(|v| parse_svg_length(v).ok())
        .unwrap_or(0.0);
    let cy = find_attr(attrs, "cy")
        .and_then(|v| parse_svg_length(v).ok())
        .unwrap_or(0.0);
    let Some(rx) = find_attr(attrs, "rx").and_then(|v| parse_svg_length(v).ok()) else {
        return;
    };
    let Some(ry) = find_attr(attrs, "ry").and_then(|v| parse_svg_length(v).ok()) else {
        return;
    };
    if rx < 0.0 || ry < 0.0 {
        return;
    }
    push_svg_path_ops(ops, build_svg_ellipse_segments(cx, cy, rx, ry), paint);
}

fn emit_line(attrs: &[(String, String)], paint: SvgPaintState, ops: &mut Vec<SvgVectorOp>) {
    let x1 = find_attr(attrs, "x1")
        .and_then(|v| parse_svg_length(v).ok())
        .unwrap_or(0.0);
    let y1 = find_attr(attrs, "y1")
        .and_then(|v| parse_svg_length(v).ok())
        .unwrap_or(0.0);
    let x2 = find_attr(attrs, "x2")
        .and_then(|v| parse_svg_length(v).ok())
        .unwrap_or(0.0);
    let y2 = find_attr(attrs, "y2")
        .and_then(|v| parse_svg_length(v).ok())
        .unwrap_or(0.0);
    push_svg_line_ops(ops, x1, y1, x2, y2, paint);
}

fn apply_paint_attrs(attrs: &[(String, String)], base: SvgPaintState) -> SvgPaintState {
    let mut out = base;
    for (k, v) in attrs {
        match k.as_str() {
            "fill" => {
                if let Ok(paint) = parse_svg_paint(v) {
                    out.fill = paint;
                }
            }
            "stroke" => {
                if let Ok(paint) = parse_svg_paint(v) {
                    out.stroke = paint;
                }
            }
            "stroke-width" => {
                if let Some(sw) = parse_svg_length(v).ok().filter(|w| *w >= 0.0) {
                    out.stroke_width = sw;
                }
            }
            "stroke-linecap" => {
                if let Ok(cap) = parse_svg_line_cap(v) {
                    out.line_cap = cap;
                }
            }
            "stroke-linejoin" => {
                if let Ok(join) = parse_svg_line_join(v) {
                    out.line_join = join;
                }
            }
            "fill-rule" => {
                if let Ok(rule) = parse_svg_fill_rule(v) {
                    out.fill_rule = rule;
                }
            }
            _ => {}
        }
    }
    if out.stroke_width == 0.0 {
        out.stroke = None;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::SvgColor;
    use krui_style::Color;

    #[test]
    fn unsupported_url_fill_preserves_inherited_parent_paint() {
        let svg = r##"<svg width="20" height="20"><g fill="#ff0000"><rect width="10" height="10" fill="url(#grad)"/></g></svg>"##;
        let tpl = parse_svg_markup_to_template(svg).expect("parse svg");
        let rect_color = tpl.ops.iter().find_map(|op| match op {
            SvgVectorOp::FillRect { color, .. } => Some(*color),
            _ => None,
        });
        assert_eq!(
            rect_color,
            Some(SvgColor::Explicit(Color::rgb(0xff, 0x00, 0x00))),
            "unsupported fill=url(#grad) must preserve inherited parent fill"
        );
    }

    #[test]
    fn skip_until_closing_tag_ignores_xml_comments_and_cdata() {
        let svg = r##"<svg width="20" height="20"><defs><!-- </defs> --><rect width="5" height="5"/><![CDATA[ </defs> ]]></defs><circle cx="10" cy="10" r="3" fill="#00ff00"/></svg>"##;
        let tpl = parse_svg_markup_to_template(svg).expect("parse svg");
        assert!(
            !tpl.ops
                .iter()
                .any(|op| matches!(op, SvgVectorOp::FillRect { .. })),
            "rect inside <defs> after commented </defs> must remain skipped"
        );
        assert!(
            tpl.ops
                .iter()
                .any(|op| matches!(op, SvgVectorOp::FillCircle { .. })),
            "circle after real </defs> must still be parsed"
        );
    }
}
