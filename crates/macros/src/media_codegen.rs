//! Compile-time codegen for `<img>`, `<a href>`, and `<svg>` vector slots.

use crate::codegen_control_flow::emit_interpolated_slot;
use crate::expr_vars::{
    collect_free_idents_from_template_expr, emit_clone_lets, emit_template_expr,
};
use crate::svg_codegen::{emit_svg_src_slot, emit_svg_template_slot};
use krui_compiler::{CompiledNode, CompiledTextPart};
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{format_ident, quote};
use std::path::{Path, PathBuf};

/// Generates dynamic-only media slot setup tokens (`<img>`, dynamic `<a href>`, `<svg>`) when
/// static `link_href` was already emitted in `StaticNodeDesc`.
pub(crate) fn emit_dynamic_media_slots(
    node: &CompiledNode,
    source_base_dir: Option<&Path>,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    let img_stmt = emit_img_src_slot(node, source_base_dir, span, loop_vars)?;
    let has_dyn_link = node
        .link_href
        .iter()
        .any(|p| matches!(p, CompiledTextPart::Dynamic { .. }));
    let link_stmt = if has_dyn_link {
        emit_interpolated_slot(
            &node.link_href,
            span,
            format_ident!("set_link_href"),
            format_ident!("bind_dynamic_link_href"),
            loop_vars,
        )?
    } else {
        quote! {}
    };
    let svg_tpl = emit_svg_template_slot(node);
    let svg_src = emit_svg_src_slot(node, source_base_dir, span, loop_vars)?;
    Ok(quote! { #img_stmt #link_stmt #svg_tpl #svg_src })
}

/// Generates media slot setup tokens (`<img>`, `<a href>`, `<svg>`) for an element node.
#[expect(
    dead_code,
    reason = "Shared module or feature-gated item unused in this target"
)]
pub(crate) fn emit_media_slots(
    node: &CompiledNode,
    source_base_dir: Option<&Path>,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    let img_stmt = emit_img_src_slot(node, source_base_dir, span, loop_vars)?;
    let link_stmt = emit_interpolated_slot(
        &node.link_href,
        span,
        format_ident!("set_link_href"),
        format_ident!("bind_dynamic_link_href"),
        loop_vars,
    )?;
    let svg_tpl = emit_svg_template_slot(node);
    let svg_src = emit_svg_src_slot(node, source_base_dir, span, loop_vars)?;
    Ok(quote! { #img_stmt #link_stmt #svg_tpl #svg_src })
}

fn resolve_static_asset_path(raw: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    let p = Path::new(raw);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    if let Some(dir) = base_dir {
        let candidate = dir.join(p);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(manifest) = std::env::var_os("CARGO_MANIFEST_DIR") {
        let candidate = PathBuf::from(manifest).join(p);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn emit_img_src_slot(
    node: &CompiledNode,
    source_base_dir: Option<&Path>,
    span: Span,
    loop_vars: &[String],
) -> Result<TokenStream2, syn::Error> {
    if node.img_src.is_empty() {
        return Ok(quote! {});
    }
    let has_dyn = node
        .img_src
        .iter()
        .any(|p| matches!(p, CompiledTextPart::Dynamic { .. }));
    if !has_dyn {
        return emit_static_img_src_slot(node, source_base_dir, span);
    }
    let mut idents = Vec::new();
    let mut segment_pushers = Vec::with_capacity(node.img_src.len());
    for part in &node.img_src {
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
            __tree.bind_dynamic_image_src_in_dir(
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
            __tree.bind_dynamic_image_src(__node_id, move || {
                let mut __buf = ::std::string::String::new();
                #(#segment_pushers)*
                __buf
            });
        }})
    }
}

fn read_bounded_static_image_bytes(
    path: &Path,
    raw: &str,
    span: Span,
) -> Result<Vec<u8>, syn::Error> {
    const MAX_STATIC_IMAGE_FILE_BYTES: u64 = 64 * 1024 * 1024;
    let meta = std::fs::metadata(path).map_err(|e| {
        syn::Error::new(
            span,
            format!(
                "Failed to stat static `<img>` src `{raw}` (`{}`): {e}",
                path.display()
            ),
        )
    })?;
    if meta.len() > MAX_STATIC_IMAGE_FILE_BYTES {
        return Err(syn::Error::new(
            span,
            format!(
                "Static `<img>` src `{raw}` (`{}`) exceeds 64 MiB compile-time limit",
                path.display()
            ),
        ));
    }
    std::fs::read(path).map_err(|e| {
        syn::Error::new(
            span,
            format!(
                "Failed to read static `<img>` src `{raw}` (`{}`): {e}",
                path.display()
            ),
        )
    })
}

fn validate_static_image_file(path: &Path, raw: &str, span: Span) -> Result<(), syn::Error> {
    const MAX_IMAGE_DIM: u32 = 16_384;
    const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;

    let bytes = read_bounded_static_image_bytes(path, raw, span)?;
    let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| {
            syn::Error::new(
                span,
                format!(
                    "Invalid static `<img>` asset `{raw}` (`{}`): {e}",
                    path.display()
                ),
            )
        })?;
    let (w, h) = reader.into_dimensions().map_err(|e| {
        syn::Error::new(
            span,
            format!(
                "Corrupt static `<img>` asset `{raw}` (`{}`): {e}",
                path.display()
            ),
        )
    })?;
    let decoded_bytes = (w as u64).saturating_mul(h as u64).saturating_mul(4);
    if w == 0
        || h == 0
        || w > MAX_IMAGE_DIM
        || h > MAX_IMAGE_DIM
        || decoded_bytes > MAX_DECODED_BYTES
    {
        return Err(syn::Error::new(
            span,
            format!(
                "Static `<img>` asset `{raw}` dimensions {w}x{h} exceed safe limit ({MAX_IMAGE_DIM}x{MAX_IMAGE_DIM}, 256 MiB)"
            ),
        ));
    }
    image::load_from_memory(&bytes).map_err(|e| {
        syn::Error::new(
            span,
            format!(
                "Failed to decode static `<img>` asset `{raw}` (`{}`): {e}",
                path.display()
            ),
        )
    })?;
    Ok(())
}

fn emit_static_img_src_slot(
    node: &CompiledNode,
    source_base_dir: Option<&Path>,
    span: Span,
) -> Result<TokenStream2, syn::Error> {
    let mut combined = String::new();
    for part in &node.img_src {
        if let CompiledTextPart::Static(s) = part {
            combined.push_str(s);
        }
    }
    let trimmed = combined.trim();
    let resolved = resolve_static_asset_path(trimmed, source_base_dir).ok_or_else(|| {
        let searched = source_base_dir
            .map(|p| p.display().to_string())
            .or_else(|| std::env::var("CARGO_MANIFEST_DIR").ok())
            .unwrap_or_else(|| ".".to_string());
        syn::Error::new(
            span,
            format!("Static `<img>` src `{trimmed}` not found relative to `{searched}`"),
        )
    })?;
    validate_static_image_file(&resolved, trimmed, span)?;
    let abs_str = resolved.to_string_lossy().into_owned();
    Ok(quote! {{
        ::krui::__private::core::static_ir::mount_static_image_bytes(
            __tree,
            __node_id,
            include_bytes!(#abs_str),
        );
    }})
}
