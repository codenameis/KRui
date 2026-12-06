//! Track 2 Setup-Once function component macro (`#[component] pub fn MyComp(...) -> Element` / `#[krui_fn]`).
//!
//! Preserves PascalCase component function signatures while generating a zero-collision companion
//! struct, typestate `#[prop]` builder, and `KruiComponent` implementation so `.krui` and `krui! { ... }`
//! call Track 1 and Track 2 components transparently.

use crate::prop_builder::{build_props_and_typestate_builder, parse_prop_attr, PropSpec};
use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};
use syn::{FnArg, ItemFn, Pat, PatType};

pub(crate) fn expand_fn_component(mut item_fn: ItemFn) -> Result<TokenStream2, syn::Error> {
    let fn_ident = item_fn.sig.ident.clone();
    let fn_name_str = fn_ident.to_string();
    let first_is_upper = fn_name_str
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_uppercase());
    if !first_is_upper {
        return Err(syn::Error::new_spanned(
            &item_fn.sig.ident,
            "KRui component functions must use PascalCase (e.g. `pub fn Counter(...) -> Element`)",
        ));
    }

    let mut prop_specs = Vec::with_capacity(item_fn.sig.inputs.len());
    let mut call_args = Vec::with_capacity(item_fn.sig.inputs.len());

    for arg in &mut item_fn.sig.inputs {
        let FnArg::Typed(PatType { attrs, pat, ty, .. }) = arg else {
            return Err(syn::Error::new_spanned(
                arg,
                "Function component parameters cannot take `self`",
            ));
        };
        let Pat::Ident(pat_ident) = &**pat else {
            return Err(syn::Error::new_spanned(
                pat,
                "Function component prop parameters must be simple identifiers",
            ));
        };
        let mut saw_prop = false;
        let mut default_expr = None;
        let mut kept = Vec::new();
        for attr in attrs.drain(..) {
            if attr.path().is_ident("prop") {
                saw_prop = true;
                default_expr = parse_prop_attr(&attr)?;
            } else {
                kept.push(attr);
            }
        }
        *attrs = kept;
        if !saw_prop {
            return Err(syn::Error::new_spanned(
                pat_ident,
                "Every parameter of a function component must be annotated with `#[prop]` or `#[prop(default = ...)]`",
            ));
        }
        let pid = pat_ident.ident.clone();
        prop_specs.push(PropSpec {
            ident: pid.clone(),
            ty: (**ty).clone(),
            default_expr,
        });
        call_args.push(quote! { props.#pid });
    }

    let vis = item_fn.vis.clone();
    let props_ident = format_ident!("{fn_ident}Props");
    let builder_tokens = build_props_and_typestate_builder(&fn_ident, &vis, &prop_specs);
    let non_snake_expect = if fn_name_str.chars().any(|c| c.is_ascii_uppercase()) {
        quote! { #[expect(non_snake_case, reason = "PascalCase KRui function component")] }
    } else {
        quote! {}
    };

    Ok(quote! {
        #non_snake_expect
        #item_fn

        /// Type-namespace companion tag for function component `<#fn_ident />`.
        #vis struct #fn_ident {
            #[doc(hidden)]
            pub __krui_fn_marker: (),
        }

        #builder_tokens

        impl krui::KruiComponent for #fn_ident {
            type Props = #props_ident;
            type Output = krui::Element;

            fn render_with_props(props: Self::Props) -> Self::Output {
                #fn_ident(#(#call_args),*)
            }
        }
    })
}
