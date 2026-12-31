//! Strict `.htmlx` parser producing a validated single-HTML5-root AST.

mod reader;
mod rules;

pub(crate) use rules::{
    EventArg, EventBinding, ParsedAttrs, TwoWayBindKind, is_standard_html_tag, is_valid_custom_tag,
    is_valid_slot_name,
};

use crate::expr_parse::{Expr, parse_expr};
use crate::struct_analyze::ComponentSpec;
use proc_macro2::Span;
use reader::{HtmlxReader, RawNode};
use rules::{
    RawAttr, classify_attrs, is_ident, validate_design_attr, validate_element_node_ref,
    validate_element_two_way_binds, validate_tag_name,
};
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub(crate) enum TextPart {
    Literal(String),
    Expr(Expr),
}

#[derive(Clone, Debug)]
pub(crate) struct ElementIr {
    pub(crate) tag: String,
    pub(crate) attrs: ParsedAttrs,
    pub(crate) inline_text: Option<Vec<TextPart>>,
    pub(crate) children: Vec<TemplateNode>,
}

#[derive(Clone, Debug)]
pub(crate) struct ComponentIr {
    pub(crate) kebab_tag: String,
    pub(crate) attrs: ParsedAttrs,
    pub(crate) slots: Vec<(Option<String>, Vec<TemplateNode>)>,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedTemplate {
    pub(crate) root: ElementIr,
    pub(crate) declared_slots: BTreeSet<Option<String>>,
}

#[derive(Clone, Debug)]
pub(crate) enum TemplateNode {
    Element(ElementIr),
    Component(ComponentIr),
    Slot {
        name: Option<String>,
    },
    If {
        cond: Expr,
        then_children: Vec<TemplateNode>,
        else_children: Vec<TemplateNode>,
        has_else: bool,
    },
    Each {
        item_var: String,
        list_expr: Expr,
        key_expr: Expr,
        children: Vec<TemplateNode>,
    },
    Text(Vec<TextPart>),
}

pub(crate) fn parse_htmlx(
    src: &str,
    span: Span,
    spec: &ComponentSpec,
) -> syn::Result<ParsedTemplate> {
    let mut parser = HtmlxReader::new(src, span);
    let raw_nodes = parser.parse_children(None)?;
    let significant: Vec<RawNode> = raw_nodes
        .into_iter()
        .filter(|n| !matches!(n, RawNode::Text(t) if t.trim().is_empty()))
        .collect();
    let [single] = significant.as_slice() else {
        return Err(syn::Error::new(
            span,
            "`.htmlx` must contain exactly one top-level standard HTML5 root element",
        ));
    };
    let RawNode::Element {
        tag,
        attrs,
        children,
    } = single
    else {
        return Err(syn::Error::new(
            span,
            "`.htmlx` top-level root must be a standard HTML5 element, not text",
        ));
    };
    if tag == "slot" || tag.starts_with("slot:") {
        return Err(syn::Error::new(
            span,
            format!("`<{tag}>` cannot be the top-level root element of an `.htmlx` file"),
        ));
    }
    let _is_custom = validate_tag_name(tag, true, span)?;
    let parsed_attrs = classify_attrs(attrs, false, span, spec, &[])?;
    validate_element_two_way_binds(tag, &parsed_attrs, span)?;
    let mut used_refs = BTreeSet::new();
    validate_element_node_ref(&parsed_attrs, false, &mut used_refs, span)?;
    let mut declared_slots = BTreeSet::new();
    let mut ctx = LowerCtx {
        span,
        spec,
        loop_vars: &[],
        declared_slots: &mut declared_slots,
        used_refs: &mut used_refs,
        in_each: false,
    };
    let mut ir_children = lower_children(children, &mut ctx)?;
    let inline_text = try_collapse_text_only(&mut ir_children);
    Ok(ParsedTemplate {
        root: ElementIr {
            tag: tag.clone(),
            attrs: parsed_attrs,
            inline_text,
            children: ir_children,
        },
        declared_slots,
    })
}

fn lower_children(raw: &[RawNode], ctx: &mut LowerCtx<'_>) -> syn::Result<Vec<TemplateNode>> {
    let (span, spec, loop_vars) = (ctx.span, ctx.spec, ctx.loop_vars);
    let mut out = Vec::new();
    let mut i = 0_usize;
    while i < raw.len() {
        match &raw[i] {
            RawNode::Text(text) => {
                if !text.trim().is_empty() {
                    let normalized = normalize_inline_text(
                        text,
                        InlineTextAdj {
                            prev: i > 0,
                            next: i + 1 < raw.len(),
                        },
                    );
                    let parts = parse_interpolation(&normalized, span, spec, loop_vars)?;
                    out.push(TemplateNode::Text(parts));
                }
                i += 1;
            }
            RawNode::Element {
                tag,
                attrs,
                children,
            } if tag == "template" => {
                let (node, next_i) = lower_template_node(raw, i, attrs, children, ctx)?;
                out.push(node);
                i = next_i;
            }
            RawNode::Element {
                tag,
                attrs,
                children,
            } if tag == "slot" => {
                out.push(lower_slot_declaration(
                    attrs,
                    children,
                    span,
                    ctx.declared_slots,
                    ctx.in_each,
                )?);
                i += 1;
            }
            RawNode::Element { tag, .. } if tag.starts_with("slot:") => {
                let sname = &tag["slot:".len()..];
                return Err(syn::Error::new(
                    span,
                    format!(
                        "`<{tag}>` is a slot fill and is only valid as a direct child of a custom component; to declare a named slot use `<slot name=\"{sname}\" />`"
                    ),
                ));
            }
            RawNode::Element {
                tag,
                attrs,
                children,
            } => {
                out.push(lower_element_node(tag, attrs, children, ctx)?);
                i += 1;
            }
        }
    }
    Ok(out)
}

fn lower_slot_declaration(
    attrs: &[RawAttr],
    children: &[RawNode],
    span: Span,
    declared_slots: &mut BTreeSet<Option<String>>,
    in_each: bool,
) -> syn::Result<TemplateNode> {
    if in_each {
        return Err(syn::Error::new(
            span,
            "`<slot>` cannot appear inside `<template each>`",
        ));
    }
    let has_content = children
        .iter()
        .any(|c| !matches!(c, RawNode::Text(t) if t.trim().is_empty()));
    if has_content {
        return Err(syn::Error::new(
            span,
            "slot declaration `<slot />` cannot contain children in this revision",
        ));
    }
    let name = match attrs {
        [] => None,
        [attr] if attr.name == "name" => {
            let val = attr.value.as_deref().ok_or_else(|| {
                syn::Error::new(span, "`<slot name=\"...\" />` requires a non-empty name")
            })?;
            if !is_valid_slot_name(val) {
                return Err(syn::Error::new(
                    span,
                    format!(
                        "invalid slot name `{val}`; use lowercase kebab-case and avoid reserved name `default`"
                    ),
                ));
            }
            Some(val.to_string())
        }
        [attr] if attr.name == ":name" => {
            return Err(syn::Error::new(
                span,
                "dynamic `:name` is unsupported on `<slot>`; use a static `name=\"...\"`",
            ));
        }
        _ => {
            return Err(syn::Error::new(
                span,
                "`<slot />` accepts only an optional static `name=\"...\"` attribute",
            ));
        }
    };
    if !declared_slots.insert(name.clone()) {
        let label = name.as_deref().unwrap_or("default");
        return Err(syn::Error::new(
            span,
            format!("duplicate slot declaration `{label}` in component template"),
        ));
    }
    Ok(TemplateNode::Slot { name })
}

struct LowerCtx<'a> {
    span: Span,
    spec: &'a ComponentSpec,
    loop_vars: &'a [String],
    declared_slots: &'a mut BTreeSet<Option<String>>,
    used_refs: &'a mut BTreeSet<String>,
    in_each: bool,
}

fn lower_template_node(
    raw: &[RawNode],
    idx: usize,
    attrs: &[RawAttr],
    children: &[RawNode],
    ctx: &mut LowerCtx<'_>,
) -> syn::Result<(TemplateNode, usize)> {
    let (span, spec, loop_vars) = (ctx.span, ctx.spec, ctx.loop_vars);
    if has_attr(attrs, "else") || has_attr(attrs, "else-if") {
        return Err(syn::Error::new(
            span,
            "`<template else>` / `<template else-if>` must immediately follow `<template if=\"...\">`",
        ));
    }
    if let Some(cond_raw) = attr_val(attrs, "if") {
        validate_template_attrs(attrs, "if", &["if"], false, span)?;
        let cond = parse_expr(cond_raw, span, spec, loop_vars)?;
        let then_children = lower_children(children, ctx)?;
        let (else_children, has_else, next_idx) = parse_if_tail(raw, idx + 1, ctx)?;
        return Ok((
            TemplateNode::If {
                cond,
                then_children,
                else_children,
                has_else,
            },
            next_idx,
        ));
    }
    if let Some(each_raw) = attr_val(attrs, "each") {
        validate_template_attrs(attrs, "each", &["each", "key"], true, span)?;
        let key_raw = attr_val(attrs, "key").ok_or_else(|| {
            syn::Error::new(
                span,
                "`<template each=\"...\">` requires a `key=\"...\"` attribute for retained identity",
            )
        })?;
        let (item_var, list_src) = parse_each_header(each_raw, span)?;
        let list_expr = parse_expr(list_src, span, spec, loop_vars)?;
        let mut inner_vars = loop_vars.to_vec();
        inner_vars.push(item_var.clone());
        let key_expr = parse_expr(key_raw, span, spec, &inner_vars)?;
        let mut inner_ctx = LowerCtx {
            span,
            spec,
            loop_vars: &inner_vars,
            declared_slots: ctx.declared_slots,
            used_refs: ctx.used_refs,
            in_each: true,
        };
        let body = lower_children(children, &mut inner_ctx)?;
        return Ok((
            TemplateNode::Each {
                item_var,
                list_expr,
                key_expr,
                children: body,
            },
            idx + 1,
        ));
    }
    Err(syn::Error::new(
        span,
        "`<template>` requires `if=\"...\"`, `else`, or `each=\"...\" key=\"...\"`",
    ))
}

fn lower_element_node(
    tag: &str,
    attrs: &[RawAttr],
    children: &[RawNode],
    ctx: &mut LowerCtx<'_>,
) -> syn::Result<TemplateNode> {
    let is_custom = validate_tag_name(tag, false, ctx.span)?;
    let parsed_attrs = classify_attrs(attrs, is_custom, ctx.span, ctx.spec, ctx.loop_vars)?;
    if is_custom {
        let canonical =
            crate::struct_analyze::pascal_to_kebab(&crate::struct_analyze::kebab_to_pascal(tag));
        if canonical != tag {
            return Err(syn::Error::new(
                ctx.span,
                format!(
                    "custom component tag `<{tag}>` is not canonical kebab-case for its Rust type; use `<{canonical}>`"
                ),
            ));
        }
        let slots = lower_component_slots(tag, children, ctx)?;
        return Ok(TemplateNode::Component(ComponentIr {
            kebab_tag: tag.to_string(),
            attrs: parsed_attrs,
            slots,
        }));
    }
    validate_element_two_way_binds(tag, &parsed_attrs, ctx.span)?;
    validate_element_node_ref(&parsed_attrs, ctx.in_each, ctx.used_refs, ctx.span)?;
    let mut el_children = lower_children(children, ctx)?;
    let inline_text = try_collapse_text_only(&mut el_children);
    Ok(TemplateNode::Element(ElementIr {
        tag: tag.to_string(),
        attrs: parsed_attrs,
        inline_text,
        children: el_children,
    }))
}

fn lower_component_slots(
    comp_tag: &str,
    children: &[RawNode],
    ctx: &mut LowerCtx<'_>,
) -> syn::Result<Vec<(Option<String>, Vec<TemplateNode>)>> {
    let mut slots: Vec<(Option<String>, Vec<TemplateNode>)> = Vec::new();
    let mut seen_named = BTreeSet::new();
    let mut default_raw: Vec<&RawNode> = Vec::new();
    for child in children {
        if matches!(child, RawNode::Text(t) if t.trim().is_empty()) {
            continue;
        }
        if let RawNode::Element {
            tag,
            attrs,
            children: fill_children,
        } = child
            && let Some(slot_name) = tag.strip_prefix("slot:")
        {
            if !is_valid_slot_name(slot_name) {
                return Err(syn::Error::new(
                    ctx.span,
                    format!(
                        "invalid slot fill `<{tag}>` on `<{comp_tag}>`; use lowercase kebab-case and avoid reserved name `default`"
                    ),
                ));
            }
            if !attrs.is_empty() {
                return Err(syn::Error::new(
                    ctx.span,
                    format!("slot fill `<{tag}>` does not accept attributes"),
                ));
            }
            if !seen_named.insert(slot_name.to_string()) {
                return Err(syn::Error::new(
                    ctx.span,
                    format!("duplicate `<{tag}>` fill on `<{comp_tag}>`"),
                ));
            }
            let has_non_ws = fill_children
                .iter()
                .any(|c| !matches!(c, RawNode::Text(t) if t.trim().is_empty()));
            if !has_non_ws {
                return Err(syn::Error::new(
                    ctx.span,
                    format!("slot fill `<{tag}>` inside `<{comp_tag}>` cannot be empty"),
                ));
            }
            let lowered = lower_children(fill_children, ctx)?;
            slots.push((Some(slot_name.to_string()), lowered));
            continue;
        }
        default_raw.push(child);
    }
    if !default_raw.is_empty() {
        let owned_default: Vec<RawNode> = default_raw.into_iter().cloned().collect();
        let lowered = lower_children(&owned_default, ctx)?;
        slots.push((None, lowered));
    }
    Ok(slots)
}

fn try_collapse_text_only(children: &mut Vec<TemplateNode>) -> Option<Vec<TextPart>> {
    if children.is_empty() || !children.iter().all(|c| matches!(c, TemplateNode::Text(_))) {
        return None;
    }
    let mut combined = Vec::new();
    for node in children.drain(..) {
        if let TemplateNode::Text(parts) = node {
            combined.extend(parts);
        }
    }
    Some(combined)
}

fn parse_each_header(raw: &str, span: Span) -> syn::Result<(String, &str)> {
    let trimmed = raw.trim();
    let Some((lhs, rhs)) = trimmed.split_once(" in ") else {
        return Err(syn::Error::new(
            span,
            format!("invalid `each` syntax `{raw}`; expected `item in items`"),
        ));
    };
    let var = lhs.trim();
    if !is_ident(var) {
        return Err(syn::Error::new(
            span,
            format!("invalid loop variable `{var}` in `each=\"{raw}\"`"),
        ));
    }
    Ok((var.to_string(), rhs.trim()))
}

fn parse_interpolation(
    text: &str,
    span: Span,
    spec: &ComponentSpec,
    loop_vars: &[String],
) -> syn::Result<Vec<TextPart>> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find("{{") {
        if open > 0 {
            parts.push(TextPart::Literal(reader::decode_html_entities(
                &rest[..open],
            )));
        }
        let after_open = &rest[open + 2..];
        let Some(close) = reader::find_interp_close(after_open) else {
            return Err(syn::Error::new(
                span,
                "unclosed `{{` interpolation in `.htmlx`",
            ));
        };
        parts.push(TextPart::Expr(parse_expr(
            &after_open[..close],
            span,
            spec,
            loop_vars,
        )?));
        rest = &after_open[close + 2..];
    }
    if !rest.is_empty() {
        parts.push(TextPart::Literal(reader::decode_html_entities(rest)));
    }
    Ok(parts)
}

fn has_attr(attrs: &[RawAttr], name: &str) -> bool {
    attrs.iter().any(|a| a.name == name)
}

fn attr_val<'a>(attrs: &'a [RawAttr], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|a| a.name == name)
        .and_then(|a| a.value.as_deref())
}

fn validate_template_attrs(
    attrs: &[RawAttr],
    mode: &str,
    allowed: &[&str],
    allow_design: bool,
    span: Span,
) -> syn::Result<()> {
    for attr in attrs {
        if allow_design && attr.name.starts_with("d:") {
            validate_design_attr(&attr.name, attr.value.as_deref(), true, span)?;
            continue;
        }
        if !allowed.contains(&attr.name.as_str()) {
            return Err(syn::Error::new(
                span,
                format!(
                    "unsupported attribute `{}` on `<template {mode}>`",
                    attr.name
                ),
            ));
        }
    }
    Ok(())
}

fn parse_if_tail(
    raw: &[RawNode],
    start: usize,
    ctx: &mut LowerCtx<'_>,
) -> syn::Result<(Vec<TemplateNode>, bool, usize)> {
    let (span, spec, loop_vars) = (ctx.span, ctx.spec, ctx.loop_vars);
    match next_significant_template(raw, start) {
        Some((ei, ea, ec)) if attr_val(ea, "else-if").is_some() => {
            validate_template_attrs(ea, "else-if", &["else-if"], false, span)?;
            let elif_raw = attr_val(ea, "else-if").unwrap_or_default();
            let elif_cond = parse_expr(elif_raw, span, spec, loop_vars)?;
            let elif_then = lower_children(ec, ctx)?;
            let (elif_else, elif_has_else, next_idx) = parse_if_tail(raw, ei + 1, ctx)?;
            Ok((
                vec![TemplateNode::If {
                    cond: elif_cond,
                    then_children: elif_then,
                    else_children: elif_else,
                    has_else: elif_has_else,
                }],
                true,
                next_idx,
            ))
        }
        Some((ei, ea, ec)) if has_attr(ea, "else") => {
            validate_template_attrs(ea, "else", &["else"], false, span)?;
            Ok((lower_children(ec, ctx)?, true, ei + 1))
        }
        _ => Ok((Vec::new(), false, start)),
    }
}

#[derive(Clone, Copy)]
struct InlineTextAdj {
    prev: bool,
    next: bool,
}

fn normalize_inline_text(raw: &str, adj: InlineTextAdj) -> String {
    let lead = adj.prev && raw.starts_with(char::is_whitespace);
    let trail = adj.next && raw.ends_with(char::is_whitespace);
    let core = raw.trim();
    let mut out = String::with_capacity(core.len() + usize::from(lead) + usize::from(trail));
    if lead {
        out.push(' ');
    }
    out.push_str(core);
    if trail {
        out.push(' ');
    }
    out
}

fn next_significant_template(
    raw: &[RawNode],
    start: usize,
) -> Option<(usize, &[RawAttr], &[RawNode])> {
    for (idx, node) in raw.iter().enumerate().skip(start) {
        match node {
            RawNode::Text(t) if t.trim().is_empty() => continue,
            RawNode::Element {
                tag,
                attrs,
                children,
            } if tag == "template" => return Some((idx, attrs, children)),
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_spec() -> ComponentSpec {
        ComponentSpec {
            ident: syn::parse_str("Host").expect("ident"),
            kebab_tag: "host".to_string(),
            kind: crate::struct_analyze::ComponentKind::Widget,
            before_reconcile: None,
            fields: Vec::new(),
        }
    }

    #[test]
    fn rejects_non_canonical_custom_component_tag_with_guidance() {
        let spec = empty_spec();
        let mut declared = BTreeSet::new();
        let mut used_refs = BTreeSet::new();
        let mut ctx = LowerCtx {
            span: Span::call_site(),
            spec: &spec,
            loop_vars: &[],
            declared_slots: &mut declared,
            used_refs: &mut used_refs,
            in_each: false,
        };
        let err = lower_element_node("chart-3d-card", &[], &[], &mut ctx)
            .expect_err("non-canonical tag must be rejected");
        let msg = err.to_string();
        assert!(
            msg.contains("<chart3d-card>"),
            "expected canonical suggestion in error: {msg}"
        );
    }

    #[test]
    fn decodes_html_entities_only_after_interpolation_split() {
        let spec = empty_spec();
        let parts = parse_interpolation(
            "&#123;&#123;x&#125;&#125; &amp; ok",
            Span::call_site(),
            &spec,
            &[],
        )
        .expect("escaped braces must remain literal text");
        assert_eq!(parts.len(), 1);
        match &parts[0] {
            TextPart::Literal(s) => assert_eq!(s, "{{x}} & ok"),
            TextPart::Expr(_) => panic!("entity-escaped braces must never compile as Expr"),
        }
    }

    #[test]
    fn rejects_mixed_and_unknown_template_attributes() {
        let spec = empty_spec();
        for bad in [
            r#"<div><template if="true" each="x in xs" key="x.id"><span></span></template></div>"#,
            r#"<div><template if="true" bogus="1"><span></span></template></div>"#,
            r#"<div><template if="true"><span></span></template><template else bogus="1"><span></span></template></div>"#,
        ] {
            assert!(
                parse_htmlx(bad, Span::call_site(), &spec).is_err(),
                "expected syn::Error for {bad}"
            );
        }
    }

    #[test]
    fn interpolation_tracks_quoted_braces_escapes_and_custom_tag_validity() {
        let spec = empty_spec();
        let loop_vars = vec!["sep".to_string()];
        let parts = parse_interpolation("{{ sep == '}}' }}!", Span::call_site(), &spec, &loop_vars)
            .expect("quoted closing braces must stay inside interpolation");
        assert_eq!(parts.len(), 2);
        assert!(matches!(&parts[1], TextPart::Literal(s) if s == "!"));
        let end = reader::find_interp_close(" sep == '}}' }}!");
        assert_eq!(end, Some(" sep == '}}' ".len()));

        let lit = crate::expr_parse::parse_expr("'a\\nb\\tc'", Span::call_site(), &spec, &[])
            .expect("valid escape sequences");
        match lit {
            crate::expr_parse::Expr::Str(s) => assert_eq!(s, "a\nb\tc"),
            other => panic!("expected Expr::Str, got {other:?}"),
        }
        assert!(!is_valid_custom_tag("bad_-name"));
        assert!(is_valid_custom_tag("good-name"));
    }
}
