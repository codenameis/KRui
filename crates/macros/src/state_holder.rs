//! `#[state_holder]` attribute macro for business/service state holders and action containers.
//!
//! Preserves exact reactive field types (`Signal<T>`, `Computed<T>`, `Callback<T>`) without
//! rewriting, enforces `AllowFromAppState`, rejects `#[on_frame]` (even across separate `impl` blocks),
//! and emits `debug + preview` `Registry` metadata under `cfg!(feature = "preview")`.

use crate::registry_codegen::{emit_impl_dispatch_helper, emit_struct_registry_impl};
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};
use syn::{parse_macro_input, Expr, Ident, ImplItem, Item, ItemImpl, ItemStruct, Type};

enum StateHolderArgs {
    Plain,
    Readonly,
    FromAppState(Box<Type>),
}

fn parse_state_holder_args(attr: TokenStream) -> Result<StateHolderArgs, syn::Error> {
    let raw = attr.to_string();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(StateHolderArgs::Plain);
    }
    if trimmed == "readonly" {
        return Ok(StateHolderArgs::Readonly);
    }
    if let Some(rest) = trimmed.strip_prefix("from") {
        let rest = rest.trim();
        if let Some(ty_str) = rest.strip_prefix('=') {
            let ty = syn::parse_str::<Type>(ty_str.trim()).map_err(|e| {
                syn::Error::new(
                    proc_macro2::Span::call_site(),
                    format!("Invalid type in `#[state_holder(from = ...)]`: {e}"),
                )
            })?;
            return Ok(StateHolderArgs::FromAppState(Box::new(ty)));
        }
    }
    Err(syn::Error::new(
        proc_macro2::Span::call_site(),
        format!("Unsupported `#[state_holder({trimmed})]` argument; expected `#[state_holder]`, `#[state_holder(readonly)]`, or `#[state_holder(from = AppState)]`"),
    ))
}

struct ParsedStateField {
    ident: Ident,
    ty: Type,
    injected: bool,
    default_expr: Option<Expr>,
}

fn parse_and_clean_fields(
    item_struct: &mut ItemStruct,
) -> Result<Vec<ParsedStateField>, syn::Error> {
    if !matches!(item_struct.fields, syn::Fields::Named(_)) {
        return Err(syn::Error::new_spanned(
            &*item_struct,
            "#[state_holder] requires a struct with named fields",
        ));
    }
    let syn::Fields::Named(named) = &mut item_struct.fields else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(named.named.len());
    for field in &mut named.named {
        let mut injected = false;
        let mut default_expr = None;
        let mut kept = Vec::with_capacity(field.attrs.len());
        for attr in &field.attrs {
            if attr.path().is_ident("state")
                || attr.path().is_ident("computed")
                || attr.path().is_ident("command")
            {
                return Err(syn::Error::new_spanned(
                    attr,
                    "Legacy field attributes `#[state]` / `#[computed]` / `#[command]` are removed; declare transparent `Signal<T>`, `Computed<T>`, and `Callback<T>` fields directly",
                ));
            }
            if attr.path().is_ident("prop") {
                return Err(syn::Error::new_spanned(
                    attr,
                    "`#[prop]` is only allowed on `#[component]` structs or functions, not `#[state_holder]`",
                ));
            }
            if attr.path().is_ident("on_frame") {
                return Err(syn::Error::new_spanned(
                    attr,
                    "`#[on_frame]` is forbidden on `#[state_holder]`",
                ));
            }
            if attr.path().is_ident("inject") || attr.path().is_ident("from_app_state") {
                injected = true;
                continue;
            }
            if attr.path().is_ident("default") {
                if let syn::Meta::NameValue(nv) = &attr.meta {
                    default_expr = Some(nv.value.clone());
                }
                continue;
            }
            kept.push(attr.clone());
        }
        field.attrs = kept;
        let ident = field.ident.clone().ok_or_else(|| {
            syn::Error::new_spanned(&*field, "#[state_holder] fields must be named")
        })?;
        out.push(ParsedStateField {
            ident,
            ty: field.ty.clone(),
            injected,
            default_expr,
        });
    }
    Ok(out)
}

fn expand_state_holder_struct(
    args: StateHolderArgs,
    mut item_struct: ItemStruct,
) -> Result<TokenStream2, syn::Error> {
    let readonly = matches!(args, StateHolderArgs::Readonly);
    let from_app_ty = match &args {
        StateHolderArgs::FromAppState(ty) => Some(ty.as_ref()),
        _ => None,
    };
    let parsed_fields = parse_and_clean_fields(&mut item_struct)?;
    let struct_name = &item_struct.ident;
    let field_specs: Vec<(&Ident, bool)> =
        parsed_fields.iter().map(|f| (&f.ident, false)).collect();
    let registry_tokens = emit_struct_registry_impl(struct_name, &field_specs, readonly);
    let from_app_impl = emit_from_app_state_impl(struct_name, &parsed_fields, from_app_ty);
    let (impl_generics, ty_generics, where_clause) = item_struct.generics.split_for_impl();
    let callable_anchor = if item_struct.generics.params.is_empty() {
        quote! {
            const _: fn(&#struct_name) -> &#struct_name = <#struct_name>::__krui_template_callable;
        }
    } else {
        quote! {}
    };

    Ok(quote! {
        #item_struct

        impl #impl_generics krui::__private::ui_types::AllowFromAppState for #struct_name #ty_generics #where_clause {}

        impl #impl_generics #struct_name #ty_generics #where_clause {
            #[doc(hidden)]
            #[inline]
            pub fn __krui_template_callable(&self) -> &Self {
                self
            }
        }
        #callable_anchor
        #from_app_impl
        #registry_tokens
    })
}

fn emit_from_app_state_impl(
    struct_name: &Ident,
    fields: &[ParsedStateField],
    app_ty: Option<&Type>,
) -> TokenStream2 {
    let Some(app_ty) = app_ty else {
        return quote! {};
    };
    let app_ident = format_ident!("__app_state");
    let field_inits: Vec<TokenStream2> = fields
        .iter()
        .map(|f| {
            let id = &f.ident;
            let ty = &f.ty;
            if f.injected {
                quote! { #id: <#ty as krui::FromAppState<#app_ty>>::from_app_state(#app_ident) }
            } else if let Some(def_expr) = &f.default_expr {
                quote! { #id: (#def_expr) }
            } else {
                quote! { #id: ::std::default::Default::default() }
            }
        })
        .collect();
    quote! {
        impl krui::FromAppState<#app_ty> for #struct_name {
            fn from_app_state(#app_ident: &#app_ty) -> Self {
                Self { #(#field_inits),* }
            }
        }
    }
}

fn expand_state_holder_impl(
    args: StateHolderArgs,
    item_impl: ItemImpl,
) -> Result<TokenStream2, syn::Error> {
    if !matches!(args, StateHolderArgs::Plain) {
        return Err(syn::Error::new_spanned(
            &item_impl,
            "`#[state_holder(...)]` arguments are only supported on `struct` definitions, not `impl` blocks",
        ));
    }
    if let Some((_, trait_path, _)) = &item_impl.trait_ {
        if trait_path
            .segments
            .last()
            .is_some_and(|s| s.ident == "AllowOnFrame")
        {
            return Err(syn::Error::new_spanned(
                trait_path,
                "`AllowOnFrame` cannot be implemented on a `#[state_holder]`",
            ));
        }
    }
    for item in &item_impl.items {
        if let ImplItem::Fn(method) = item {
            if let Some(bad_attr) = method.attrs.iter().find(|a| a.path().is_ident("on_frame")) {
                return Err(syn::Error::new_spanned(
                    bad_attr,
                    "`#[on_frame]` is forbidden inside `#[state_holder]`; move per-frame animation logic to a `#[component]`",
                ));
            }
        }
    }
    let preview_tokens = emit_impl_dispatch_helper(&item_impl);
    Ok(quote! {
        #item_impl
        #preview_tokens
    })
}

pub(crate) fn expand_state_holder(attr: TokenStream, item: TokenStream) -> TokenStream {
    let args = match parse_state_holder_args(attr) {
        Ok(a) => a,
        Err(e) => return e.to_compile_error().into(),
    };
    let parsed = parse_macro_input!(item as Item);
    let res = match parsed {
        Item::Struct(item_struct) => expand_state_holder_struct(args, item_struct),
        Item::Impl(item_impl) => expand_state_holder_impl(args, item_impl),
        other => Err(syn::Error::new_spanned(
            other,
            "`#[state_holder]` can only be applied to a `struct` or `impl` block",
        )),
    };
    match res {
        Ok(ts) => ts.into(),
        Err(e) => e.to_compile_error().into(),
    }
}
