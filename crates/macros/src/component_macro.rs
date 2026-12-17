//! `#[component]` (`struct` / `impl` / `fn`) and `#[on_frame]` macro implementations.
//!
//! Enforces strict `#[prop]` boundary isolation via compile-time typestate builders,
//! forbids `FromAppState` / service injection inside components, permits `#[on_frame]` ONLY on
//! components (`AllowOnFrame`), and emits `debug + preview` `Registry` metadata.

use crate::expr_vars::collect_free_idents_from_node;
use crate::fn_component::expand_fn_component;
use crate::prop_builder::{build_props_and_typestate_builder, parse_prop_attr, PropSpec};
use crate::registry_codegen::{emit_impl_dispatch_helper, emit_struct_registry_impl};
use crate::static_codegen::expand_compiled_doc_static;
use krui_compiler::{
    compile_krui_source_from_path_with_options, compile_krui_source_with_options, CompileOptions,
    UnknownComponentPolicy,
};
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};
use std::collections::HashSet;
use syn::{parse_macro_input, Expr, Ident, Item, ItemImpl, ItemStruct, Type};

enum TemplateSource {
    None,
    FilePath(String),
    Inline(String),
    Manual,
}

fn parse_component_attr(attr: TokenStream) -> Result<TemplateSource, syn::Error> {
    let raw = attr.to_string();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(TemplateSource::None);
    }
    if trimmed == "manual" {
        return Ok(TemplateSource::Manual);
    }
    if let Some(rest) = trimmed.strip_prefix("template_inline") {
        if let Some(rhs) = rest.trim().strip_prefix('=') {
            let lit: syn::LitStr = syn::parse_str(rhs.trim())?;
            return Ok(TemplateSource::Inline(lit.value()));
        }
    }
    if let Some(rest) = trimmed.strip_prefix("template") {
        if let Some(rhs) = rest.trim().strip_prefix('=') {
            let lit: syn::LitStr = syn::parse_str(rhs.trim())?;
            return Ok(TemplateSource::FilePath(lit.value()));
        }
    }
    Err(syn::Error::new(
        proc_macro2::Span::call_site(),
        format!(
            "Unsupported `#[component({trimmed})]` attribute; expected `#[component]`, `#[component(template = \"...\")]`, `#[component(template_inline = \"...\")]`, or `#[component(manual)]`"
        ),
    ))
}

fn type_mentions_app_state(ty: &Type) -> bool {
    let s = quote!(#ty).to_string();
    s.contains("FromAppState") || s.contains("AppState")
}

struct ParsedComponentStruct {
    props: Vec<PropSpec>,
    internal_fields: Vec<(Ident, Option<Expr>)>,
    all_field_specs: Vec<(Ident, bool)>,
}

fn inspect_component_struct_fields(
    item_struct: &mut ItemStruct,
) -> Result<ParsedComponentStruct, syn::Error> {
    if !matches!(item_struct.fields, syn::Fields::Named(_)) {
        return Err(syn::Error::new_spanned(
            &*item_struct,
            "#[component] struct must have named fields (use `{}` for zero-field components)",
        ));
    }
    let syn::Fields::Named(named) = &mut item_struct.fields else {
        return Ok(ParsedComponentStruct {
            props: Vec::new(),
            internal_fields: Vec::new(),
            all_field_specs: Vec::new(),
        });
    };
    let mut props = Vec::new();
    let mut internal_fields = Vec::new();
    let mut all_field_specs = Vec::with_capacity(named.named.len());

    for field in &mut named.named {
        if type_mentions_app_state(&field.ty) {
            return Err(syn::Error::new_spanned(
                &field.ty,
                "`#[component]` cannot inject `FromAppState` / `AppState`; pass services via `#[state_holder]` or context hooks",
            ));
        }
        let mut is_prop = false;
        let mut prop_default = None;
        let mut internal_default = None;
        let mut kept = Vec::with_capacity(field.attrs.len());
        for attr in &field.attrs {
            if attr.path().is_ident("inject")
                || attr.path().is_ident("service")
                || attr.path().is_ident("from_app_state")
            {
                return Err(syn::Error::new_spanned(
                    attr,
                    "`FromAppState` service injection (`#[inject]`) is forbidden in `#[component]`; move shared service dependencies to `#[state_holder]`",
                ));
            }
            if attr.path().is_ident("state")
                || attr.path().is_ident("computed")
                || attr.path().is_ident("command")
            {
                return Err(syn::Error::new_spanned(
                    attr,
                    "Legacy field attributes are removed; declare transparent `Signal<T>`, `Computed<T>`, and `Callback<T>` fields directly",
                ));
            }
            if attr.path().is_ident("prop") {
                is_prop = true;
                prop_default = parse_prop_attr(attr)?;
                continue;
            }
            if attr.path().is_ident("default") {
                if let syn::Meta::NameValue(nv) = &attr.meta {
                    internal_default = Some(nv.value.clone());
                }
                continue;
            }
            kept.push(attr.clone());
        }
        field.attrs = kept;
        let ident = field.ident.clone().ok_or_else(|| {
            syn::Error::new_spanned(&*field, "#[component] struct fields must be named")
        })?;
        if is_prop {
            props.push(PropSpec {
                ident: ident.clone(),
                ty: field.ty.clone(),
                default_expr: prop_default,
            });
        } else {
            internal_fields.push((ident.clone(), internal_default));
        }
        all_field_specs.push((ident, is_prop));
    }
    Ok(ParsedComponentStruct {
        props,
        internal_fields,
        all_field_specs,
    })
}

fn emit_paired_template_render(
    comp_ident: &Ident,
    tpl_source: &TemplateSource,
    all_field_names: &[&Ident],
) -> Result<TokenStream2, syn::Error> {
    let (tracked_file_tok, doc) = match tpl_source {
        TemplateSource::FilePath(rel_path) => {
            let manifest_dir =
                std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string());
            let full_path = std::path::Path::new(&manifest_dir).join(rel_path);
            let full_path_str = full_path.to_string_lossy().into_owned();
            let src = std::fs::read_to_string(&full_path).map_err(|e| {
                syn::Error::new(
                    comp_ident.span(),
                    format!(
                        "Failed to read component template `{}`: {e}",
                        full_path.display()
                    ),
                )
            })?;
            let compiled = compile_krui_source_from_path_with_options(
                &full_path,
                &src,
                CompileOptions {
                    unknown_components: UnknownComponentPolicy::LowerToRustComponentCall,
                    ..CompileOptions::default()
                },
            )
            .map_err(|e| syn::Error::new(comp_ident.span(), e.to_string()))?;
            (
                quote! { const _: &[u8] = include_bytes!(#full_path_str); },
                compiled,
            )
        }
        TemplateSource::Inline(markup) => {
            let compiled = compile_krui_source_with_options(
                markup,
                CompileOptions {
                    unknown_components: UnknownComponentPolicy::LowerToRustComponentCall,
                    ..CompileOptions::default()
                },
            )
            .map_err(|e| syn::Error::new(comp_ident.span(), e.to_string()))?;
            (quote! {}, compiled)
        }
        TemplateSource::None | TemplateSource::Manual => return Ok(quote! {}),
    };
    let mut used_idents = Vec::new();
    for root in &doc.roots {
        collect_free_idents_from_node(root, comp_ident.span(), &[], &mut used_idents)?;
    }
    let used_names: HashSet<String> = used_idents.iter().map(ToString::to_string).collect();
    let local_bindings: Vec<TokenStream2> = all_field_names
        .iter()
        .filter(|fid| used_names.contains(&fid.to_string()))
        .map(|fid| quote! { let #fid = self.#fid.clone(); })
        .collect();
    let fragment_toks = expand_compiled_doc_static(&doc, comp_ident.span())?;
    Ok(quote! {
        impl #comp_ident {
            /// Renders this component's paired template into a `ViewFragment`.
            pub fn render(&self) -> krui::Element {
                #tracked_file_tok
                #(#local_bindings)*
                #fragment_toks
            }
        }
    })
}

fn reject_from_app_state_generics(generics: &syn::Generics) -> Result<(), syn::Error> {
    for param in &generics.params {
        if let syn::GenericParam::Type(tp) = param {
            if tp
                .bounds
                .iter()
                .any(|b| quote!(#b).to_string().contains("FromAppState"))
            {
                return Err(syn::Error::new_spanned(
                    tp,
                    "`#[component]` cannot constrain generics with `FromAppState`",
                ));
            }
        }
    }
    if let Some(wc) = &generics.where_clause {
        if quote!(#wc).to_string().contains("FromAppState") {
            return Err(syn::Error::new_spanned(
                wc,
                "`#[component]` cannot constrain `where` clauses with `FromAppState`",
            ));
        }
    }
    Ok(())
}

fn expand_component_struct(
    tpl_source: TemplateSource,
    mut item_struct: ItemStruct,
) -> Result<TokenStream2, syn::Error> {
    reject_from_app_state_generics(&item_struct.generics)?;
    let parsed = inspect_component_struct_fields(&mut item_struct)?;
    let struct_name = &item_struct.ident;
    let vis = &item_struct.vis;
    let props_ident = format_ident!("{struct_name}Props");
    let builder_tokens = build_props_and_typestate_builder(struct_name, vis, &parsed.props);
    let field_names_only: Vec<&Ident> = parsed.all_field_specs.iter().map(|(id, _)| id).collect();
    let field_specs_ref: Vec<(&Ident, bool)> = parsed
        .all_field_specs
        .iter()
        .map(|(id, p)| (id, *p))
        .collect();
    let render_impl = emit_paired_template_render(struct_name, &tpl_source, &field_names_only)?;
    let registry_tokens = emit_struct_registry_impl(struct_name, &field_specs_ref, false);

    let prop_inits: Vec<TokenStream2> = parsed
        .props
        .iter()
        .map(|p| {
            let id = &p.ident;
            quote! { #id: props.#id }
        })
        .collect();
    let internal_inits: Vec<TokenStream2> = parsed
        .internal_fields
        .iter()
        .map(|(id, def_opt)| match def_opt {
            Some(expr) => quote! { #id: (#expr) },
            None => quote! { #id: ::std::default::Default::default() },
        })
        .collect();

    let krui_component_impl = if matches!(tpl_source, TemplateSource::Manual) {
        quote! {}
    } else {
        quote! {
            impl krui::KruiComponent for #struct_name {
                type Props = #props_ident;
                type Output = krui::Element;

                fn render_with_props(props: Self::Props) -> Self::Output {
                    let component = Self {
                        #(#prop_inits,)*
                        #(#internal_inits,)*
                    };
                    component.render()
                }
            }
        }
    };

    Ok(quote! {
        #item_struct

        impl krui::__private::ui_types::AllowOnFrame for #struct_name {}

        impl #struct_name {
            #[doc(hidden)]
            #[inline]
            pub fn __krui_template_callable(&self) -> &Self {
                self
            }
        }

        const _: fn(&#struct_name) -> &#struct_name = <#struct_name>::__krui_template_callable;

        #builder_tokens
        #render_impl
        #krui_component_impl
        #registry_tokens
    })
}

fn expand_component_impl(item_impl: ItemImpl) -> Result<TokenStream2, syn::Error> {
    if let Some((_, trait_path, _)) = &item_impl.trait_ {
        let last_seg = trait_path.segments.last().map(|s| s.ident.to_string());
        if matches!(
            last_seg.as_deref(),
            Some("FromAppState" | "AllowFromAppState")
        ) {
            return Err(syn::Error::new_spanned(
                trait_path,
                "`#[component]` cannot implement `FromAppState`; move application state & services into `#[state_holder]`",
            ));
        }
    }
    let preview_tokens = emit_impl_dispatch_helper(&item_impl);
    Ok(quote! {
        #item_impl
        #preview_tokens
    })
}

pub(crate) fn expand_component(attr: TokenStream, item: TokenStream) -> TokenStream {
    let tpl_source = match parse_component_attr(attr) {
        Ok(src) => src,
        Err(e) => return e.to_compile_error().into(),
    };
    let parsed = parse_macro_input!(item as Item);
    let res = match parsed {
        Item::Struct(item_struct) => expand_component_struct(tpl_source, item_struct),
        Item::Impl(item_impl) => expand_component_impl(item_impl),
        Item::Fn(item_fn) => {
            if !matches!(tpl_source, TemplateSource::None) {
                Err(syn::Error::new_spanned(
                    &item_fn.sig,
                    "`#[component(...)]` options are not valid on function components; return `krui! { ... }` directly from the function body",
                ))
            } else {
                expand_fn_component(item_fn)
            }
        }
        other => Err(syn::Error::new_spanned(
            other,
            "`#[component]` can only be applied to a `struct`, `impl`, or function component",
        )),
    };
    match res {
        Ok(ts) => ts.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

pub(crate) fn expand_on_frame(attr: TokenStream, item: TokenStream) -> TokenStream {
    if !attr.is_empty() {
        return syn::Error::new(
            proc_macro2::Span::call_site(),
            "`#[on_frame]` does not accept arguments",
        )
        .to_compile_error()
        .into();
    }
    let Ok(mut method) = syn::parse::<syn::ImplItemFn>(item.clone()) else {
        return syn::Error::new(
            proc_macro2::Span::call_site(),
            "`#[on_frame]` can only be placed on a method inside an `impl` block (of a `#[component]`)",
        )
        .to_compile_error()
        .into();
    };
    let guard_stmt: syn::Stmt = syn::parse_quote! {
        krui::__private::ui_types::assert_allow_on_frame::<Self>();
    };
    method.block.stmts.insert(0, guard_stmt);
    quote! { #method }.into()
}
