//! Compile-time SVG leaf shape parsing (`<path>`, `<rect>`, `<circle>`, `<ellipse>`, `<line>`, `<polyline>`, `<polygon>`).
//!
//! Delegates path/points parsing and vector-op generation to [`krui_ui_types`] (`svg-runtime`)
//! while enforcing strict attribute allowlists and byte-offset [`CompileError`] diagnostics.

use crate::html::RawAttr;
use crate::svg_compile::{apply_paint_attrs, parse_svg_len, CompiledSvgOp, PaintInherit};
use crate::CompileError;

pub(crate) fn emit_svg_leaf_shape(
    src: &str,
    tag: &str,
    tag_off: usize,
    attrs: &[RawAttr],
    inherit: PaintInherit,
    ops: &mut Vec<CompiledSvgOp>,
) -> Result<(), CompileError> {
    let paint = apply_paint_attrs(src, attrs, inherit)?;
    match tag {
        "path" => {
            validate_shape_attrs(src, tag, attrs, &["d"])?;
            let (d, d_off) = req_str(src, tag_off, attrs, "d")?;
            let segs = krui_ui_types::parse_svg_path_data(&d)
                .map_err(|m| CompileError::at_offset(src, d_off, m))?;
            krui_ui_types::push_svg_path_ops(ops, segs, paint);
        }
        "rect" => emit_svg_rect(src, tag_off, attrs, paint, ops)?,
        "circle" => emit_svg_circle(src, tag_off, attrs, paint, ops)?,
        "ellipse" => emit_svg_ellipse(src, tag_off, attrs, paint, ops)?,
        "line" => emit_svg_line(src, attrs, paint, ops)?,
        "polyline" | "polygon" => {
            validate_shape_attrs(src, tag, attrs, &["points"])?;
            let (pts, off) = req_str(src, tag_off, attrs, "points")?;
            let segs = krui_ui_types::parse_svg_points(&pts, tag == "polygon")
                .map_err(|m| CompileError::at_offset(src, off, m))?;
            krui_ui_types::push_svg_path_ops(ops, segs, paint);
        }
        other => {
            return Err(CompileError::at_offset(
                src,
                tag_off,
                format!("Unsupported SVG element `<{other}>`"),
            ));
        }
    }
    Ok(())
}

fn emit_svg_rect(
    src: &str,
    tag_off: usize,
    attrs: &[RawAttr],
    paint: PaintInherit,
    ops: &mut Vec<CompiledSvgOp>,
) -> Result<(), CompileError> {
    validate_shape_attrs(
        src,
        "rect",
        attrs,
        &["x", "y", "width", "height", "rx", "ry"],
    )?;
    let (x, y) = (
        opt_f32(src, attrs, "x", 0.0)?,
        opt_f32(src, attrs, "y", 0.0)?,
    );
    let (w, h) = (
        req_nonneg_f32(src, tag_off, attrs, "width")?,
        req_nonneg_f32(src, tag_off, attrs, "height")?,
    );
    let rx_opt = opt_nonneg_f32(src, attrs, "rx")?;
    let ry_opt = opt_nonneg_f32(src, attrs, "ry")?;
    let rad = rx_opt.or(ry_opt).unwrap_or(0.0);
    krui_ui_types::push_svg_rect_ops(
        ops,
        krui_ui_types::LayoutRect {
            x,
            y,
            width: w,
            height: h,
        },
        rad,
        paint,
    );
    Ok(())
}

fn emit_svg_circle(
    src: &str,
    tag_off: usize,
    attrs: &[RawAttr],
    paint: PaintInherit,
    ops: &mut Vec<CompiledSvgOp>,
) -> Result<(), CompileError> {
    validate_shape_attrs(src, "circle", attrs, &["cx", "cy", "r"])?;
    let (cx, cy) = (
        opt_f32(src, attrs, "cx", 0.0)?,
        opt_f32(src, attrs, "cy", 0.0)?,
    );
    let r = req_nonneg_f32(src, tag_off, attrs, "r")?;
    krui_ui_types::push_svg_circle_ops(ops, cx, cy, r, paint);
    Ok(())
}

fn emit_svg_line(
    src: &str,
    attrs: &[RawAttr],
    paint: PaintInherit,
    ops: &mut Vec<CompiledSvgOp>,
) -> Result<(), CompileError> {
    validate_shape_attrs(src, "line", attrs, &["x1", "y1", "x2", "y2"])?;
    let (x1, y1) = (
        opt_f32(src, attrs, "x1", 0.0)?,
        opt_f32(src, attrs, "y1", 0.0)?,
    );
    let (x2, y2) = (
        opt_f32(src, attrs, "x2", 0.0)?,
        opt_f32(src, attrs, "y2", 0.0)?,
    );
    krui_ui_types::push_svg_line_ops(ops, x1, y1, x2, y2, paint);
    Ok(())
}

fn emit_svg_ellipse(
    src: &str,
    tag_off: usize,
    attrs: &[RawAttr],
    paint: PaintInherit,
    ops: &mut Vec<CompiledSvgOp>,
) -> Result<(), CompileError> {
    validate_shape_attrs(src, "ellipse", attrs, &["cx", "cy", "rx", "ry"])?;
    let (cx, cy) = (
        opt_f32(src, attrs, "cx", 0.0)?,
        opt_f32(src, attrs, "cy", 0.0)?,
    );
    let (rx, ry) = (
        req_nonneg_f32(src, tag_off, attrs, "rx")?,
        req_nonneg_f32(src, tag_off, attrs, "ry")?,
    );
    let segs = krui_ui_types::build_svg_ellipse_segments(cx, cy, rx, ry);
    krui_ui_types::push_svg_path_ops(ops, segs, paint);
    Ok(())
}

pub(crate) fn validate_shape_attrs(
    src: &str,
    tag: &str,
    attrs: &[RawAttr],
    allowed: &[&str],
) -> Result<(), CompileError> {
    for (k, _, _, off) in attrs {
        if matches!(
            k.as_str(),
            "fill"
                | "stroke"
                | "stroke-width"
                | "stroke-linecap"
                | "stroke-linejoin"
                | "fill-rule"
                | "id"
                | "class"
        ) || allowed.contains(&k.as_str())
        {
            continue;
        }
        return Err(CompileError::at_offset(
            src,
            *off,
            format!("Unsupported or unknown attribute `{k}` on SVG `<{tag}>`"),
        ));
    }
    Ok(())
}

fn req_str(
    src: &str,
    tag_off: usize,
    attrs: &[RawAttr],
    key: &str,
) -> Result<(String, usize), CompileError> {
    attrs
        .iter()
        .find(|(k, _, _, _)| k == key)
        .map(|(_, v, _, off)| (v.clone(), *off))
        .ok_or_else(|| {
            CompileError::at_offset(
                src,
                tag_off,
                format!("Missing required SVG attribute `{key}`"),
            )
        })
}

fn opt_opt_f32(src: &str, attrs: &[RawAttr], key: &str) -> Result<Option<f32>, CompileError> {
    attrs
        .iter()
        .find(|(k, _, _, _)| k == key)
        .map(|(_, v, _, off)| parse_svg_len(src, *off, v))
        .transpose()
}

fn opt_nonneg_f32(src: &str, attrs: &[RawAttr], key: &str) -> Result<Option<f32>, CompileError> {
    let Some((_, v, _, off)) = attrs.iter().find(|(k, _, _, _)| k == key) else {
        return Ok(None);
    };
    let parsed = parse_svg_len(src, *off, v)?;
    if parsed < 0.0 {
        return Err(CompileError::at_offset(
            src,
            *off,
            format!("SVG `{key}` cannot be negative: `{v}`"),
        ));
    }
    Ok(Some(parsed))
}

fn opt_f32(src: &str, attrs: &[RawAttr], key: &str, default: f32) -> Result<f32, CompileError> {
    Ok(opt_opt_f32(src, attrs, key)?.unwrap_or(default))
}

fn req_nonneg_f32(
    src: &str,
    tag_off: usize,
    attrs: &[RawAttr],
    key: &str,
) -> Result<f32, CompileError> {
    let (v, off) = req_str(src, tag_off, attrs, key)?;
    let parsed = parse_svg_len(src, off, &v)?;
    if parsed < 0.0 {
        return Err(CompileError::at_offset(
            src,
            off,
            format!("SVG `{key}` cannot be negative: `{v}`"),
        ));
    }
    Ok(parsed)
}
