//! Slim `#[state_holder]` attribute macro enforcing 4-layer presenter isolation.
//!
//! Only named-field `struct` items with empty attribute args are accepted:
//! - Automatically derives `Clone` when not already present
//! - Injects `!Send + !Sync` marker when `pub` binding fields are empty
//! - Statically checks every `pub` field (max 6) implements `KruiBindingField`
//! - Statically checks the optional single private field implements `Clone + Send + Sync + 'static`
//! - Emits `preview` `Registry` + service-free `preview_registry()` skipping the private `Service`

use crate::registry_codegen::emit_struct_registry_impl;
use crate::state_holder_validate::{
    validate_state_holder_fields, validate_state_holder_item, ValidatedStateHolder,
};
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{parse_macro_input, Ident, Item, ItemStruct, Type};

pub(crate) fn expand_state_holder(attr: TokenStream, item: TokenStream) -> TokenStream {
    let attr_tokens: TokenStream2 = attr.into();
    let parsed_item = parse_macro_input!(item as Item);
    let item_struct = match validate_state_holder_item(attr_tokens, parsed_item) {
        Ok(s) => s,
        Err(e) => return e.to_compile_error().into(),
    };
    match expand_slim_state_holder(item_struct) {
        Ok(ts) => ts.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

fn expand_slim_state_holder(mut item_struct: ItemStruct) -> Result<TokenStream2, syn::Error> {
    let validated = validate_state_holder_fields(&item_struct)?;
    if validated.pub_fields.is_empty() {
        inject_empty_holder_marker(&mut item_struct)?;
    }

    let struct_name = &item_struct.ident;
    let clone_derive = if validated.has_clone_derive {
        quote! {}
    } else {
        quote! { #[derive(::core::clone::Clone)] }
    };
    let assertions = emit_field_contract_assertions(&item_struct, &validated);
    let empty_default = emit_empty_default_impl(&item_struct, &validated);
    let callable_impl = emit_template_callable_impl(&item_struct);
    let registry_tokens = emit_preview_impls(&item_struct, &validated);
    let (impl_generics, ty_generics, where_clause) = item_struct.generics.split_for_impl();

    Ok(quote! {
        #clone_derive
        #item_struct

        impl #impl_generics krui::__private::ui_types::AllowFromAppState for #struct_name #ty_generics #where_clause {}
        #empty_default
        #callable_impl
        #assertions
        #registry_tokens
    })
}

fn emit_empty_default_impl(
    item_struct: &ItemStruct,
    validated: &ValidatedStateHolder,
) -> TokenStream2 {
    if !validated.pub_fields.is_empty()
        || !validated.private_fields.is_empty()
        || crate::state_holder_validate::struct_derives_trait(&item_struct.attrs, "Default")
    {
        return quote! {};
    }
    let struct_name = &item_struct.ident;
    let (impl_generics, ty_generics, where_clause) = item_struct.generics.split_for_impl();
    quote! {
        impl #impl_generics ::core::default::Default for #struct_name #ty_generics #where_clause {
            fn default() -> Self {
                Self {
                    __krui_not_send_sync: ::core::marker::PhantomData,
                }
            }
        }
    }
}

fn inject_empty_holder_marker(item_struct: &mut ItemStruct) -> Result<(), syn::Error> {
    let syn::Fields::Named(named) = &mut item_struct.fields else {
        return Err(syn::Error::new_spanned(
            item_struct,
            "`#[state_holder]` requires named fields",
        ));
    };
    let marker: syn::Field = syn::parse_quote! {
        #[doc(hidden)]
        __krui_not_send_sync: ::core::marker::PhantomData<*const ()>
    };
    named.named.push(marker);
    Ok(())
}

fn emit_template_callable_impl(item_struct: &ItemStruct) -> TokenStream2 {
    let struct_name = &item_struct.ident;
    let (impl_generics, ty_generics, where_clause) = item_struct.generics.split_for_impl();
    let callable_anchor = if item_struct.generics.params.is_empty() {
        quote! {
            const _: fn(&#struct_name) -> &#struct_name = <#struct_name>::__krui_template_callable;
        }
    } else {
        quote! {}
    };
    quote! {
        impl #impl_generics #struct_name #ty_generics #where_clause {
            #[doc(hidden)]
            #[inline]
            pub fn __krui_template_callable(&self) -> &Self {
                self
            }
        }
        #callable_anchor
    }
}

fn emit_field_contract_assertions(
    item_struct: &ItemStruct,
    validated: &ValidatedStateHolder,
) -> TokenStream2 {
    let struct_name = &item_struct.ident;
    let (impl_generics, ty_generics, where_clause) = item_struct.generics.split_for_impl();
    let pub_tys: Vec<&Type> = validated.pub_fields.iter().map(|f| &f.ty).collect();
    let priv_tys: Vec<&Type> = validated.private_fields.iter().map(|f| &f.ty).collect();
    let anchor = if item_struct.generics.params.is_empty() {
        quote! { const _: fn() = <#struct_name>::__krui_assert_field_contracts; }
    } else {
        quote! {}
    };
    quote! {
        impl #impl_generics #struct_name #ty_generics #where_clause {
            #[doc(hidden)]
            fn __krui_assert_field_contracts() {
                fn __assert_binding<T: krui::__private::ui_types::KruiBindingField>() {}
                fn __assert_service<
                    T: ::core::clone::Clone + ::core::marker::Send + ::core::marker::Sync + 'static,
                >() {}
                #(__assert_binding::<#pub_tys>();)*
                #(__assert_service::<#priv_tys>();)*
            }
        }
        #anchor
    }
}

fn emit_preview_impls(item_struct: &ItemStruct, validated: &ValidatedStateHolder) -> TokenStream2 {
    if !cfg!(feature = "preview") || !item_struct.generics.params.is_empty() {
        return quote! {};
    }
    let struct_name = &item_struct.ident;
    let pub_specs: Vec<(&Ident, bool)> = validated
        .pub_fields
        .iter()
        .map(|f| (&f.ident, false))
        .collect();
    let registry_tokens = emit_struct_registry_impl(struct_name, &pub_specs, false);
    let pub_tys: Vec<&Type> = validated.pub_fields.iter().map(|f| &f.ty).collect();
    let pub_names: Vec<String> = validated
        .pub_fields
        .iter()
        .map(|f| f.ident.to_string())
        .collect();

    quote! {
        #registry_tokens

        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        impl #struct_name {
            /// Constructs a service-free standalone preview [`Registry`](krui::__private::ui_types::Registry)
            /// from `pub` binding fields only (`PreviewDefault`), skipping any private `Service` field.
            pub fn preview_registry() -> krui::__private::ui_types::PreviewHolderRegistry {
                use krui::__private::ui_types::PreviewFieldSlotFallback as _;
                struct __KruiPreviewProbeMarker;
                let _ = krui::__private::ui_types::PreviewFieldProbe::<__KruiPreviewProbeMarker>(
                    ::core::marker::PhantomData,
                )
                .build_preview_slot("__marker");
                let __slots: ::std::vec::Vec<krui::__private::ui_types::PreviewFieldSlot> = ::std::vec![
                    #(
                        krui::__private::ui_types::PreviewFieldProbe::<#pub_tys>(
                            ::core::marker::PhantomData,
                        )
                        .build_preview_slot(#pub_names)
                    ),*
                ];
                krui::__private::ui_types::PreviewHolderRegistry::new(
                    __slots,
                    ::std::vec::Vec::new(),
                )
                .with_noop_fallback(true)
            }
        }
    }
}
