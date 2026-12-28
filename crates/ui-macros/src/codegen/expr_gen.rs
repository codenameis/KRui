//! Expression, interpolation, and child-tag discovery helpers for `codegen`.

use crate::expr_parse::{BinOp, Expr};
use crate::htmlx_parse::{TemplateNode, TextPart};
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
            }
            TemplateNode::If {
                then_children,
                else_children,
                ..
            } => {
                collect_child_tags(then_children, out);
                collect_child_tags(else_children, out);
            }
            TemplateNode::Each { children, .. } => collect_child_tags(children, out),
            TemplateNode::Text(_) => {}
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
    let rest_idents: Vec<syn::Ident> = rest.iter().map(|s| format_ident!("{s}")).collect();
    if loop_vars.iter().any(|v| v == first) {
        let root_ident = format_ident!("{first}");
        return emit_dotted_raw(quote! { #root_ident }, &rest_idents);
    }
    let Some(field) = spec.find_field(first) else {
        let fid = format_ident!("{first}");
        return quote! { self.#fid };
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

pub(super) struct HtmlEventSpec {
    pub(super) event_kind_variant: syn::Ident,
    pub(super) payload_variant: syn::Ident,
    pub(super) has_string_payload: bool,
    pub(super) allows_stop: bool,
}

pub(super) fn parse_html_event_spec(name: &str, span: Span) -> syn::Result<HtmlEventSpec> {
    let (ek, pv, has_str, allows_stop) = match name {
        "click" => ("Click", "Click", false, true),
        "input" => ("Input", "Input", true, false),
        "change" => ("Change", "Change", true, false),
        "keydown" => ("KeyDown", "KeyDown", true, false),
        "focus" => ("Focus", "Focus", false, false),
        "blur" => ("Blur", "Blur", false, false),
        "submit" => ("Submit", "Submit", false, false),
        "reset" => ("Reset", "Reset", false, false),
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
        has_string_payload: has_str,
        allows_stop,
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
    quote! {
        ::ui::__private::IntoHtmlAttr::to_html_attr(&(#val_ts))
            .map(|__cow| __cow.into_owned())
    }
}
