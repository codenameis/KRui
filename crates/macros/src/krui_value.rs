//! `#[derive(KruiValue)]` procedural derive macro for `<for>` row DTOs and domain enums.
//!
//! Emits zero preview-registry overhead when `feature = "preview"` is disabled, while still
//! validating against unsupported unions and exposing [`IntoKruiTemplateScalar`] on unit enums.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Fields, Ident, Index, Type, Variant};

pub(crate) fn expand_derive_krui_value(input: TokenStream) -> TokenStream {
    let parsed = match syn::parse::<DeriveInput>(input) {
        Ok(d) => d,
        Err(e) => return e.to_compile_error().into(),
    };
    match generate_krui_value_impl(parsed) {
        Ok(ts) => ts.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

fn generate_krui_value_impl(input: DeriveInput) -> Result<TokenStream2, syn::Error> {
    if matches!(input.data, Data::Union(_)) {
        return Err(syn::Error::new_spanned(
            &input,
            "`#[derive(KruiValue)]` is only supported on `struct` and `enum` types, not `union`",
        ));
    }
    let scalar_impl = emit_unit_enum_scalar_impl(&input);
    if !cfg!(feature = "preview") {
        return Ok(scalar_impl);
    }
    let preview_impls = match &input.data {
        Data::Struct(ds) => emit_struct_krui_value(&input, &ds.fields),
        Data::Enum(de) => {
            let variants: Vec<&Variant> = de.variants.iter().collect();
            emit_enum_krui_value(&input, &variants)
        }
        Data::Union(_) => quote! {},
    };
    Ok(quote! {
        #scalar_impl
        #preview_impls
    })
}

fn emit_unit_enum_scalar_impl(input: &DeriveInput) -> TokenStream2 {
    let Data::Enum(de) = &input.data else {
        return quote! {};
    };
    if !input.generics.params.is_empty()
        || !de.variants.iter().all(|v| matches!(v.fields, Fields::Unit))
    {
        return quote! {};
    }
    let ident = &input.ident;
    let arms: Vec<TokenStream2> = de
        .variants
        .iter()
        .map(|v| {
            let v_ident = &v.ident;
            let v_str = v_ident.to_string();
            quote! { Self::#v_ident => #v_str, }
        })
        .collect();
    quote! {
        impl krui::__private::ui_types::IntoKruiTemplateScalar for #ident {
            fn into_krui_scalar(&self) -> krui::__private::ui_types::KruiTemplateScalar {
                let name = match self { #(#arms)* };
                krui::__private::ui_types::KruiTemplateScalar::Str(name.to_string())
            }
        }
    }
}

fn preview_bounds_for_generics(
    generics: &syn::Generics,
) -> (
    syn::ImplGenerics<'_>,
    syn::TypeGenerics<'_>,
    syn::WhereClause,
) {
    let (impl_gen, ty_gen, where_opt) = generics.split_for_impl();
    let mut where_clause = where_opt.cloned().unwrap_or_else(|| syn::WhereClause {
        where_token: Default::default(),
        predicates: Default::default(),
    });
    for tp in generics.type_params() {
        let id = &tp.ident;
        let pred: syn::WherePredicate = syn::parse_quote!(
            #id: ::std::clone::Clone
                + krui::__private::ui_types::IntoRegistryValue
                + krui::__private::ui_types::TryFromRegistryValue
                + 'static
        );
        where_clause.predicates.push(pred);
    }
    (impl_gen, ty_gen, where_clause)
}

fn extend_where_clause(base: &syn::WhereClause, extra: syn::WherePredicate) -> syn::WhereClause {
    let mut out = base.clone();
    out.predicates.push(extra);
    out
}

fn emit_struct_krui_value(input: &DeriveInput, fields: &Fields) -> TokenStream2 {
    match fields {
        Fields::Unit => emit_unit_struct_krui_value(input),
        Fields::Unnamed(unnamed) => {
            let tys: Vec<&Type> = unnamed.unnamed.iter().map(|f| &f.ty).collect();
            emit_tuple_struct_krui_value(input, &tys)
        }
        Fields::Named(named) => {
            let pairs: Vec<(&Ident, &Type)> = named
                .named
                .iter()
                .filter_map(|f| f.ident.as_ref().map(|id| (id, &f.ty)))
                .collect();
            emit_named_struct_krui_value(input, &pairs)
        }
    }
}

fn emit_unit_struct_krui_value(input: &DeriveInput) -> TokenStream2 {
    let ident = &input.ident;
    let name_str = ident.to_string();
    let (impl_gen, ty_gen, where_clause) = preview_bounds_for_generics(&input.generics);
    let reg_where = extend_where_clause(
        &where_clause,
        syn::parse_quote!(Self: ::std::clone::Clone + 'static),
    );
    quote! {
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::IntoRegistryValue for #ident #ty_gen #where_clause {
            fn into_registry_value(self) -> krui::__private::ui_types::Value {
                krui::__private::ui_types::Value::Str(#name_str.to_string())
            }
        }
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::TryFromRegistryValue for #ident #ty_gen #where_clause {
            fn try_from_registry_value(v: &krui::__private::ui_types::Value) -> ::std::option::Option<Self> {
                matches!(v.as_str().map(str::trim), ::std::option::Option::Some(#name_str)).then_some(Self)
            }
        }
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::RegistryFieldExt for #ident #ty_gen #reg_where {
            fn registry_field_get(&self) -> ::std::option::Option<krui::__private::ui_types::Value> {
                ::std::option::Option::Some(krui::__private::ui_types::Value::Str(#name_str.to_string()))
            }
        }
    }
}

fn emit_tuple_struct_krui_value(input: &DeriveInput, tys: &[&Type]) -> TokenStream2 {
    let ident = &input.ident;
    let (impl_gen, ty_gen, where_clause) = preview_bounds_for_generics(&input.generics);
    let reg_where = extend_where_clause(
        &where_clause,
        syn::parse_quote!(Self: ::std::clone::Clone + 'static),
    );
    if let [ty0] = tys {
        return quote! {
            #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
            impl #impl_gen krui::__private::ui_types::IntoRegistryValue for #ident #ty_gen #where_clause {
                fn into_registry_value(self) -> krui::__private::ui_types::Value {
                    krui::__private::ui_types::IntoRegistryValue::into_registry_value(self.0)
                }
            }
            #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
            impl #impl_gen krui::__private::ui_types::TryFromRegistryValue for #ident #ty_gen #where_clause {
                fn try_from_registry_value(v: &krui::__private::ui_types::Value) -> ::std::option::Option<Self> {
                    <#ty0 as krui::__private::ui_types::TryFromRegistryValue>::try_from_registry_value(v).map(Self)
                }
            }
            #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
            impl #impl_gen krui::__private::ui_types::RegistryFieldExt for #ident #ty_gen #reg_where {
                fn registry_field_get(&self) -> ::std::option::Option<krui::__private::ui_types::Value> {
                    ::std::option::Option::Some(
                        krui::__private::ui_types::IntoRegistryValue::into_registry_value(
                            ::std::clone::Clone::clone(&self.0),
                        ),
                    )
                }
            }
        };
    }
    let idx_strs: Vec<String> = (0..tys.len()).map(|i| i.to_string()).collect();
    let idx_toks: Vec<Index> = (0..tys.len()).map(Index::from).collect();
    quote! {
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::IntoRegistryValue for #ident #ty_gen #where_clause {
            fn into_registry_value(self) -> krui::__private::ui_types::Value {
                let mut reg = krui::__private::ui_types::ScopeRegistry::new();
                #(reg.insert_value(#idx_strs, krui::__private::ui_types::IntoRegistryValue::into_registry_value(self.#idx_toks));)*
                krui::__private::ui_types::Value::Record(::std::rc::Rc::new(reg))
            }
        }
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::TryFromRegistryValue for #ident #ty_gen #where_clause {
            fn try_from_registry_value(v: &krui::__private::ui_types::Value) -> ::std::option::Option<Self> {
                let krui::__private::ui_types::Value::Record(rec) = v else { return ::std::option::Option::None; };
                ::std::option::Option::Some(Self(#(
                    <#tys as krui::__private::ui_types::TryFromRegistryValue>::try_from_registry_value(&rec.get(#idx_strs)?)?,
                )*))
            }
        }
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::RegistryFieldExt for #ident #ty_gen #reg_where {
            fn registry_field_get(&self) -> ::std::option::Option<krui::__private::ui_types::Value> {
                ::std::option::Option::Some(krui::__private::ui_types::IntoRegistryValue::into_registry_value(
                    ::std::clone::Clone::clone(self),
                ))
            }
        }
    }
}

fn emit_named_struct_krui_value(input: &DeriveInput, fields: &[(&Ident, &Type)]) -> TokenStream2 {
    let ident = &input.ident;
    let (impl_gen, ty_gen, where_clause) = preview_bounds_for_generics(&input.generics);
    let static_where = extend_where_clause(&where_clause, syn::parse_quote!(Self: 'static));
    let reg_where = extend_where_clause(
        &where_clause,
        syn::parse_quote!(Self: ::std::clone::Clone + 'static),
    );
    let f_idents: Vec<&Ident> = fields.iter().map(|(id, _)| *id).collect();
    let f_tys: Vec<&Type> = fields.iter().map(|(_, ty)| *ty).collect();
    let f_strs: Vec<String> = f_idents.iter().map(|id| id.to_string()).collect();
    quote! {
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::Registry for #ident #ty_gen #static_where {
            fn get(&self, path: &str) -> ::std::option::Option<krui::__private::ui_types::Value> {
                let (head, tail) = match path.trim().split_once(".") {
                    ::std::option::Option::Some((h, t)) => (h, ::std::option::Option::Some(t)),
                    ::std::option::Option::None => (path.trim(), ::std::option::Option::None),
                };
                match head {
                    #(#f_strs => {
                        let val = krui::__private::ui_types::IntoRegistryValue::into_registry_value(
                            ::std::clone::Clone::clone(&self.#f_idents),
                        );
                        if let ::std::option::Option::Some(rest) = tail {
                            if let krui::__private::ui_types::Value::Record(sub) = val { return sub.get(rest); }
                            return ::std::option::Option::None;
                        }
                        ::std::option::Option::Some(val)
                    })*
                    _ => ::std::option::Option::None,
                }
            }
            fn signal(&self, _path: &str) -> ::std::option::Option<krui::__private::ui_types::DynSignal> { ::std::option::Option::None }
            fn call(&self, name: &str, _args: &[krui::__private::ui_types::Value]) -> ::std::result::Result<krui::__private::ui_types::Value, krui::__private::ui_types::CallError> {
                ::std::result::Result::Err(krui::__private::ui_types::CallError::UnknownMethod(name.to_string()))
            }
            fn list_fields(&self) -> ::std::vec::Vec<krui::__private::ui_types::FieldMeta> {
                ::std::vec![#(
                    krui::__private::ui_types::FieldMeta {
                        name: #f_strs.to_string(),
                        role: krui::__private::ui_types::FieldRole::Plain,
                        value_kind: krui::__private::ui_types::infer_value_kind(
                            &krui::__private::ui_types::IntoRegistryValue::into_registry_value(::std::clone::Clone::clone(&self.#f_idents)),
                        ),
                        writable: false,
                    }
                ),*]
            }
        }
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::IntoRegistryValue for #ident #ty_gen #static_where {
            fn into_registry_value(self) -> krui::__private::ui_types::Value {
                krui::__private::ui_types::Value::Record(::std::rc::Rc::new(self))
            }
        }
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::TryFromRegistryValue for #ident #ty_gen #where_clause {
            fn try_from_registry_value(v: &krui::__private::ui_types::Value) -> ::std::option::Option<Self> {
                let krui::__private::ui_types::Value::Record(rec) = v else { return ::std::option::Option::None; };
                ::std::option::Option::Some(Self { #(
                    #f_idents: <#f_tys as krui::__private::ui_types::TryFromRegistryValue>::try_from_registry_value(&rec.get(#f_strs)?)?,
                )* })
            }
        }
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::RegistryFieldExt for #ident #ty_gen #reg_where {
            fn registry_field_get(&self) -> ::std::option::Option<krui::__private::ui_types::Value> {
                ::std::option::Option::Some(krui::__private::ui_types::Value::Record(::std::rc::Rc::new(::std::clone::Clone::clone(self))))
            }
        }
    }
}

fn emit_enum_krui_value(input: &DeriveInput, variants: &[&Variant]) -> TokenStream2 {
    if variants.iter().all(|v| matches!(v.fields, Fields::Unit)) {
        return emit_unit_only_enum_krui_value(input, variants);
    }
    emit_data_enum_krui_value(input, variants)
}

fn emit_unit_only_enum_krui_value(input: &DeriveInput, variants: &[&Variant]) -> TokenStream2 {
    let ident = &input.ident;
    let (impl_gen, ty_gen, where_clause) = preview_bounds_for_generics(&input.generics);
    let reg_where = extend_where_clause(
        &where_clause,
        syn::parse_quote!(Self: ::std::clone::Clone + 'static),
    );
    let v_idents: Vec<&Ident> = variants.iter().map(|v| &v.ident).collect();
    let v_strs: Vec<String> = v_idents.iter().map(|id| id.to_string()).collect();
    quote! {
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::IntoRegistryValue for #ident #ty_gen #where_clause {
            fn into_registry_value(self) -> krui::__private::ui_types::Value {
                let name = match self { #(Self::#v_idents => #v_strs,)* };
                krui::__private::ui_types::Value::Str(name.to_string())
            }
        }
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::TryFromRegistryValue for #ident #ty_gen #where_clause {
            fn try_from_registry_value(v: &krui::__private::ui_types::Value) -> ::std::option::Option<Self> {
                let raw = v.as_str()?.trim();
                let short = raw.rsplit("::").next().unwrap_or(raw);
                match short { #(#v_strs => ::std::option::Option::Some(Self::#v_idents),)* _ => ::std::option::Option::None }
            }
        }
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::RegistryFieldExt for #ident #ty_gen #reg_where {
            fn registry_field_get(&self) -> ::std::option::Option<krui::__private::ui_types::Value> {
                ::std::option::Option::Some(krui::__private::ui_types::IntoRegistryValue::into_registry_value(::std::clone::Clone::clone(self)))
            }
        }
    }
}

fn emit_data_enum_krui_value(input: &DeriveInput, variants: &[&Variant]) -> TokenStream2 {
    let ident = &input.ident;
    let (impl_gen, ty_gen, where_clause) = preview_bounds_for_generics(&input.generics);
    let reg_where = extend_where_clause(
        &where_clause,
        syn::parse_quote!(Self: ::std::clone::Clone + 'static),
    );
    let (into_arms, from_rec_arms, from_str_arms) = build_data_enum_arms(variants);
    quote! {
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::IntoRegistryValue for #ident #ty_gen #where_clause {
            fn into_registry_value(self) -> krui::__private::ui_types::Value {
                match self { #(#into_arms)* }
            }
        }
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::TryFromRegistryValue for #ident #ty_gen #where_clause {
            fn try_from_registry_value(v: &krui::__private::ui_types::Value) -> ::std::option::Option<Self> {
                if let ::std::option::Option::Some(raw) = v.as_str() {
                    let short = raw.trim().rsplit("::").next().unwrap_or(raw.trim());
                    return match short { #(#from_str_arms)* _ => ::std::option::Option::None };
                }
                let krui::__private::ui_types::Value::Record(rec) = v else { return ::std::option::Option::None; };
                let tag_val = rec.get("__variant")?;
                let tag = tag_val.as_str()?.trim();
                match tag { #(#from_rec_arms)* _ => ::std::option::Option::None }
            }
        }
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #impl_gen krui::__private::ui_types::RegistryFieldExt for #ident #ty_gen #reg_where {
            fn registry_field_get(&self) -> ::std::option::Option<krui::__private::ui_types::Value> {
                ::std::option::Option::Some(krui::__private::ui_types::IntoRegistryValue::into_registry_value(::std::clone::Clone::clone(self)))
            }
        }
    }
}

fn build_data_enum_arms(
    variants: &[&Variant],
) -> (Vec<TokenStream2>, Vec<TokenStream2>, Vec<TokenStream2>) {
    let (mut into_arms, mut from_rec_arms, mut from_str_arms) =
        (Vec::new(), Vec::new(), Vec::new());
    for var in variants {
        let (v_id, v_str) = (&var.ident, var.ident.to_string());
        match &var.fields {
            Fields::Unit => {
                into_arms.push(quote! { Self::#v_id => krui::__private::ui_types::Value::Str(#v_str.to_string()), });
                from_str_arms.push(quote! { #v_str => ::std::option::Option::Some(Self::#v_id), });
                from_rec_arms.push(quote! { #v_str => ::std::option::Option::Some(Self::#v_id), });
            }
            Fields::Unnamed(u) => {
                let (into_arm, rec_arm) = build_unnamed_enum_variant_arms(v_id, &v_str, u);
                into_arms.push(into_arm);
                from_rec_arms.push(rec_arm);
            }
            Fields::Named(n) => {
                let (into_arm, rec_arm) = build_named_enum_variant_arms(v_id, &v_str, n);
                into_arms.push(into_arm);
                from_rec_arms.push(rec_arm);
            }
        }
    }
    (into_arms, from_rec_arms, from_str_arms)
}

fn build_unnamed_enum_variant_arms(
    v_id: &Ident,
    v_str: &str,
    u: &syn::FieldsUnnamed,
) -> (TokenStream2, TokenStream2) {
    let binds: Vec<Ident> = (0..u.unnamed.len())
        .map(|i| format_ident!("__f{i}"))
        .collect();
    let keys: Vec<String> = (0..u.unnamed.len()).map(|i| i.to_string()).collect();
    let tys: Vec<&Type> = u.unnamed.iter().map(|f| &f.ty).collect();
    let into_arm = quote! { Self::#v_id(#(#binds),*) => {
        let mut reg = krui::__private::ui_types::ScopeRegistry::new();
        reg.insert_value("__variant", krui::__private::ui_types::Value::Str(#v_str.to_string()));
        #(reg.insert_value(#keys, krui::__private::ui_types::IntoRegistryValue::into_registry_value(#binds));)*
        krui::__private::ui_types::Value::Record(::std::rc::Rc::new(reg))
    } };
    let rec_arm = quote! { #v_str => ::std::option::Option::Some(Self::#v_id(#(
        <#tys as krui::__private::ui_types::TryFromRegistryValue>::try_from_registry_value(&rec.get(#keys)?)?,
    )*)), };
    (into_arm, rec_arm)
}

fn build_named_enum_variant_arms(
    v_id: &Ident,
    v_str: &str,
    n: &syn::FieldsNamed,
) -> (TokenStream2, TokenStream2) {
    let ids: Vec<&Ident> = n.named.iter().filter_map(|f| f.ident.as_ref()).collect();
    let keys: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
    let tys: Vec<&Type> = n.named.iter().map(|f| &f.ty).collect();
    let into_arm = quote! { Self::#v_id { #(#ids),* } => {
        let mut reg = krui::__private::ui_types::ScopeRegistry::new();
        reg.insert_value("__variant", krui::__private::ui_types::Value::Str(#v_str.to_string()));
        #(reg.insert_value(#keys, krui::__private::ui_types::IntoRegistryValue::into_registry_value(#ids));)*
        krui::__private::ui_types::Value::Record(::std::rc::Rc::new(reg))
    } };
    let rec_arm = quote! { #v_str => ::std::option::Option::Some(Self::#v_id { #(
        #ids: <#tys as krui::__private::ui_types::TryFromRegistryValue>::try_from_registry_value(&rec.get(#keys)?)?,
    )* }), };
    (into_arm, rec_arm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_krui_value_merges_single_where_clause_per_impl() {
        let input: DeriveInput = syn::parse_quote!(
            pub struct GenericBox<T> {
                pub item: T,
                pub count: i32,
            }
        );
        let Data::Struct(ds) = &input.data else {
            panic!("expected struct");
        };
        let tokens = emit_struct_krui_value(&input, &ds.fields);
        let parsed: syn::File =
            syn::parse2(tokens).expect("generated generic derive tokens must parse as valid Rust");
        assert_eq!(parsed.items.len(), 4);
    }
}
