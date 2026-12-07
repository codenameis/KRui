//! Compile-time structural & field-contract validation for Slim `#[state_holder]`.
//!
//! Enforces:
//! - Only named-field `struct` items with empty `#[state_holder]` attribute arguments
//! - Zero legacy attributes (`#[state_holder] impl`, `readonly`, `from = ...`, `#[inject]`, `#[default]`)
//! - At most [`MAX_STATE_HOLDER_PUB_FIELDS`] (6) `pub` binding fields and
//!   [`MAX_STATE_HOLDER_PRIVATE_FIELDS`] (1) private composite `Service` field
//! - Rejection of restricted visibilities (`pub(crate)`, `pub(super)`, etc.)

use syn::{punctuated::Punctuated, Field, Ident, Item, ItemStruct, Token, Type, Visibility};

pub(crate) const MAX_STATE_HOLDER_PUB_FIELDS: usize = 6;
pub(crate) const MAX_STATE_HOLDER_PRIVATE_FIELDS: usize = 1;

pub(crate) struct ValidatedStateField {
    pub(crate) ident: Ident,
    pub(crate) ty: Type,
}

pub(crate) struct ValidatedStateHolder {
    pub(crate) pub_fields: Vec<ValidatedStateField>,
    pub(crate) private_fields: Vec<ValidatedStateField>,
    pub(crate) has_clone_derive: bool,
}

pub(crate) fn validate_state_holder_item(
    attr_tokens: proc_macro2::TokenStream,
    item: Item,
) -> Result<ItemStruct, syn::Error> {
    if !attr_tokens.is_empty() {
        return Err(syn::Error::new_spanned(
            attr_tokens,
            "`#[state_holder]` takes no arguments; legacy `readonly` (use `#[derive(KruiValue)]`) and `from = ...` (construct via `State::new(service)`) are removed",
        ));
    }
    match item {
        Item::Struct(s) => Ok(s),
        Item::Impl(imp) => Err(syn::Error::new_spanned(
            imp,
            "`#[state_holder] impl` is removed; place `&self` methods in a plain `impl` block",
        )),
        other => Err(syn::Error::new_spanned(
            other,
            "`#[state_holder]` can only be applied to a named `struct`",
        )),
    }
}

pub(crate) fn validate_state_holder_fields(
    item_struct: &ItemStruct,
) -> Result<ValidatedStateHolder, syn::Error> {
    let syn::Fields::Named(named) = &item_struct.fields else {
        return Err(syn::Error::new_spanned(
            item_struct,
            "`#[state_holder]` requires a `struct` with named fields (use `#[derive(KruiValue)]` for unit/tuple DTOs)",
        ));
    };
    let mut pub_fields = Vec::new();
    let mut private_fields = Vec::new();
    for field in &named.named {
        check_forbidden_field_attrs(field)?;
        let ident = field.ident.clone().ok_or_else(|| {
            syn::Error::new_spanned(field, "`#[state_holder]` fields must be named")
        })?;
        match &field.vis {
            Visibility::Public(_) => {
                if pub_fields.len() >= MAX_STATE_HOLDER_PUB_FIELDS {
                    return Err(syn::Error::new_spanned(
                        field,
                        "Slim `#[state_holder]` allows at most 6 `pub` binding fields (`KruiBindingField`); split independent sections or move local UI state into pure components",
                    ));
                }
                pub_fields.push(ValidatedStateField {
                    ident,
                    ty: field.ty.clone(),
                });
            }
            Visibility::Inherited => {
                if private_fields.len() >= MAX_STATE_HOLDER_PRIVATE_FIELDS {
                    return Err(syn::Error::new_spanned(
                        field,
                        "Slim `#[state_holder]` allows at most 1 private field (a composite `Service: Clone + Send + Sync + 'static`); combine dependencies behind one `Arc<dyn Service>` trait",
                    ));
                }
                private_fields.push(ValidatedStateField {
                    ident,
                    ty: field.ty.clone(),
                });
            }
            Visibility::Restricted(_) => {
                return Err(syn::Error::new_spanned(
                    &field.vis,
                    "Restricted visibilities (`pub(crate)`, `pub(super)`, etc.) are forbidden on `#[state_holder]`; use `pub` for binding fields or private for the single `Service` field",
                ));
            }
        }
    }
    Ok(ValidatedStateHolder {
        pub_fields,
        private_fields,
        has_clone_derive: struct_derives_trait(&item_struct.attrs, "Clone"),
    })
}

fn check_forbidden_field_attrs(field: &Field) -> Result<(), syn::Error> {
    for attr in &field.attrs {
        if attr.path().is_ident("inject") || attr.path().is_ident("from_app_state") {
            return Err(syn::Error::new_spanned(
                attr,
                "Legacy `#[inject]` / `#[from_app_state]` is removed; pass `Arc<dyn Service>` explicitly into `State::new(service)`",
            ));
        }
        if attr.path().is_ident("default") {
            return Err(syn::Error::new_spanned(
                attr,
                "Legacy `#[default = ...]` is removed; initialize binding fields inside `State::new(service)`",
            ));
        }
        if attr.path().is_ident("state")
            || attr.path().is_ident("computed")
            || attr.path().is_ident("command")
        {
            return Err(syn::Error::new_spanned(
                attr,
                "Legacy field attributes `#[state]` / `#[computed]` / `#[command]` are removed",
            ));
        }
        if attr.path().is_ident("prop") {
            return Err(syn::Error::new_spanned(
                attr,
                "`#[prop]` is only allowed on `#[component]` items, not `#[state_holder]`",
            ));
        }
        if attr.path().is_ident("on_frame") {
            return Err(syn::Error::new_spanned(
                attr,
                "`#[on_frame]` is forbidden on `#[state_holder]`",
            ));
        }
    }
    Ok(())
}

pub(crate) fn struct_derives_trait(attrs: &[syn::Attribute], trait_name: &str) -> bool {
    for attr in attrs {
        if !attr.path().is_ident("derive") {
            continue;
        }
        if let Ok(paths) =
            attr.parse_args_with(Punctuated::<syn::Path, Token![,]>::parse_terminated)
        {
            if paths
                .iter()
                .any(|p| p.segments.last().is_some_and(|s| s.ident == trait_name))
            {
                return true;
            }
        }
    }
    false
}
