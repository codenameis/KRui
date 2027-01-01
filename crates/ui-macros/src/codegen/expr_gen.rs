//! Expression, interpolation, and child-tag discovery helpers for `codegen`.

use crate::htmlx_parse::{BinOp, Expr, TemplateNode, TextPart};
use crate::struct_analyze::{ComponentSpec, FieldRole};
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use std::collections::BTreeSet;

pub(super) fn collect_child_tags(nodes: &[TemplateNode], out: &mut BTreeSet<String>) {
    for node in nodes {
        match node {
            TemplateNode::Element(el) => collect_child_tags(&el.children, out),
            TemplateNode::Component(comp) => {
                out.insert(comp.kebab_tag.clone());
                for (_, slot_nodes) in &comp.slots {
                    collect_child_tags(slot_nodes, out);
                }
            }
            TemplateNode::Slot { .. } => {}
            TemplateNode::If {
                then_children,
                else_children,
                ..
            } => {
                collect_child_tags(then_children, out);
                collect_child_tags(else_children, out);
            }
            TemplateNode::Each { children, .. } => collect_child_tags(children, out),
            TemplateNode::Text(_, _) => {}
        }
    }
}

pub(super) fn emit_expr(expr: &Expr, spec: &ComponentSpec, loop_vars: &[String]) -> TokenStream {
    match expr {
        Expr::Bool(b) => quote! { #b },
        Expr::Int(i) => {
            let lit = proc_macro2::Literal::i64_unsuffixed(*i);
            quote! { #lit }
        }
        Expr::Float(f) => {
            let lit = proc_macro2::Literal::f64_unsuffixed(*f);
            quote! { #lit }
        }
        Expr::Str(s) => quote! { #s },
        Expr::Not(inner) => {
            let inner_ts = emit_expr(inner, spec, loop_vars);
            quote! { !(#inner_ts) }
        }
        Expr::Binary { op, lhs, rhs } => {
            let l = emit_expr(lhs, spec, loop_vars);
            let r = emit_expr(rhs, spec, loop_vars);
            let sym = match op {
                BinOp::Or => quote! { || },
                BinOp::And => quote! { && },
                BinOp::Eq => quote! { == },
                BinOp::Ne => quote! { != },
                BinOp::Lt => quote! { < },
                BinOp::Le => quote! { <= },
                BinOp::Gt => quote! { > },
                BinOp::Ge => quote! { >= },
            };
            quote! { (#l) #sym (#r) }
        }
        Expr::Path(parts) => emit_path_expr(parts, spec, loop_vars),
    }
}

fn emit_path_expr(parts: &[String], spec: &ComponentSpec, loop_vars: &[String]) -> TokenStream {
    let Some((first, rest)) = parts.split_first() else {
        return quote! {};
    };
    let span = spec.ident.span();
    let Ok(first_ident) = super::parse_ident(first, span) else {
        return syn::Error::new(
            span,
            format!("invalid Rust identifier `{first}` in `.htmlx` expression"),
        )
        .to_compile_error();
    };
    let mut rest_idents = Vec::with_capacity(rest.len());
    for seg in rest {
        match super::parse_ident(seg, span) {
            Ok(id) => rest_idents.push(id),
            Err(err) => return err.to_compile_error(),
        }
    }
    if loop_vars.iter().any(|v| v == first) {
        return emit_dotted_raw(quote! { #first_ident }, &rest_idents);
    }
    let Some(field) = spec.find_field(first) else {
        return quote! { self.#first_ident };
    };
    let fid = &field.ident;
    match field.role {
        FieldRole::Job { .. } if rest_idents.is_empty() => quote! { self.#fid.is_running() },
        FieldRole::Prop { .. } => emit_dotted_raw(quote! { (*self.#fid) }, &rest_idents),
        _ => emit_dotted_raw(quote! { self.#fid }, &rest_idents),
    }
}

fn emit_dotted_raw(base: TokenStream, rest: &[syn::Ident]) -> TokenStream {
    if rest.is_empty() {
        base
    } else {
        quote! { #base.#(#rest).* }
    }
}

pub(super) fn emit_expr_display_ref(
    expr: &Expr,
    spec: &ComponentSpec,
    loop_vars: &[String],
) -> TokenStream {
    let inner = emit_expr(expr, spec, loop_vars);
    match expr {
        Expr::Path(parts) => {
            if let Some(first) = parts.first()
                && spec.is_job_field(first)
                && parts.len() == 1
            {
                return inner;
            }
            quote! { &(#inner) }
        }
        _ => inner,
    }
}

pub(super) fn emit_text_format(
    parts: &[TextPart],
    spec: &ComponentSpec,
    loop_vars: &[String],
) -> (TokenStream, bool) {
    if !parts.iter().any(|p| matches!(p, TextPart::Expr(_))) {
        let literal: String = parts
            .iter()
            .filter_map(|p| match p {
                TextPart::Literal(lit) => Some(lit.as_str()),
                TextPart::Expr(_) => None,
            })
            .collect();
        return (quote! { #literal }, false);
    }
    let mut fmt_str = String::new();
    let mut args = Vec::new();
    for p in parts {
        match p {
            TextPart::Literal(lit) => {
                fmt_str.push_str(&lit.replace('{', "{{").replace('}', "}}"));
            }
            TextPart::Expr(expr) => {
                fmt_str.push_str("{}");
                args.push(emit_expr_display_ref(expr, spec, loop_vars));
            }
        }
    }
    (quote! { ::std::format!(#fmt_str, #(#args),*) }, true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EventPayloadKind {
    None,
    StringValue,
    Key,
    Pointer,
    Wheel,
}

pub(super) struct HtmlEventSpec {
    pub(super) event_kind_variant: syn::Ident,
    pub(super) payload_variant: syn::Ident,
    pub(super) payload_kind: EventPayloadKind,
    pub(super) allows_stop: bool,
    pub(super) allows_prevent: bool,
}

pub(super) fn parse_html_event_spec(name: &str, span: Span) -> syn::Result<HtmlEventSpec> {
    let (ek, pv, payload_kind, allows_stop, allows_prevent) = match name {
        "click" => ("Click", "Click", EventPayloadKind::None, true, false),
        "input" => (
            "Input",
            "Input",
            EventPayloadKind::StringValue,
            false,
            false,
        ),
        "change" => (
            "Change",
            "Change",
            EventPayloadKind::StringValue,
            false,
            false,
        ),
        "keydown" => ("KeyDown", "KeyDown", EventPayloadKind::Key, false, false),
        "keyup" => ("KeyUp", "KeyUp", EventPayloadKind::Key, false, false),
        "focus" => ("Focus", "Focus", EventPayloadKind::None, false, false),
        "blur" => ("Blur", "Blur", EventPayloadKind::None, false, false),
        "submit" => ("Submit", "Submit", EventPayloadKind::None, false, false),
        "reset" => ("Reset", "Reset", EventPayloadKind::None, false, false),
        "pointerdown" => (
            "PointerDown",
            "PointerDown",
            EventPayloadKind::Pointer,
            false,
            false,
        ),
        "pointermove" => (
            "PointerMove",
            "PointerMove",
            EventPayloadKind::Pointer,
            false,
            false,
        ),
        "pointerup" => (
            "PointerUp",
            "PointerUp",
            EventPayloadKind::Pointer,
            false,
            false,
        ),
        "pointercancel" => (
            "PointerCancel",
            "PointerCancel",
            EventPayloadKind::Pointer,
            false,
            false,
        ),
        "dblclick" => (
            "DblClick",
            "DblClick",
            EventPayloadKind::Pointer,
            false,
            false,
        ),
        "contextmenu" => (
            "ContextMenu",
            "ContextMenu",
            EventPayloadKind::Pointer,
            false,
            true,
        ),
        "wheel" => ("Wheel", "Wheel", EventPayloadKind::Wheel, false, true),
        _ => {
            return Err(syn::Error::new(
                span,
                format!("unsupported DOM event `@{name}` on standard HTML element"),
            ));
        }
    };
    Ok(HtmlEventSpec {
        event_kind_variant: format_ident!("{ek}"),
        payload_variant: format_ident!("{pv}"),
        payload_kind,
        allows_stop,
        allows_prevent,
    })
}

pub(super) fn emit_attr_or_var_value(
    expr: &Expr,
    spec: &ComponentSpec,
    loop_vars: &[String],
) -> TokenStream {
    let val_ts = emit_expr_display_ref(expr, spec, loop_vars);
    quote! { ::std::format!("{}", #val_ts) }
}

pub(super) fn emit_html_attr_opt(
    expr: &Expr,
    spec: &ComponentSpec,
    loop_vars: &[String],
) -> TokenStream {
    let val_ts = emit_expr(expr, spec, loop_vars);
    quote! { ::ui::__private::IntoHtmlAttr::to_html_attr(&(#val_ts)) }
}
