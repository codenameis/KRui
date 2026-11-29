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
    emit_dynamic_src_binding(
        &node.img_src,
        source_base_dir,
        span,
        loop_vars,
        "bind_dynamic_image_src",
        "bind_dynamic_image_src_in_dir",
    )
}

pub(crate) fn emit_dynamic_src_binding(
    parts: &[CompiledTextPart],
    source_base_dir: Option<&Path>,
    span: Span,
    loop_vars: &[String],
    plain_method: &str,
    dir_method: &str,
) -> Result<TokenStream2, syn::Error> {
    let mut idents = Vec::new();
    let mut segment_pushers = Vec::with_capacity(parts.len());
    for part in parts {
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
    let plain_ident = format_ident!("{plain_method}");
    let dir_ident = format_ident!("{dir_method}");
    let closure = quote! {
        move || {
            let mut __buf = ::std::string::String::new();
            #(#segment_pushers)*
            __buf
        }
    };
    if let Some(dir) = source_base_dir {
        let dir_str = dir.to_string_lossy().into_owned();
        let release_call = match release_relative_base_dir(dir) {
            Some(rel) => quote! {
                __tree.#dir_ident(__node_id, ::std::path::PathBuf::from(#rel), __src_fn);
            },
            None => quote! {
                __tree.#plain_ident(__node_id, __src_fn);
            },
        };
        Ok(quote! {{
            #clones
            let __src_fn = #closure;
            #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
            __tree.#dir_ident(__node_id, ::std::path::PathBuf::from(#dir_str), __src_fn);
            #[cfg(all(not(debug_assertions), not(target_arch = "wasm32")))]
            #release_call
            #[cfg(target_arch = "wasm32")]
            __tree.#plain_ident(__node_id, __src_fn);
        }})
    } else {
        Ok(quote! {{
            #clones
            __tree.#plain_ident(__node_id, #closure);
        }})
    }
}

pub(crate) fn release_relative_base_dir(dir: &Path) -> Option<String> {
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR")?;
    relative_dir_under_manifest(dir, Path::new(&manifest))
}

fn normalize_path_for_strip(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!("//{unc}")
    } else if let Some(local) = raw.strip_prefix(r"\\?\") {
        local.to_string()
    } else {
        raw.into_owned()
    };
    let forward = stripped.replace('\\', "/");
    if forward.len() > 1 {
        forward.trim_end_matches('/').to_string()
    } else {
        forward
    }
}

fn relative_dir_under_manifest(dir: &Path, manifest_dir: &Path) -> Option<String> {
    let dir_norm = normalize_path_for_strip(dir);
    let base_norm = normalize_path_for_strip(manifest_dir);
    if dir_norm.is_empty() || base_norm.is_empty() || dir_norm.len() <= base_norm.len() {
        return None;
    }
    let rel = if base_norm == "/" {
        dir_norm.strip_prefix('/')?
    } else {
        if dir_norm.as_bytes().get(base_norm.len()).copied() != Some(b'/') {
            return None;
        }
        let prefix = dir_norm.get(..base_norm.len())?;
        let matches = if cfg!(windows) {
            prefix.eq_ignore_ascii_case(&base_norm)
        } else {
            prefix == base_norm
        };
        if !matches {
            return None;
        }
        dir_norm.get(base_norm.len() + 1..)?
    };
    if rel.is_empty()
        || rel == "."
        || rel.starts_with('/')
        || rel.contains(':')
        || !rel
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
    {
        return None;
    }
    Some(rel.to_string())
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

fn parse_png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.len() < 24 || bytes.get(0..8) != Some(&PNG_MAGIC) || bytes.get(12..16) != Some(b"IHDR")
    {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((w, h))
}

fn parse_webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 25 || bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WEBP") {
        return None;
    }
    match bytes.get(12..16)? {
        b"VP8 " if bytes.len() >= 30 && bytes.get(23..26) == Some(&[0x9D, 0x01, 0x2A]) => {
            let w = u32::from(u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF);
            let h = u32::from(u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF);
            Some((w, h))
        }
        b"VP8L" if bytes.get(20) == Some(&0x2F) => {
            let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
        }
        b"VP8X" if bytes.len() >= 30 => {
            let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
            let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
            Some((w, h))
        }
        _ => None,
    }
}

fn parse_jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.get(0..2) != Some(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2usize;
    while i + 1 < bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        let marker = *bytes.get(i)?;
        i += 1;
        if matches!(marker, 0xD8 | 0xD9 | 0xDA | 0x01 | 0xD0..=0xD7) {
            if matches!(marker, 0xD9 | 0xDA) {
                return None;
            }
            continue;
        }
        let seg_len = usize::from(u16::from_be_bytes([*bytes.get(i)?, *bytes.get(i + 1)?]));
        if seg_len < 2 || i + seg_len > bytes.len() {
            return None;
        }
        let is_sof = matches!(
            marker,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
        );
        if is_sof && seg_len >= 7 {
            let h = u32::from(u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]));
            let w = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
            return Some((w, h));
        }
        i += seg_len;
    }
    None
}

fn parse_static_image_dimensions(bytes: &[u8]) -> Result<(u32, u32), &'static str> {
    if let Some(dim) = parse_png_dimensions(bytes) {
        return Ok(dim);
    }
    if let Some(dim) = parse_jpeg_dimensions(bytes) {
        return Ok(dim);
    }
    if let Some(dim) = parse_webp_dimensions(bytes) {
        return Ok(dim);
    }
    Err("unsupported or corrupt PNG/JPEG/WebP header")
}

fn validate_static_image_file(path: &Path, raw: &str, span: Span) -> Result<(), syn::Error> {
    const MAX_IMAGE_DIM: u32 = 16_384;
    const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;

    let bytes = read_bounded_static_image_bytes(path, raw, span)?;
    let (w, h) = parse_static_image_dimensions(&bytes).map_err(|e| {
        syn::Error::new(
            span,
            format!(
                "Invalid or corrupt static `<img>` asset `{raw}` (`{}`): {e}",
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

#[cfg(test)]
mod tests {
    use super::{parse_static_image_dimensions, relative_dir_under_manifest};
    use std::path::Path;

    #[test]
    fn parses_png_jpeg_webp_headers_and_rejects_garbage() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&320u32.to_be_bytes());
        png.extend_from_slice(&240u32.to_be_bytes());
        assert_eq!(parse_static_image_dimensions(&png), Ok((320, 240)));

        let jpg = [
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x80, 0x01, 0x00, 0x01, 0x01, 0x11,
            0x00, 0xFF, 0xD9,
        ];
        assert_eq!(parse_static_image_dimensions(&jpg), Ok((256, 128)));

        let mut webp_vp8l = b"RIFF\x18\x00\x00\x00WEBPVP8L\x05\x00\x00\x00\x2F".to_vec();
        let packed = (640u32 - 1) | ((480u32 - 1) << 14);
        webp_vp8l.extend_from_slice(&packed.to_le_bytes());
        assert_eq!(parse_static_image_dimensions(&webp_vp8l), Ok((640, 480)));

        assert!(parse_static_image_dimensions(b"not an image").is_err());
    }

    #[test]
    fn computes_relative_subdir_under_manifest_and_rejects_leaks() {
        assert_eq!(
            relative_dir_under_manifest(
                Path::new(r"\\?\C:\Users\Demo\Work\apps\showcase\views"),
                Path::new(r"C:\Users\Demo\Work\apps\showcase"),
            )
            .as_deref(),
            Some("views")
        );
        assert_eq!(
            relative_dir_under_manifest(
                Path::new("/work/app/views/icons"),
                Path::new("/work/app"),
            )
            .as_deref(),
            Some("views/icons")
        );
        assert_eq!(
            relative_dir_under_manifest(Path::new("/work/app"), Path::new("/work/app")),
            None
        );
        assert_eq!(
            relative_dir_under_manifest(Path::new("/work/app_other/views"), Path::new("/work/app"),),
            None
        );
    }
}
