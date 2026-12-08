//! # `krui-macros`
//!
//! Compile-time procedural macros for KRui:
//! - `krui!("...")` / `krui! { ... }`: Compiles HTML + `<style>` CSS at build time into direct
//!   Rust static descriptors and fine-grained signal slot bindings. Zero runtime CSS parser or
//!   selector matching ships in release binaries.
//! - `include_krui!("relative/path.krui")`: Compiles an external `.krui` file at build time.
//! - `#[state_holder]`: Transparent reactive business/service holder (`Signal`/`Computed`/`Callback`).
//! - `#[component]`: UI struct or Track 2 Setup-Once function component with `#[prop]` isolation.
//! - `#[on_frame]`: Per-frame animation callback allowed exclusively on `#[component]`.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod codegen;
mod codegen_component_props;
mod codegen_control_flow;
mod codegen_controlled;
mod codegen_directives;
mod codegen_events;
mod codegen_rich_text;
mod codegen_slots;
mod component_macro;
mod expr_vars;
mod fn_component;
mod krui_tokens;
mod krui_value;
mod media_codegen;
mod plain_impl_scan;
mod prop_builder;
mod registry_codegen;
mod select_bindings;
mod state_holder;
mod state_holder_validate;
mod static_codegen;
mod svg_codegen;

use codegen::expand_compiled_doc;
use krui_compiler::{
    compile_krui_source_from_path_with_options, compile_krui_source_with_options, CompileOptions,
    UnknownComponentPolicy,
};
use proc_macro::TokenStream;
use syn::{parse_macro_input, LitStr};

/// Compiles inline HTML + CSS markup (`krui!("...")` or `krui! { ... }`) at build time into a
/// `krui::ViewFragment` (`Element`) builder with fine-grained reactive slot bindings.
#[proc_macro]
pub fn krui(input: TokenStream) -> TokenStream {
    let (span, source) = if let Ok(lit) = syn::parse::<LitStr>(input.clone()) {
        (lit.span(), lit.value())
    } else {
        let tokens = proc_macro2::TokenStream::from(input);
        (
            proc_macro2::Span::call_site(),
            krui_tokens::tokens_to_krui_markup(tokens),
        )
    };
    let doc = match compile_krui_source_with_options(
        &source,
        CompileOptions {
            unknown_components: UnknownComponentPolicy::LowerToRustComponentCall,
            ..CompileOptions::default()
        },
    ) {
        Ok(d) => d,
        Err(e) => {
            return syn::Error::new(span, e.to_string())
                .to_compile_error()
                .into()
        }
    };
    match expand_compiled_doc(&doc, span) {
        Ok(ts) => ts.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Compiles an external `.krui` file (relative to `CARGO_MANIFEST_DIR`) at build time,
/// automatically loading any `<link rel="stylesheet" href="...css" />` or companion `<stem>.css` file.
#[proc_macro]
pub fn include_krui(input: TokenStream) -> TokenStream {
    let lit = parse_macro_input!(input as LitStr);
    let rel_path = lit.value();
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string());
    let full_path = std::path::Path::new(&manifest_dir).join(&rel_path);

    let source = match std::fs::read_to_string(&full_path) {
        Ok(s) => s,
        Err(e) => {
            let msg = format!(
                "Failed to read `.krui` file at `{}`: {e}",
                full_path.display()
            );
            return syn::Error::new(lit.span(), msg).to_compile_error().into();
        }
    };

    let doc = match compile_krui_source_from_path_with_options(
        &full_path,
        &source,
        CompileOptions {
            unknown_components: UnknownComponentPolicy::LowerToRustComponentCall,
            ..CompileOptions::default()
        },
    ) {
        Ok(d) => d,
        Err(e) => {
            return syn::Error::new(lit.span(), e.to_string())
                .to_compile_error()
                .into()
        }
    };

    let scanned = match plain_impl_scan::scan_sibling_state_file(&full_path, lit.span()) {
        Ok(s) => s,
        Err(err) => return err.to_compile_error().into(),
    };
    if let Some(ref scanned_state) = scanned {
        if let Err(err) =
            plain_impl_scan::validate_no_mut_self_calls(&doc, scanned_state, lit.span())
        {
            return err.to_compile_error().into();
        }
    }

    match codegen::expand_compiled_doc_with_state(&doc, lit.span(), scanned.as_ref()) {
        Ok(ts) => ts.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Derives `krui::__private::ui_types` conversion and read-only `Registry` support for `<for>`
/// row DTO `struct`s and domain `enum`s (`preview`-gated, zero release overhead).
#[proc_macro_derive(KruiValue)]
pub fn derive_krui_value(input: TokenStream) -> TokenStream {
    krui_value::expand_derive_krui_value(input)
}

/// State-holder attribute macro (`#[state_holder]`) for business/service state and actions.
#[proc_macro_attribute]
pub fn state_holder(attr: TokenStream, item: TokenStream) -> TokenStream {
    state_holder::expand_state_holder(attr, item)
}

/// Component attribute macro (`#[component]`) supporting both Track 1 `struct` components
/// (with `#[prop]` isolation and `#[on_frame]`) and Track 2 Setup-Once `pub fn` components.
#[proc_macro_attribute]
pub fn component(attr: TokenStream, item: TokenStream) -> TokenStream {
    component_macro::expand_component(attr, item)
}

/// Explicit alias for Track 2 Setup-Once function components (`#[krui_fn] pub fn ... -> Element`).
#[proc_macro_attribute]
pub fn krui_fn(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let item_fn = parse_macro_input!(item as syn::ItemFn);
    match fn_component::expand_fn_component(item_fn) {
        Ok(ts) => ts.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Marks a per-frame animation handler inside a `#[component]` `impl` block.
#[proc_macro_attribute]
pub fn on_frame(attr: TokenStream, item: TokenStream) -> TokenStream {
    component_macro::expand_on_frame(attr, item)
}
