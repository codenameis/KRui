//! Compile-time typestate builder and `#[prop]` parsing shared by Track 1 and Track 2 components.

use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};
use syn::{Expr, Ident, Type};

pub(crate) struct PropSpec {
    pub(crate) ident: Ident,
    pub(crate) ty: Type,
    pub(crate) default_expr: Option<Expr>,
}

fn is_plain_string_type(ty: &Type) -> bool {
    let Type::Path(tp) = ty else {
        return false;
    };
    tp.qself.is_none()
        && tp.path.segments.last().is_some_and(|seg| {
            seg.ident == "String" && matches!(seg.arguments, syn::PathArguments::None)
        })
}

fn is_read_signal_type(ty: &Type) -> bool {
    let Type::Path(tp) = ty else {
        return false;
    };
    tp.qself.is_none()
        && tp.path.segments.last().is_some_and(|seg| {
            seg.ident == "ReadSignal"
                && matches!(seg.arguments, syn::PathArguments::AngleBracketed(_))
        })
}

pub(crate) fn parse_prop_attr(attr: &syn::Attribute) -> Result<Option<Expr>, syn::Error> {
    match &attr.meta {
        syn::Meta::Path(_) => Ok(None),
        syn::Meta::List(_) => attr
            .parse_args_with(|input: syn::parse::ParseStream<'_>| {
                let kw: Ident = input.parse()?;
                if kw != "default" {
                    return Err(syn::Error::new_spanned(
                        kw,
                        "Unsupported `#[prop(...)]` syntax; use `#[prop]`, `#[prop(default)]`, or `#[prop(default = expr)]`",
                    ));
                }
                if input.is_empty() {
                    return Ok(Some(syn::parse_quote!(
                        ::std::default::Default::default()
                    )));
                }
                input.parse::<syn::Token![=]>()?;
                let expr: Expr = input.parse()?;
                if !input.is_empty() {
                    return Err(input.error("Unexpected trailing tokens after `#[prop(default = ...)]`"));
                }
                Ok(Some(expr))
            }),
        syn::Meta::NameValue(_) => Err(syn::Error::new_spanned(
            attr,
            "Use `#[prop]` or `#[prop(default = expr)]`",
        )),
    }
}

pub(crate) fn build_props_and_typestate_builder(
    comp_ident: &Ident,
    vis: &syn::Visibility,
    props: &[PropSpec],
) -> TokenStream2 {
    let props_ident = format_ident!("{comp_ident}Props");
    let builder_ident = format_ident!("{comp_ident}PropsBuilder");
    let missing_ident = format_ident!("__KruiMissing{comp_ident}Prop");
    let req_indices: Vec<usize> = props
        .iter()
        .enumerate()
        .filter(|(_, p)| p.default_expr.is_none())
        .map(|(i, _)| i)
        .collect();
    let req_params: Vec<Ident> = (0..req_indices.len())
        .map(|i| format_ident!("__R{i}"))
        .collect();
    let ctx = BuilderCtx {
        comp_ident,
        vis,
        props,
        props_ident: &props_ident,
        builder_ident: &builder_ident,
        missing_ident: &missing_ident,
        req_indices: &req_indices,
        req_params: &req_params,
    };
    let (mut setter_impls, mut setter_checks) = (Vec::new(), Vec::new());
    for (p_idx, prop) in props.iter().enumerate() {
        let (s_impl, s_chk) = emit_prop_setter(prop, p_idx, &ctx);
        setter_impls.push(s_impl);
        setter_checks.push(s_chk);
    }
    assemble_builder_tokens(&ctx, &setter_impls, &setter_checks)
}

struct BuilderCtx<'a> {
    comp_ident: &'a Ident,
    vis: &'a syn::Visibility,
    props: &'a [PropSpec],
    props_ident: &'a Ident,
    builder_ident: &'a Ident,
    missing_ident: &'a Ident,
    req_indices: &'a [usize],
    req_params: &'a [Ident],
}

fn builder_path_with_args(builder_ident: &Ident, args: &[TokenStream2]) -> TokenStream2 {
    if args.is_empty() {
        quote! { #builder_ident }
    } else {
        quote! { #builder_ident<#(#args),*> }
    }
}

fn builder_turbofish_with_args(builder_ident: &Ident, args: &[TokenStream2]) -> TokenStream2 {
    if args.is_empty() {
        quote! { #builder_ident }
    } else {
        quote! { #builder_ident::<#(#args),*> }
    }
}

fn emit_prop_setter(
    prop: &PropSpec,
    p_idx: usize,
    ctx: &BuilderCtx<'_>,
) -> (TokenStream2, TokenStream2) {
    let p_ty = &prop.ty;
    let (param_ty, convert_val) = if is_plain_string_type(p_ty) {
        (
            quote! { impl ::std::convert::Into<::std::string::String> },
            quote! { ::std::convert::Into::into(value) },
        )
    } else if is_read_signal_type(p_ty) {
        (
            quote! { impl ::std::convert::Into<#p_ty> },
            quote! { ::std::convert::Into::into(value) },
        )
    } else {
        (quote! { #p_ty }, quote! { value })
    };
    match ctx.req_indices.iter().position(|&ri| ri == p_idx) {
        None => emit_optional_prop_setter(prop, &param_ty, &convert_val, ctx),
        Some(req_pos) => emit_required_prop_setter(prop, req_pos, &param_ty, &convert_val, ctx),
    }
}

fn emit_optional_prop_setter(
    prop: &PropSpec,
    param_ty: &TokenStream2,
    convert_val: &TokenStream2,
    ctx: &BuilderCtx<'_>,
) -> (TokenStream2, TokenStream2) {
    let (p_id, p_ty) = (&prop.ident, &prop.ty);
    let (builder_ident, missing_ident) = (ctx.builder_ident, ctx.missing_ident);
    let req_params = ctx.req_params;
    let missing_tys: Vec<TokenStream2> = (0..ctx.req_indices.len())
        .map(|_| quote! { #missing_ident })
        .collect();
    let missing_ref = builder_path_with_args(builder_ident, &missing_tys);
    let missing_expr = builder_turbofish_with_args(builder_ident, &missing_tys);
    let param_args: Vec<TokenStream2> = req_params.iter().map(|p| quote! { #p }).collect();
    let impl_ty = builder_path_with_args(builder_ident, &param_args);
    let s_impl = quote! {
        impl<#(#req_params),*> #impl_ty {
            pub fn #p_id(mut self, value: #param_ty) -> Self {
                self.#p_id = #convert_val;
                self
            }
        }
    };
    let s_chk = quote! { let _: fn(#missing_ref, #p_ty) -> #missing_ref = #missing_expr::#p_id; };
    (s_impl, s_chk)
}

fn substitute_param_slots(
    len: usize,
    target_pos: usize,
    replacement: &TokenStream2,
    default_fn: impl Fn(usize) -> TokenStream2,
) -> Vec<TokenStream2> {
    (0..len)
        .map(|i| {
            if i == target_pos {
                replacement.clone()
            } else {
                default_fn(i)
            }
        })
        .collect()
}

struct RequiredSetterSlots {
    other_params: Vec<Ident>,
    impl_args: Vec<TokenStream2>,
    ret_args: Vec<TokenStream2>,
    rest_assigns: Vec<TokenStream2>,
    fn_in: Vec<TokenStream2>,
    fn_out: Vec<TokenStream2>,
}

fn build_required_setter_slots(
    prop: &PropSpec,
    req_pos: usize,
    ctx: &BuilderCtx<'_>,
) -> RequiredSetterSlots {
    let (p_id, p_ty) = (&prop.ident, &prop.ty);
    let missing_ident = ctx.missing_ident;
    let req_params = ctx.req_params;
    let other_params: Vec<Ident> = req_params
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != req_pos)
        .map(|(_, id)| id.clone())
        .collect();
    let impl_args =
        substitute_param_slots(req_params.len(), req_pos, &quote!(#missing_ident), |i| {
            let p = &req_params[i];
            quote!(#p)
        });
    let ret_args = substitute_param_slots(req_params.len(), req_pos, &quote!(#p_ty), |i| {
        let p = &req_params[i];
        quote!(#p)
    });
    let rest_assigns: Vec<TokenStream2> = ctx
        .props
        .iter()
        .filter(|other| other.ident != *p_id)
        .map(|other| {
            let oid = &other.ident;
            quote! { #oid: self.#oid }
        })
        .collect();
    let fn_in: Vec<TokenStream2> = (0..req_params.len())
        .map(|_| quote!(#missing_ident))
        .collect();
    let fn_out = substitute_param_slots(
        req_params.len(),
        req_pos,
        &quote!(#p_ty),
        |_| quote!(#missing_ident),
    );
    RequiredSetterSlots {
        other_params,
        impl_args,
        ret_args,
        rest_assigns,
        fn_in,
        fn_out,
    }
}

fn emit_required_setter_impl(
    p_id: &Ident,
    param_ty: &TokenStream2,
    convert_val: &TokenStream2,
    builder_ident: &Ident,
    slots: &RequiredSetterSlots,
) -> TokenStream2 {
    let other_params = &slots.other_params;
    let impl_args = &slots.impl_args;
    let ret_args = &slots.ret_args;
    let rest_assigns = &slots.rest_assigns;
    quote! {
        impl<#(#other_params),*> #builder_ident<#(#impl_args),*> {
            pub fn #p_id(self, value: #param_ty) -> #builder_ident<#(#ret_args),*> {
                #builder_ident { #p_id: #convert_val, #(#rest_assigns,)* }
            }
        }
    }
}

fn emit_required_setter_check(
    p_id: &Ident,
    p_ty: &Type,
    builder_ident: &Ident,
    slots: &RequiredSetterSlots,
) -> TokenStream2 {
    let fn_in = &slots.fn_in;
    let fn_out = &slots.fn_out;
    quote! {
        let _: fn(#builder_ident<#(#fn_in),*>, #p_ty) -> #builder_ident<#(#fn_out),*> =
            #builder_ident::<#(#fn_in),*>::#p_id;
    }
}

fn emit_required_prop_setter(
    prop: &PropSpec,
    req_pos: usize,
    param_ty: &TokenStream2,
    convert_val: &TokenStream2,
    ctx: &BuilderCtx<'_>,
) -> (TokenStream2, TokenStream2) {
    let slots = build_required_setter_slots(prop, req_pos, ctx);
    let s_impl = emit_required_setter_impl(
        &prop.ident,
        param_ty,
        convert_val,
        ctx.builder_ident,
        &slots,
    );
    let s_chk = emit_required_setter_check(&prop.ident, &prop.ty, ctx.builder_ident, &slots);
    (s_impl, s_chk)
}

fn collect_builder_field_tokens(
    ctx: &BuilderCtx<'_>,
) -> (Vec<TokenStream2>, Vec<TokenStream2>, Vec<TokenStream2>) {
    let (props, missing_ident) = (ctx.props, ctx.missing_ident);
    let props_struct_fields = props
        .iter()
        .map(|p| {
            let (id, ty) = (&p.ident, &p.ty);
            quote! { pub #id: #ty }
        })
        .collect();
    let builder_fields = props
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let (id, ty) = (&p.ident, &p.ty);
            match ctx.req_indices.iter().position(|&ri| ri == i) {
                Some(req_pos) => {
                    let par = &ctx.req_params[req_pos];
                    quote! { #id: #par }
                }
                None => quote! { #id: #ty },
            }
        })
        .collect();
    let init_fields = props
        .iter()
        .map(|p| {
            let id = &p.ident;
            match &p.default_expr {
                None => quote! { #id: #missing_ident },
                Some(def_expr) => quote! { #id: (#def_expr) },
            }
        })
        .collect();
    (props_struct_fields, builder_fields, init_fields)
}

fn assemble_builder_tokens(
    ctx: &BuilderCtx<'_>,
    setter_impls: &[TokenStream2],
    setter_checks: &[TokenStream2],
) -> TokenStream2 {
    let (comp_ident, vis, props) = (ctx.comp_ident, ctx.vis, ctx.props);
    let (props_ident, builder_ident, missing_ident) =
        (ctx.props_ident, ctx.builder_ident, ctx.missing_ident);
    let (props_struct_fields, builder_fields, init_fields) = collect_builder_field_tokens(ctx);
    let missing_tys: Vec<TokenStream2> = (0..ctx.req_indices.len())
        .map(|_| quote! { #missing_ident })
        .collect();
    let concrete_tys: Vec<TokenStream2> = ctx
        .req_indices
        .iter()
        .map(|&ri| {
            let ty = &props[ri].ty;
            quote! { #ty }
        })
        .collect();
    let param_args: Vec<TokenStream2> = ctx.req_params.iter().map(|p| quote! { #p }).collect();
    let builder_decl_ty = builder_path_with_args(builder_ident, &param_args);
    let builder_ret_ty = builder_path_with_args(builder_ident, &missing_tys);
    let build_impl_ty = builder_path_with_args(builder_ident, &concrete_tys);
    let build_expr_ty = builder_turbofish_with_args(builder_ident, &concrete_tys);
    let prop_assigns: Vec<TokenStream2> = props
        .iter()
        .map(|p| {
            let id = &p.ident;
            quote! { #id: self.#id }
        })
        .collect();
    quote! {
        #[doc(hidden)]
        #vis struct #missing_ident;
        #vis struct #props_ident { #(#props_struct_fields,)* }
        #[doc(hidden)]
        #vis struct #builder_decl_ty { #(#builder_fields,)* }
        impl #comp_ident {
            #[doc(hidden)]
            pub fn __krui_props_builder() -> #builder_ret_ty {
                #builder_ident { #(#init_fields,)* }
            }
        }
        #(#setter_impls)*
        impl #build_impl_ty {
            #[doc(hidden)]
            pub fn build_props(self) -> #props_ident {
                #props_ident { #(#prop_assigns,)* }
            }
        }
        const _: fn() = || {
            let _: fn() -> #builder_ret_ty = #comp_ident::__krui_props_builder;
            let _: fn(#build_impl_ty) -> #props_ident = #build_expr_ty::build_props;
            #(#setter_checks)*
        };
    }
}
