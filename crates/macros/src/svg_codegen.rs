//! Compile-time compact `KSVG` codegen for inline `<svg>` and `<svg src="...">` asset slots.

use crate::media_codegen::emit_dynamic_src_binding;
use krui_compiler::{CompiledNode, CompiledTextPart};
use krui_ui_types::{encode_svg_template_compact, is_data_uri, is_remote_url, MAX_SVG_ASSET_BYTES};
use proc_macro2::{Literal, Span, TokenStream as TokenStream2};
use quote::quote;
use std::path::{Path, PathBuf};

pub(crate) fn emit_svg_template_slot(node: &CompiledNode) -> TokenStream2 {
    let Some(svg) = &node.svg_data else {
        return quote! {};
    };
    let tpl = svg.to_template();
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
        ::krui::ViewTreeBackend::mount_static_svg_asset(
            __tree,
            __node_id,
            || include_bytes!(#abs_str),
            #trimmed,
        );
    }})
}

fn emit_dynamic_svg_src_slot(
    node: &CompiledNode,
    source_base_dir: Option<&Path>,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    emit_dynamic_src_binding(
        &node.svg_src,
        source_base_dir,
        span,
        loop_vars,
        "bind_dynamic_svg_src",
        "bind_dynamic_svg_src_in_dir",
    )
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
            root.join("views").join(p),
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
