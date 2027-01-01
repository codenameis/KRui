//! Struct field role analysis and identifier case conversions for `Widget` and `View`.

use proc_macro2::Span;
use syn::{Data, DeriveInput, Fields, GenericArgument, Ident, PathArguments, Type};

/// Architectural boundary enforced by the derive macro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComponentKind {
    Widget,
    View,
}

/// Role determined solely from a struct field's outermost Rust type name.
pub(crate) enum FieldRole {
    Prop { inner_ty: Type },
    Emit { payload_ty: Type },
    Use { service_ty: Type },
    Job { slot_id: u32 },
    NodeRef,
    StylesheetSlot,
    Local,
}

pub(crate) struct ComponentField {
    pub(crate) ident: Ident,
    pub(crate) role: FieldRole,
}

pub(crate) struct ComponentSpec {
    pub(crate) ident: Ident,
    pub(crate) kind: ComponentKind,
    pub(crate) kebab_tag: String,
    pub(crate) before_reconcile: Option<Ident>,
    pub(crate) fields: Vec<ComponentField>,
}

impl ComponentSpec {
    pub(crate) fn find_field(&self, name: &str) -> Option<&ComponentField> {
        self.fields.iter().find(|f| f.ident == name)
    }

    pub(crate) fn is_job_field(&self, name: &str) -> bool {
        matches!(
            self.find_field(name).map(|f| &f.role),
            Some(FieldRole::Job { .. })
        )
    }
}

pub(crate) fn analyze_struct(
    input: &DeriveInput,
    kind: ComponentKind,
) -> syn::Result<ComponentSpec> {
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new(
            input.ident.span(),
            "`#[derive(Widget)]` and `#[derive(View)]` only support named structs",
        ));
    };
    let Fields::Named(named) = &data.fields else {
        return Err(syn::Error::new(
            input.ident.span(),
            "component structs must use named fields",
        ));
    };

    let mut fields = Vec::with_capacity(named.named.len());
    let mut next_job_slot = 0_u32;

    for field in &named.named {
        let Some(ident) = field.ident.clone() else {
            continue;
        };
        let role = classify_field_type(
            &field.ty,
            kind,
            field
                .ident
                .as_ref()
                .map_or_else(Span::call_site, Ident::span),
            &mut next_job_slot,
        )?;
        fields.push(ComponentField { ident, role });
    }

    let before_reconcile = parse_ui_before_reconcile(&input.attrs)?;
    let kebab_tag = pascal_to_kebab(&input.ident.to_string());
    Ok(ComponentSpec {
        ident: input.ident.clone(),
        kind,
        kebab_tag,
        before_reconcile,
        fields,
    })
}

fn parse_ui_before_reconcile(attrs: &[syn::Attribute]) -> syn::Result<Option<Ident>> {
    let mut hook: Option<Ident> = None;
    for attr in attrs {
        if !attr.path().is_ident("ui") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if !meta.path.is_ident("before_reconcile") {
                return Err(meta.error(
                    "unsupported `#[ui(...)]` option; expected `before_reconcile = \"method\"`",
                ));
            }
            if hook.is_some() {
                return Err(meta.error("duplicate `before_reconcile` in `#[ui(...)]`"));
            }
            let lit: syn::LitStr = meta.value()?.parse()?;
            let method: Ident = syn::parse_str(&lit.value()).map_err(|_| {
                syn::Error::new(
                    lit.span(),
                    "`before_reconcile` value must be a valid Rust method identifier",
                )
            })?;
            hook = Some(method);
            Ok(())
        })?;
    }
    Ok(hook)
}

fn classify_field_type(
    ty: &Type,
    kind: ComponentKind,
    span: Span,
    next_job_slot: &mut u32,
) -> syn::Result<FieldRole> {
    let Type::Path(type_path) = ty else {
        return Ok(FieldRole::Local);
    };
    if type_path.qself.is_some() {
        return Ok(FieldRole::Local);
    }
    let segs: Vec<_> = type_path.path.segments.iter().collect();
    let Some(last) = segs.last() else {
        return Ok(FieldRole::Local);
    };
    let name = last.ident.to_string();
    let is_port_ident = matches!(
        name.as_str(),
        "Prop" | "Emit" | "Use" | "Job" | "NodeRef" | "StylesheetSlot"
    );
    let is_ui_port_path = match segs.as_slice() {
        [_] => true,
        [prefix, _] => {
            prefix.ident == "ui"
                || prefix.ident == "crate"
                || (matches!(name.as_str(), "NodeRef" | "StylesheetSlot") && prefix.ident == "krui")
        }
        _ => {
            if is_port_ident {
                return Err(syn::Error::new(
                    span,
                    format!(
                        "port field `{name}` must use a direct or `ui::`/`crate::` path (max 2 segments)"
                    ),
                ));
            }
            false
        }
    };
    if !is_ui_port_path {
        return Ok(FieldRole::Local);
    }
    match name.as_str() {
        "Prop" => Ok(FieldRole::Prop {
            inner_ty: extract_single_type_arg(last, "Prop", span)?,
        }),
        "Emit" => {
            let payload_ty = extract_single_type_arg(last, "Emit", span)?;
            Ok(FieldRole::Emit { payload_ty })
        }
        "Use" => {
            if kind == ComponentKind::Widget {
                return Err(syn::Error::new(
                    span,
                    "`#[derive(Widget)]` cannot declare `Use<S>` service fields; use `#[derive(View)]` instead",
                ));
            }
            Ok(FieldRole::Use {
                service_ty: extract_single_type_arg(last, "Use", span)?,
            })
        }
        "Job" => {
            if kind == ComponentKind::Widget {
                return Err(syn::Error::new(
                    span,
                    "`#[derive(Widget)]` cannot declare `Job<Self>` fields; use `#[derive(View)]` instead",
                ));
            }
            drop(extract_single_type_arg(last, "Job", span)?);
            let slot_id = *next_job_slot;
            *next_job_slot = next_job_slot.saturating_add(1);
            Ok(FieldRole::Job { slot_id })
        }
        "NodeRef" => {
            if !matches!(last.arguments, PathArguments::None) {
                return Err(syn::Error::new(
                    span,
                    "`NodeRef` does not accept generic type arguments",
                ));
            }
            Ok(FieldRole::NodeRef)
        }
        "StylesheetSlot" => {
            if kind == ComponentKind::Widget {
                return Err(syn::Error::new(
                    span,
                    "`#[derive(Widget)]` cannot declare `StylesheetSlot` fields; use `#[derive(View)]` instead",
                ));
            }
            if let PathArguments::AngleBracketed(args) = &last.arguments
                && args.args.len() != 1
            {
                return Err(syn::Error::new(
                    span,
                    "`StylesheetSlot<D>` expects zero or one generic type argument",
                ));
            }
            Ok(FieldRole::StylesheetSlot)
        }
        _ => Ok(FieldRole::Local),
    }
}

fn extract_single_type_arg(
    segment: &syn::PathSegment,
    wrapper: &str,
    span: Span,
) -> syn::Result<Type> {
    let PathArguments::AngleBracketed(args) = &segment.arguments else {
        return Err(syn::Error::new(
            span,
            format!("`{wrapper}<T>` requires one generic type argument"),
        ));
    };
    if args.args.len() != 1 {
        return Err(syn::Error::new(
            span,
            format!("`{wrapper}<T>` expects exactly one generic type argument"),
        ));
    }
    let Some(GenericArgument::Type(inner)) = args.args.first() else {
        return Err(syn::Error::new(
            span,
            format!("`{wrapper}<T>` argument must be a type"),
        ));
    };
    Ok(inner.clone())
}

pub(crate) fn kebab_to_snake(kebab: &str) -> String {
    kebab.replace('-', "_")
}

pub(crate) fn kebab_to_pascal(kebab: &str) -> String {
    let mut out = String::with_capacity(kebab.len());
    for part in kebab.split('-') {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

pub(crate) fn pascal_to_kebab(pascal: &str) -> String {
    let mut out = String::with_capacity(pascal.len() + 4);
    for (idx, ch) in pascal.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if idx > 0 {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}
