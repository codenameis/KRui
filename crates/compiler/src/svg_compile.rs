//! Compile-time SVG body parser and vector IR generator (`<svg>` -> [`CompiledSvgData`]).
//!
//! Reuses shared vector types and primitive parsers from [`krui_ui_types`] (`svg-runtime`) while
//! preserving strict compile-time validation with byte-offset [`CompileError`] diagnostics.

use crate::html::{consume_closing_tag, parse_tag_open, skip_whitespace_and_comments, RawAttr};
use crate::media_attrs::SvgRootAttrs;
use crate::svg_shapes::emit_svg_leaf_shape;
use crate::CompileError;
use std::sync::Arc;

/// Serializable SVG fill/stroke color (explicit CSS color or `currentColor`).
pub type CompiledSvgColor = krui_ui_types::SvgColor;
/// Serializable SVG `stroke-linecap` mode.
pub type CompiledLineCap = krui_ui_types::CanvasLineCap;
/// Serializable SVG `stroke-linejoin` mode.
pub type CompiledLineJoin = krui_ui_types::CanvasLineJoin;
/// Serializable SVG `fill-rule` parity mode.
pub type CompiledFillRule = krui_ui_types::CanvasFillRule;
/// Serializable normalized absolute SVG path segment.
pub type CompiledPathSegment = krui_ui_types::PathSegment;
/// Serializable vector drawing primitive in a [`CompiledSvgData`].
pub type CompiledSvgOp = krui_ui_types::SvgVectorOp;

/// Compiled resolution-independent vector `<svg>` template stored on [`crate::CompiledNode`].
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledSvgData {
    /// Normalized `[min_x, min_y, width, height]`.
    pub view_box: [f32; 4],
    /// Intrinsic CSS `(width, height)` fallback in logical px.
    pub intrinsic_size: (f32, f32),
    /// Flattened drawing operations in `view_box` coordinates.
    pub ops: Vec<CompiledSvgOp>,
}

impl CompiledSvgData {
    /// Converts this compiled SVG payload into a shared runtime [`krui_ui_types::SvgVectorTemplate`].
    pub fn to_template(&self) -> krui_ui_types::SvgVectorTemplate {
        krui_ui_types::SvgVectorTemplate {
            view_box: self.view_box,
            intrinsic_size: self.intrinsic_size,
            ops: Arc::from(self.ops.clone()),
        }
    }
}

pub(crate) type PaintInherit = krui_ui_types::SvgPaintState;

/// Consumes everything inside `<svg ...>...</svg>`, advancing `cursor` past `</svg>`.
pub(crate) fn consume_svg_inner_body(
    input: &str,
    cursor: &mut usize,
    open_offset: usize,
) -> Result<(String, usize), CompileError> {
    let body_start = *cursor;
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    while *cursor < input.len() {
        let rest = &input[*cursor..];
        if let Some(q) = quote {
            let Some(ch) = rest.chars().next() else {
                break;
            };
            *cursor += ch.len_utf8();
            if ch == q {
                quote = None;
            }
            continue;
        }
        if let Some(after_comment) = rest.strip_prefix("<!--") {
            let Some(end) = after_comment.find("-->") else {
                return Err(CompileError::at_offset(
                    input,
                    *cursor,
                    "Unclosed HTML comment inside `<svg>`",
                ));
            };
            *cursor += 4 + end + 3;
            continue;
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            *cursor += 1;
        } else if starts_with_ci_tag(rest, "<svg") {
            let mut open_cur = *cursor;
            let (_, _, self_closing, _) = parse_tag_open(input, &mut open_cur)?;
            *cursor = open_cur;
            if !self_closing {
                depth += 1;
            }
        } else if starts_with_ci_tag(rest, "</svg") {
            let close_pos = *cursor;
            depth -= 1;
            consume_closing_tag(input, cursor, "svg", false)?;
            if depth == 0 {
                return Ok((input[body_start..close_pos].to_string(), body_start));
            }
        } else {
            *cursor += ch.len_utf8();
        }
    }
    Err(CompileError::at_offset(
        input,
        open_offset,
        "Unclosed `<svg>` element",
    ))
}

fn starts_with_ci_tag(rest: &str, prefix: &str) -> bool {
    rest.len() >= prefix.len()
        && rest[..prefix.len()].eq_ignore_ascii_case(prefix)
        && rest[prefix.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_whitespace() || c == '>' || c == '/')
}

/// Parses root `<svg>` attributes plus inner vector markup into [`CompiledSvgData`].
pub(crate) fn compile_svg_element(
    source: &str,
    tag_offset: usize,
    root: &SvgRootAttrs,
    inner_markup: &str,
    inner_offset: usize,
) -> Result<CompiledSvgData, CompileError> {
    let view_box = match &root.view_box_raw {
        Some((raw, off)) => krui_ui_types::parse_svg_view_box(raw)
            .map_err(|m| CompileError::at_offset(source, *off, m))?,
        None => [
            0.0,
            0.0,
            root.width_px.unwrap_or(24.0).max(1.0),
            root.height_px.unwrap_or(24.0).max(1.0),
        ],
    };
    let intrinsic_size = (
        root.width_px.unwrap_or(view_box[2]).max(1.0),
        root.height_px.unwrap_or(view_box[3]).max(1.0),
    );
    let base_paint = PaintInherit {
        fill: root.fill.unwrap_or(Some(CompiledSvgColor::CurrentColor)),
        stroke: if root.stroke_width == Some(0.0) {
            None
        } else {
            root.stroke.unwrap_or(None)
        },
        stroke_width: root.stroke_width.unwrap_or(1.0),
        line_cap: root.line_cap.unwrap_or_default(),
        line_join: root.line_join.unwrap_or_default(),
        fill_rule: root.fill_rule.unwrap_or_default(),
    };
    let mut ops = Vec::new();
    let mut cursor = 0usize;
    parse_svg_children(inner_markup, &mut cursor, None, base_paint, &mut ops).map_err(
        |mut e| {
            e = offset_local_error(source, inner_offset, inner_markup, &e, tag_offset);
            e
        },
    )?;
    Ok(CompiledSvgData {
        view_box,
        intrinsic_size,
        ops,
    })
}

fn offset_local_error(
    full_src: &str,
    base_off: usize,
    inner: &str,
    local: &CompileError,
    fallback_off: usize,
) -> CompileError {
    let mut cur = 0usize;
    let mut line = 1usize;
    while cur < inner.len() && line < local.line {
        if let Some(nl) = inner[cur..].find('\n') {
            cur += nl + 1;
            line += 1;
        } else {
            break;
        }
    }
    let mut col_bytes = 0usize;
    for (chars_seen, (_, ch)) in inner[cur..].char_indices().enumerate() {
        if chars_seen >= local.column.saturating_sub(1) || ch == '\n' {
            break;
        }
        col_bytes += ch.len_utf8();
    }
    let byte_off = (base_off + cur + col_bytes).min(full_src.len());
    let final_off = if base_off <= full_src.len() {
        byte_off
    } else {
        fallback_off
    };
    CompileError::at_offset(full_src, final_off, local.message.clone())
}

fn parse_svg_children(
    markup: &str,
    cursor: &mut usize,
    closing_parent: Option<(&str, usize)>,
    inherit: PaintInherit,
    ops: &mut Vec<CompiledSvgOp>,
) -> Result<(), CompileError> {
    loop {
        skip_whitespace_and_comments(markup, cursor)?;
        if *cursor >= markup.len() {
            if let Some((tag, off)) = closing_parent {
                return Err(CompileError::at_offset(
                    markup,
                    off,
                    format!("Unclosed `<{tag}>` in `<svg>`"),
                ));
            }
            break;
        }
        if markup[*cursor..].starts_with("</") {
            break;
        }
        if !markup[*cursor..].starts_with('<') {
            return Err(CompileError::at_offset(
                markup,
                *cursor,
                "Unexpected stray text inside `<svg>`",
            ));
        }
        let (raw_tag, attrs, sc, off) = parse_tag_open(markup, cursor)?;
        let tag = raw_tag.to_ascii_lowercase();
        if tag == "g" {
            crate::svg_shapes::validate_shape_attrs(markup, "g", &attrs, &[])?;
            let group_paint = apply_paint_attrs(markup, &attrs, inherit)?;
            if !sc {
                parse_svg_children(markup, cursor, Some(("g", off)), group_paint, ops)?;
                consume_closing_tag(markup, cursor, "g", false)?;
            }
            continue;
        }
        emit_svg_leaf_shape(markup, &tag, off, &attrs, inherit, ops)?;
        if !sc {
            skip_whitespace_and_comments(markup, cursor)?;
            consume_closing_tag(markup, cursor, &tag, false)?;
        }
    }
    Ok(())
}

pub(crate) fn apply_paint_attrs(
    src: &str,
    attrs: &[RawAttr],
    base: PaintInherit,
) -> Result<PaintInherit, CompileError> {
    let mut out = base;
    let mut explicit_zero_sw = false;
    for (k, v, _, off) in attrs {
        match k.as_str() {
            "fill" => out.fill = parse_svg_paint(src, *off, v)?,
            "stroke" => out.stroke = parse_svg_paint(src, *off, v)?,
            "stroke-width" => {
                let sw = parse_svg_len(src, *off, v)?;
                if sw < 0.0 {
                    return Err(CompileError::at_offset(
                        src,
                        *off,
                        format!("SVG `stroke-width` cannot be negative: `{v}`"),
                    ));
                }
                explicit_zero_sw = sw == 0.0;
                out.stroke_width = sw;
            }
            "stroke-linecap" => out.line_cap = parse_svg_line_cap(src, *off, v)?,
            "stroke-linejoin" => out.line_join = parse_svg_line_join(src, *off, v)?,
            "fill-rule" => out.fill_rule = parse_svg_fill_rule(src, *off, v)?,
            _ => {}
        }
    }
    if explicit_zero_sw || out.stroke_width == 0.0 {
        out.stroke = None;
    }
    Ok(out)
}

pub(crate) fn parse_svg_line_cap(
    src: &str,
    off: usize,
    raw: &str,
) -> Result<CompiledLineCap, CompileError> {
    krui_ui_types::parse_svg_line_cap(raw).map_err(|m| CompileError::at_offset(src, off, m))
}

pub(crate) fn parse_svg_line_join(
    src: &str,
    off: usize,
    raw: &str,
) -> Result<CompiledLineJoin, CompileError> {
    krui_ui_types::parse_svg_line_join(raw).map_err(|m| CompileError::at_offset(src, off, m))
}

pub(crate) fn parse_svg_fill_rule(
    src: &str,
    off: usize,
    raw: &str,
) -> Result<CompiledFillRule, CompileError> {
    krui_ui_types::parse_svg_fill_rule(raw).map_err(|m| CompileError::at_offset(src, off, m))
}

/// Parses `"none"`, `"transparent"`, `"currentColor"`, or any CSS color accepted by [`krui_style::Color::parse_css`].
pub(crate) fn parse_svg_paint(
    src: &str,
    off: usize,
    raw: &str,
) -> Result<Option<CompiledSvgColor>, CompileError> {
    krui_ui_types::parse_svg_paint(raw).map_err(|m| CompileError::at_offset(src, off, m))
}

pub(crate) fn parse_svg_len(src: &str, off: usize, raw: &str) -> Result<f32, CompileError> {
    krui_ui_types::parse_svg_length(raw).map_err(|m| CompileError::at_offset(src, off, m))
}
