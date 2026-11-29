//! Compile-time compact `KSVG` codegen for inline `<svg>` and `<svg src="...">` asset slots.

use crate::expr_vars::{
    collect_free_idents_from_template_expr, emit_clone_lets, emit_template_expr,
};
use krui_compiler::{
    CompiledFillRule, CompiledLineCap, CompiledLineJoin, CompiledNode, CompiledPathSegment,
    CompiledSvgColor, CompiledSvgData, CompiledSvgOp, CompiledTextPart,
};
use krui_ui_types::{
    encode_svg_template_compact, is_data_uri, is_remote_url, CanvasFillRule, CanvasLineCap,
    CanvasLineJoin, PathSegment, SvgColor, SvgVectorOp, SvgVectorTemplate, MAX_SVG_ASSET_BYTES,
};
use proc_macro2::{Literal, Span, TokenStream as TokenStream2};
use quote::quote;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) fn emit_svg_template_slot(node: &CompiledNode) -> TokenStream2 {
    let Some(svg) = &node.svg_data else {
        return quote! {};
    };
    let tpl = compiled_svg_to_template(svg);
    let compact = encode_svg_template_compact(&tpl);
    let lit = Literal::byte_string(&compact);
    quote! {
        ::krui::__private::core::static_ir::mount_static_svg_compact(
            __tree,
            __node_id,
            #lit,
        );
    }
}

pub(crate) fn emit_svg_src_slot(
    node: &CompiledNode,
    source_base_dir: Option<&Path>,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    if node.svg_src.is_empty() {
        return Ok(quote! {});
    }
    let has_dyn = node
        .svg_src
        .iter()
        .any(|p| matches!(p, CompiledTextPart::Dynamic { .. }));
    if !has_dyn {
        return emit_static_svg_src_slot(node, source_base_dir, span);
    }
    emit_dynamic_svg_src_slot(node, source_base_dir, span, loop_vars)
}

fn emit_static_svg_src_slot(
    node: &CompiledNode,
    source_base_dir: Option<&Path>,
    span: Span,
) -> Result<TokenStream2, syn::Error> {
    let mut combined = String::new();
    for part in &node.svg_src {
        if let CompiledTextPart::Static(s) = part {
            combined.push_str(s);
        }
    }
    let trimmed = combined.trim();
    if is_remote_url(trimmed) || is_data_uri(trimmed) {
        return Ok(quote! {
            __tree.set_node_svg_src(__node_id, #trimmed);
        });
    }
    let resolved = resolve_static_svg_path(trimmed, source_base_dir).ok_or_else(|| {
        let searched = source_base_dir
            .map(|p| p.display().to_string())
            .or_else(|| std::env::var("CARGO_MANIFEST_DIR").ok())
            .unwrap_or_else(|| ".".to_string());
        syn::Error::new(
            span,
            format!("Static `<svg>` src `{trimmed}` not found relative to `{searched}`"),
        )
    })?;
    validate_static_svg_file(&resolved, trimmed, span)?;
    let abs_str = resolved.to_string_lossy().into_owned();
    Ok(quote! {{
        const _: &[u8] = include_bytes!(#abs_str);
        ::krui::__krui_mount_static_svg!(__tree, __node_id, #abs_str, #trimmed);
    }})
}

fn emit_dynamic_svg_src_slot(
    node: &CompiledNode,
    source_base_dir: Option<&Path>,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    let mut idents = Vec::new();
    let mut segment_pushers = Vec::with_capacity(node.svg_src.len());
    for part in &node.svg_src {
        match part {
            CompiledTextPart::Static(s) => segment_pushers.push(quote! { __buf.push_str(#s); }),
            CompiledTextPart::Dynamic { expr, .. } => {
                let expr_toks = emit_template_expr(expr, span, loop_vars)?;
                collect_free_idents_from_template_expr(expr, span, loop_vars, &mut idents)?;
                segment_pushers.push(quote! {
                    __buf.push_str(&::std::format!("{}", #expr_toks));
                });
            }
        }
    }
    let clones = emit_clone_lets(&idents);
    if let Some(dir) = source_base_dir {
        let dir_str = dir.to_string_lossy().into_owned();
        Ok(quote! {{
            #clones
            __tree.bind_dynamic_svg_src_in_dir(
                __node_id,
                ::std::path::PathBuf::from(#dir_str),
                move || {
                    let mut __buf = ::std::string::String::new();
                    #(#segment_pushers)*
                    __buf
                },
            );
        }})
    } else {
        Ok(quote! {{
            #clones
            __tree.bind_dynamic_svg_src(__node_id, move || {
                let mut __buf = ::std::string::String::new();
                #(#segment_pushers)*
                __buf
            });
        }})
    }
}

fn resolve_static_svg_path(raw: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    let p = Path::new(raw);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    if let Some(dir) = base_dir {
        for anc in dir.ancestors().take(4) {
            let candidate = anc.join(p);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(manifest) = std::env::var_os("CARGO_MANIFEST_DIR") {
        let root = PathBuf::from(manifest);
        for candidate in [
            root.join(p),
            root.join("examples/component_gallery/views").join(p),
            root.join("assets").join(p),
            root.join("web").join(p),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn validate_static_svg_file(path: &Path, raw: &str, span: Span) -> Result<(), syn::Error> {
    let meta = std::fs::metadata(path).map_err(|e| {
        syn::Error::new(
            span,
            format!(
                "Failed to stat static `<svg>` src `{raw}` (`{}`): {e}",
                path.display()
            ),
        )
    })?;
    if meta.len() > MAX_SVG_ASSET_BYTES as u64 {
        return Err(syn::Error::new(
            span,
            format!("Static `<svg>` src `{raw}` exceeds 2 MiB compile-time limit"),
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| {
        syn::Error::new(
            span,
            format!(
                "Failed to read static `<svg>` src `{raw}` (`{}`): {e}",
                path.display()
            ),
        )
    })?;
    std::str::from_utf8(&bytes).map_err(|e| {
        syn::Error::new(
            span,
            format!("Static `<svg>` src `{raw}` is not valid UTF-8 XML: {e}"),
        )
    })?;
    Ok(())
}

fn compiled_svg_to_template(svg: &CompiledSvgData) -> SvgVectorTemplate {
    SvgVectorTemplate {
        view_box: svg.view_box,
        intrinsic_size: svg.intrinsic_size,
        ops: Arc::from(svg.ops.iter().map(convert_svg_op).collect::<Vec<_>>()),
    }
}

fn convert_svg_color(color: CompiledSvgColor) -> SvgColor {
    match color {
        CompiledSvgColor::Explicit(c) => SvgColor::Explicit(c),
        CompiledSvgColor::CurrentColor => SvgColor::CurrentColor,
    }
}

fn convert_path_segment(seg: &CompiledPathSegment) -> PathSegment {
    match *seg {
        CompiledPathSegment::MoveTo(x, y) => PathSegment::MoveTo(x, y),
        CompiledPathSegment::LineTo(x, y) => PathSegment::LineTo(x, y),
        CompiledPathSegment::QuadTo { cx, cy, x, y } => PathSegment::QuadTo { cx, cy, x, y },
        CompiledPathSegment::CubicTo {
            c1x,
            c1y,
            c2x,
            c2y,
            x,
            y,
        } => PathSegment::CubicTo {
            c1x,
            c1y,
            c2x,
            c2y,
            x,
            y,
        },
        CompiledPathSegment::Arc {
            cx,
            cy,
            rx,
            ry,
            start_rad,
            sweep_rad,
            x_rotation_rad,
        } => PathSegment::Arc {
            cx,
            cy,
            rx,
            ry,
            start_rad,
            sweep_rad,
            x_rotation_rad,
        },
        CompiledPathSegment::Close => PathSegment::Close,
    }
}

fn convert_svg_op(op: &CompiledSvgOp) -> SvgVectorOp {
    match op {
        CompiledSvgOp::FillRect {
            x,
            y,
            w,
            h,
            radius,
            color,
        } => SvgVectorOp::FillRect {
            x: *x,
            y: *y,
            w: *w,
            h: *h,
            radius: *radius,
            color: convert_svg_color(*color),
        },
        CompiledSvgOp::StrokeRect {
            x,
            y,
            w,
            h,
            line_width,
            color,
        } => SvgVectorOp::StrokeRect {
            x: *x,
            y: *y,
            w: *w,
            h: *h,
            line_width: *line_width,
            color: convert_svg_color(*color),
        },
        CompiledSvgOp::FillCircle {
            cx,
            cy,
            radius,
            color,
        } => SvgVectorOp::FillCircle {
            cx: *cx,
            cy: *cy,
            radius: *radius,
            color: convert_svg_color(*color),
        },
        CompiledSvgOp::StrokeCircle {
            cx,
            cy,
            radius,
            line_width,
            color,
        } => SvgVectorOp::StrokeCircle {
            cx: *cx,
            cy: *cy,
            radius: *radius,
            line_width: *line_width,
            color: convert_svg_color(*color),
        },
        other => convert_svg_path_op(other),
    }
}

fn convert_svg_path_op(op: &CompiledSvgOp) -> SvgVectorOp {
    match op {
        CompiledSvgOp::FillPath {
            segments,
            fill_rule,
            color,
        } => SvgVectorOp::FillPath {
            segments: segments.iter().map(convert_path_segment).collect(),
            fill_rule: match fill_rule {
                CompiledFillRule::NonZero => CanvasFillRule::NonZero,
                CompiledFillRule::EvenOdd => CanvasFillRule::EvenOdd,
            },
            color: convert_svg_color(*color),
        },
        CompiledSvgOp::StrokePath {
            segments,
            line_width,
            line_cap,
            line_join,
            color,
        } => SvgVectorOp::StrokePath {
            segments: segments.iter().map(convert_path_segment).collect(),
            line_width: *line_width,
            line_cap: match line_cap {
                CompiledLineCap::Butt => CanvasLineCap::Butt,
                CompiledLineCap::Round => CanvasLineCap::Round,
                CompiledLineCap::Square => CanvasLineCap::Square,
            },
            line_join: match line_join {
                CompiledLineJoin::Miter => CanvasLineJoin::Miter,
                CompiledLineJoin::Round => CanvasLineJoin::Round,
                CompiledLineJoin::Bevel => CanvasLineJoin::Bevel,
            },
            color: convert_svg_color(*color),
        },
        _ => unreachable!(),
    }
}
