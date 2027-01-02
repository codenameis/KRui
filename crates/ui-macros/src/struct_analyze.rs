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
    pub(crate) is_string_ty: bool,
    pub(crate) is_bool_ty: bool,
    pub(crate) default_expr: Option<syn::Expr>,
    pub(crate) two_way_emit: Option<Ident>,
}

pub(crate) struct ComponentSpec {
    pub(crate) ident: Ident,
    pub(crate) kind: ComponentKind,
    pub(crate) kebab_tag: String,
    pub(crate) on_init: Option<Ident>,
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
        let fspan = ident.span();
        let role = classify_field_type(&field.ty, kind, fspan, &mut next_job_slot)?;
        let (default_expr, two_way_emit) = parse_field_ui_attrs(&field.attrs, &role)?;
        let is_string_ty = match &role {
            FieldRole::Prop { inner_ty } => is_owned_string_type(inner_ty),
            FieldRole::Local => is_owned_string_type(&field.ty),
            _ => false,
        };
        let is_bool_ty = match &role {
            FieldRole::Prop { inner_ty } => is_bool_type(inner_ty),
            FieldRole::Local => is_bool_type(&field.ty),
            _ => false,
        };
        fields.push(ComponentField {
            ident,
            role,
            is_string_ty,
            is_bool_ty,
            default_expr,
            two_way_emit,
        });
    }

    for field in &fields {
        if let Some(emit_ident) = &field.two_way_emit {
            let emit_field = fields
                .iter()
                .find(|cand| cand.ident == *emit_ident)
                .and_then(|cand| match &cand.role {
                    FieldRole::Emit { payload_ty } => Some(payload_ty),
                    _ => None,
                });
            let Some(payload_ty) = emit_field else {
                return Err(syn::Error::new(
                    emit_ident.span(),
                    format!(
                        "`#[ui(two_way = \"{emit_ident}\")]` requires an `Emit<T>` field named `{emit_ident}` on `{}`",
                        input.ident
                    ),
                ));
            };
            if let FieldRole::Prop { inner_ty } = &field.role {
                let prop_toks = quote::quote!(#inner_ty).to_string();
                let emit_toks = quote::quote!(#payload_ty).to_string();
                if prop_toks != emit_toks {
                    return Err(syn::Error::new(
                        emit_ident.span(),
                        format!(
                            "`#[ui(two_way = \"{emit_ident}\")]` type mismatch: `Prop<{prop_toks}>` does not match `Emit<{emit_toks}>`"
                        ),
                    ));
                }
            }
        }
    }

    let (on_init, before_reconcile) = parse_ui_struct_hooks(&input.attrs)?;
    let kebab_tag = pascal_to_kebab(&input.ident.to_string());
    Ok(ComponentSpec {
        ident: input.ident.clone(),
        kind,
        kebab_tag,
        on_init,
        before_reconcile,
        fields,
    })
}

fn parse_ui_struct_hooks(attrs: &[syn::Attribute]) -> syn::Result<(Option<Ident>, Option<Ident>)> {
    let mut on_init: Option<Ident> = None;
    let mut before_reconcile: Option<Ident> = None;
    for attr in attrs {
        if !attr.path().is_ident("ui") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            let (slot, key_name) = if meta.path.is_ident("on_init") {
                (&mut on_init, "on_init")
            } else if meta.path.is_ident("before_reconcile") {
                (&mut before_reconcile, "before_reconcile")
            } else {
                return Err(meta.error(
                    "unsupported `#[ui(...)]` option; expected `on_init = \"method\"` or `before_reconcile = \"method\"`",
                ));
            };
            if slot.is_some() {
                return Err(meta.error(format!("duplicate `{key_name}` in `#[ui(...)]`")));
            }
            let lit: syn::LitStr = meta.value()?.parse()?;
            let method: Ident = syn::parse_str(&lit.value()).map_err(|_| {
                syn::Error::new(
                    lit.span(),
                    format!("`{key_name}` value must be a valid Rust method identifier"),
                )
            })?;
            *slot = Some(method);
            Ok(())
        })?;
    }
    Ok((on_init, before_reconcile))
}

fn parse_field_ui_attrs(
    attrs: &[syn::Attribute],
    role: &FieldRole,
) -> syn::Result<(Option<syn::Expr>, Option<Ident>)> {
    let mut default_expr: Option<syn::Expr> = None;
    let mut two_way_emit: Option<Ident> = None;
    for attr in attrs {
        if !attr.path().is_ident("ui") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("default") {
                if !matches!(role, FieldRole::Local | FieldRole::Prop { .. }) {
                    return Err(meta.error(
                        "`#[ui(default = ...)]` is only allowed on local fields and `Prop<T>`",
                    ));
                }
                if default_expr.is_some() {
                    return Err(meta.error("duplicate `default` in `#[ui(...)]`"));
                }
                let expr: syn::Expr = meta.value()?.parse()?;
                default_expr = Some(expr);
                return Ok(());
            }
            if meta.path.is_ident("two_way") {
                if !matches!(role, FieldRole::Prop { .. }) {
                    return Err(meta.error("`#[ui(two_way = \"...\")]` is only allowed on `Prop<T>`"));
                }
                if two_way_emit.is_some() {
                    return Err(meta.error("duplicate `two_way` in `#[ui(...)]`"));
                }
                let lit: syn::LitStr = meta.value()?.parse()?;
                let emit_ident: Ident = syn::parse_str(&lit.value()).map_err(|_| {
                    syn::Error::new(
                        lit.span(),
                        "`two_way` value must be a valid `Emit<T>` field identifier",
                    )
                })?;
                two_way_emit = Some(emit_ident);
                return Ok(());
            }
            Err(meta.error(
                "unsupported field `#[ui(...)]` option; expected `default = <expr>` or `two_way = \"emit_field\"`",
            ))
        })?;
    }
    Ok((default_expr, two_way_emit))
}

fn is_owned_string_type(ty: &Type) -> bool {
    let Type::Path(tp) = ty else {
        return false;
    };
    if tp.qself.is_some() {
        return false;
    }
    let Some(last) = tp.path.segments.last() else {
        return false;
    };
    last.ident == "String" && matches!(last.arguments, PathArguments::None)
}

fn is_bool_type(ty: &Type) -> bool {
    let Type::Path(tp) = ty else {
        return false;
    };
    if tp.qself.is_some() {
        return false;
    }
    let Some(last) = tp.path.segments.last() else {
        return false;
    };
    last.ident == "bool" && matches!(last.arguments, PathArguments::None)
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
