//! Procedural derive macros `#[derive(Widget)]` and `#[derive(View)]` for `.htmlx` components.
//!
//! Enforces 1:1 sibling file auto-matching (`<name>.rs` + `<name>.htmlx` + optional `<name>.css`),
//! rejects `mod.rs`/`lib.rs`/`main.rs`, enforces 1 component per `.rs` file, and compiles `.htmlx`
//! directly into static `::ui::__private::*` Rust code with zero `.krui` fallback.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

mod codegen;
mod css_scope;
mod expr_parse;
mod htmlx_parse;
mod struct_analyze;

use proc_macro::TokenStream;
use std::path::{Path, PathBuf};
use syn::{DeriveInput, parse_macro_input};

/// Derives a domain-isolated reusable UI widget backed by sibling `<name>.htmlx` and optional `<name>.css`.
#[proc_macro_derive(Widget, attributes(ui))]
pub fn derive_widget(input: TokenStream) -> TokenStream {
    let source_file = proc_macro::Span::call_site().local_file();
    let input = parse_macro_input!(input as DeriveInput);
    match expand_component(input, struct_analyze::ComponentKind::Widget, source_file) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

/// Derives a service-connected view backed by sibling `<name>.htmlx` and optional `<name>.css`.
#[proc_macro_derive(View, attributes(ui))]
pub fn derive_view(input: TokenStream) -> TokenStream {
    let source_file = proc_macro::Span::call_site().local_file();
    let input = parse_macro_input!(input as DeriveInput);
    match expand_component(input, struct_analyze::ComponentKind::View, source_file) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

fn expand_component(
    input: DeriveInput,
    kind: struct_analyze::ComponentKind,
    source_file: Option<PathBuf>,
) -> syn::Result<proc_macro2::TokenStream> {
    let span = input.ident.span();
    let rs_path = resolve_source_file_path(source_file, span)?;
    validate_component_rs_filename(&rs_path, span)?;

    let stem = rs_path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| syn::Error::new(span, "component source file name must be valid UTF-8"))?;
    let dir = rs_path
        .parent()
        .ok_or_else(|| syn::Error::new(span, "component source file has no parent directory"))?;

    let htmlx_path = dir.join(format!("{stem}.htmlx"));
    if !htmlx_path.is_file() {
        return Err(syn::Error::new(
            span,
            format!(
                "missing required sibling template `{}`; `.krui` fallback is forbidden",
                htmlx_path.display()
            ),
        ));
    }
    let htmlx_src = std::fs::read_to_string(&htmlx_path).map_err(|err| {
        syn::Error::new(
            span,
            format!("failed to read `{}`: {err}", htmlx_path.display()),
        )
    })?;

    let css_path = dir.join(format!("{stem}.css"));
    let scoped_css = if css_path.is_file() {
        let raw_css = std::fs::read_to_string(&css_path).map_err(|err| {
            syn::Error::new(
                span,
                format!("failed to read `{}`: {err}", css_path.display()),
            )
        })?;
        let tag_kebab = struct_analyze::pascal_to_kebab(&input.ident.to_string());
        Some((
            css_path,
            css_scope::scope_component_css(&raw_css, &tag_kebab)?,
        ))
    } else {
        None
    };

    let spec = struct_analyze::analyze_struct(&input, kind)?;
    let parsed = htmlx_parse::parse_htmlx(&htmlx_src, span, &spec)?;
    if kind == struct_analyze::ComponentKind::Widget
        && (!htmlx_parse::is_valid_custom_tag(&spec.kebab_tag)
            || htmlx_parse::is_standard_html_tag(&spec.kebab_tag))
    {
        return Err(syn::Error::new(
            span,
            format!(
                "`#[derive(Widget)]` name `{}` maps to `<{}>`, which must be a valid custom element tag containing `-` and not collide with a standard HTML5 tag",
                spec.ident, spec.kebab_tag
            ),
        ));
    }
    let dep_paths = codegen::AssetPaths {
        htmlx_path,
        css: scoped_css,
    };
    codegen::emit_component(&spec, &parsed, &dep_paths)
}

fn resolve_source_file_path(raw: Option<PathBuf>, span: proc_macro2::Span) -> syn::Result<PathBuf> {
    let raw = raw.ok_or_else(|| {
        syn::Error::new(
            span,
            "cannot resolve sibling `.htmlx` path from synthetic macro span (`Span::local_file()` returned None)",
        )
    })?;
    if raw.is_absolute() && raw.is_file() {
        return Ok(raw);
    }
    if raw.is_file() {
        return Ok(std::fs::canonicalize(&raw).unwrap_or(raw));
    }
    if let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") {
        let manifest = PathBuf::from(manifest_dir);
        let direct = manifest.join(&raw);
        if direct.is_file() {
            return Ok(direct);
        }
        for ancestor in manifest.ancestors().skip(1) {
            let candidate = ancestor.join(&raw);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        return Ok(direct);
    }
    Ok(raw)
}

fn validate_component_rs_filename(path: &Path, span: proc_macro2::Span) -> syn::Result<()> {
    let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
        return Err(syn::Error::new(
            span,
            "component source file must have a valid UTF-8 filename",
        ));
    };
    if matches!(file_name, "mod.rs" | "lib.rs" | "main.rs") {
        return Err(syn::Error::new(
            span,
            format!(
                "`#[derive(Widget)]` and `#[derive(View)]` are forbidden inside `{file_name}`; place each component in its own `<name>.rs` file"
            ),
        ));
    }
    Ok(())
}
