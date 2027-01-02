//! Zero-dependency `.htmlx` template parser shared by `ui-macros` and `krui-preview`.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

mod attr_safety;
mod expr_parse;
mod reader;
mod rules;
mod span;

pub use attr_safety::{
    DesignAttrs, DomEventPayloadKind, DomEventSpec, design_attr_names, find_dom_event,
    is_standard_html_tag, legacy_layout_attrs, standard_dom_events, standard_html_tags,
};
pub use expr_parse::{BinOp, Expr, FieldValidator};
pub use rules::{EventArg, EventBinding, ParsedAttrs, is_valid_custom_tag, is_valid_slot_name};
pub use span::{HtmlxError, LineIndex, SourceSpan};

use attr_safety::{DesignTarget, apply_design_attr, is_ident};
use expr_parse::parse_expr;
use reader::{
    HtmlxReader, RawAttr, RawAttrValue, RawNode, decode_html_entities, find_single_brace_close,
};
use rules::{AttrCtx, classify_attrs, validate_element_node_ref, validate_tag_name};
use std::collections::BTreeSet;

/// One segment of inline text or `{expr}` interpolation.
#[derive(Clone, Debug, PartialEq)]
pub enum TextPart {
    Literal(String),
    Expr(Expr),
}

/// Validated standard HTML5 element node in the lowered `.htmlx` AST.
#[derive(Clone, Debug, PartialEq)]
pub struct ElementIr {
    pub tag: String,
    pub attrs: ParsedAttrs,
    pub inline_text: Option<Vec<TextPart>>,
    pub children: Vec<TemplateNode>,
    pub span: SourceSpan,
}

type SlotFills = Vec<(Option<String>, Vec<TemplateNode>)>;

/// Validated custom kebab-case component invocation node.
#[derive(Clone, Debug, PartialEq)]
pub struct ComponentIr {
    pub kebab_tag: String,
    pub attrs: ParsedAttrs,
    pub slots: SlotFills,
    pub span: SourceSpan,
}

/// Complete lowered `.htmlx` template with single-root invariant verified.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedTemplate {
    pub root: ElementIr,
    pub declared_slots: BTreeSet<Option<String>>,
}

/// Lowered `.htmlx` template node.
#[derive(Clone, Debug, PartialEq)]
pub enum TemplateNode {
    Element(ElementIr),
    Component(ComponentIr),
    Slot {
        name: Option<String>,
        span: SourceSpan,
    },
    If {
        cond: Expr,
        then_children: Vec<TemplateNode>,
        else_children: Vec<TemplateNode>,
        has_else: bool,
        design_if: Option<bool>,
        span: SourceSpan,
    },
    Each {
        item_var: String,
        list_expr: Expr,
        key_expr: Expr,
        children: Vec<TemplateNode>,
        design_count: Option<u32>,
        span: SourceSpan,
    },
    Text(Vec<TextPart>, SourceSpan),
}

/// Parses and validates an `.htmlx` template without requiring Rust struct field metadata.
pub fn parse_htmlx_standalone(src: &str) -> Result<ParsedTemplate, HtmlxError> {
    parse_htmlx_inner(src, None)
}

/// Parses and validates an `.htmlx` template against a host [`FieldValidator`].
pub fn parse_htmlx_with_validator(
    src: &str,
    validator: &dyn FieldValidator,
) -> Result<ParsedTemplate, HtmlxError> {
    parse_htmlx_inner(src, Some(validator))
}

/// Converts `kebab-case` tags to `snake_case` file/module names.
#[must_use]
pub fn kebab_to_snake(kebab: &str) -> String {
    kebab.replace('-', "_")
}

/// Converts `kebab-case` tags to `PascalCase` Rust struct identifiers.
#[must_use]
pub fn kebab_to_pascal(kebab: &str) -> String {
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

/// Converts `PascalCase` Rust struct identifiers to canonical `kebab-case` component tags.
#[must_use]
pub fn pascal_to_kebab(pascal: &str) -> String {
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

struct LowerCtx<'a> {
    validator: Option<&'a dyn FieldValidator>,
    loop_vars: &'a [String],
    declared_slots: &'a mut BTreeSet<Option<String>>,
    used_refs: &'a mut BTreeSet<String>,
    in_each: bool,
}

fn parse_htmlx_inner(
    src: &str,
    validator: Option<&dyn FieldValidator>,
) -> Result<ParsedTemplate, HtmlxError> {
    let lines = LineIndex::new(src);
    let mut parser = HtmlxReader::new(src, &lines);
    let raw_nodes = parser.parse_children(None)?;
    let significant: Vec<RawNode> = raw_nodes
        .into_iter()
        .filter(|n| !matches!(n, RawNode::Text { value, .. } if value.trim().is_empty()))
        .collect();
    let [single] = significant.as_slice() else {
        let span = significant.first().map_or_else(
            || {
                let end = src.chars().next().map_or(0, char::len_utf8);
                lines.span(0, end)
            },
            |n| match n {
                RawNode::Element { span, .. } | RawNode::Text { span, .. } => *span,
            },
        );
        return Err(HtmlxError::new(
            span,
            "`.htmlx` must contain exactly one top-level standard HTML5 root element",
        ));
    };
    let RawNode::Element {
        tag,
        attrs,
        children,
        span,
    } = single
    else {
        let span = match single {
            RawNode::Text { span, .. } | RawNode::Element { span, .. } => *span,
        };
        return Err(HtmlxError::new(
            span,
            "`.htmlx` top-level root must be a standard HTML5 element, not text",
        ));
    };
    if tag == "slot" || tag.starts_with("slot:") {
        return Err(HtmlxError::new(
            *span,
            format!("`<{tag}>` cannot be the top-level root element of an `.htmlx` file"),
        ));
    }
    let _is_custom = validate_tag_name(tag, true, *span)?;
    let attr_ctx = AttrCtx {
        is_custom: false,
        loop_vars: &[],
        validator,
    };
    let parsed_attrs = classify_attrs(attrs, &attr_ctx)?;
    let mut used_refs = BTreeSet::new();
    validate_element_node_ref(&parsed_attrs, false, &mut used_refs, *span)?;
    let mut declared_slots = BTreeSet::new();
    let mut ctx = LowerCtx {
        validator,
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
            span: *span,
        },
        declared_slots,
    })
}

fn lower_children(
    raw: &[RawNode],
    ctx: &mut LowerCtx<'_>,
) -> Result<Vec<TemplateNode>, HtmlxError> {
    let mut out = Vec::new();
    let mut i = 0_usize;
    while let Some(node) = raw.get(i) {
        match node {
            RawNode::Text { value, span } => {
                if !value.trim().is_empty() {
                    let normalized = normalize_inline_text(
                        value,
                        InlineTextAdj {
                            prev: i > 0,
                            next: i + 1 < raw.len(),
                        },
                    );
                    let parts =
                        parse_interpolation(&normalized, *span, ctx.loop_vars, ctx.validator)?;
                    out.push(TemplateNode::Text(parts, *span));
                }
                i += 1;
            }
            RawNode::Element {
                tag,
                attrs,
                children,
                span,
            } if tag == "template" => {
                let (lowered, next_i) = lower_template_node(raw, i, attrs, children, *span, ctx)?;
                out.push(lowered);
                i = next_i;
            }
            RawNode::Element {
                tag,
                attrs,
                children,
                span,
            } if tag == "slot" => {
                out.push(lower_slot_declaration(
                    attrs,
                    children,
                    *span,
                    ctx.declared_slots,
                    ctx.in_each,
                )?);
                i += 1;
            }
            RawNode::Element { tag, span, .. } if tag.starts_with("slot:") => {
                let sname = tag.get("slot:".len()..).unwrap_or("");
                return Err(HtmlxError::new(
                    *span,
                    format!(
                        "`<{tag}>` is a slot fill and is only valid as a direct child of a custom component; to declare a named slot use `<slot name=\"{sname}\" />`"
                    ),
                ));
            }
            RawNode::Element {
                tag,
                attrs,
                children,
                span,
            } => {
                out.push(lower_element_node(tag, attrs, children, *span, ctx)?);
                i += 1;
            }
        }
    }
    Ok(out)
}

fn lower_slot_declaration(
    attrs: &[RawAttr],
    children: &[RawNode],
    span: SourceSpan,
    declared_slots: &mut BTreeSet<Option<String>>,
    in_each: bool,
) -> Result<TemplateNode, HtmlxError> {
    if in_each {
        return Err(HtmlxError::new(
            span,
            "`<slot>` cannot appear inside `<template each>`",
        ));
    }
    let has_content = children
        .iter()
        .any(|c| !matches!(c, RawNode::Text { value, .. } if value.trim().is_empty()));
    if has_content {
        return Err(HtmlxError::new(
            span,
            "slot declaration `<slot />` cannot contain children in this revision",
        ));
    }
    let name = match attrs {
        [] => None,
        [attr] if attr.name == "name" => {
            let Some(RawAttrValue::Quoted(val)) = attr.value.as_ref() else {
                return Err(HtmlxError::new(
                    span,
                    "`<slot name=\"...\" />` requires a non-empty static quoted name",
                ));
            };
            if !is_valid_slot_name(val) {
                return Err(HtmlxError::new(
                    span,
                    format!(
                        "invalid slot name `{val}`; use lowercase kebab-case and avoid reserved name `default`"
                    ),
                ));
            }
            Some(val.clone())
        }
        [attr] if attr.name == ":name" => {
            return Err(HtmlxError::new(
                span,
                "dynamic `:name` is unsupported on `<slot>`; use a static `name=\"...\"`",
            ));
        }
        _ => {
            return Err(HtmlxError::new(
                span,
                "`<slot />` accepts only an optional static `name=\"...\"` attribute",
            ));
        }
    };
    if !declared_slots.insert(name.clone()) {
        let label = name.as_deref().unwrap_or("default");
        return Err(HtmlxError::new(
            span,
            format!("duplicate slot declaration `{label}` in component template"),
        ));
    }
    Ok(TemplateNode::Slot { name, span })
}

fn lower_template_node(
    raw: &[RawNode],
    idx: usize,
    attrs: &[RawAttr],
    children: &[RawNode],
    span: SourceSpan,
    ctx: &mut LowerCtx<'_>,
) -> Result<(TemplateNode, usize), HtmlxError> {
    if has_attr(attrs, "else") || has_attr(attrs, "else-if") {
        return Err(HtmlxError::new(
            span,
            "`<template else>` / `<template else-if>` must immediately follow `<template if={...}>`",
        ));
    }
    if has_attr(attrs, "if") {
        let design = validate_template_attrs(attrs, "if", &["if"], DesignTarget::IfTemplate)?;
        let cond_raw = attr_braced_val(attrs, "if").ok_or_else(|| {
            HtmlxError::new(span, "`<template if={...}>` requires a braced expression")
        })?;
        let cond = parse_expr(cond_raw, span, ctx.loop_vars, ctx.validator)?;
        let then_children = lower_children(children, ctx)?;
        let (else_children, has_else, next_idx) = parse_if_tail(raw, idx + 1, ctx)?;
        return Ok((
            TemplateNode::If {
                cond,
                then_children,
                else_children,
                has_else,
                design_if: design.if_override,
                span,
            },
            next_idx,
        ));
    }
    if has_attr(attrs, "each") {
        let design =
            validate_template_attrs(attrs, "each", &["each", "key"], DesignTarget::EachTemplate)?;
        let each_raw = attr_braced_val(attrs, "each").ok_or_else(|| {
            HtmlxError::new(
                span,
                "`<template each={item in items} key={item.id}>` requires a braced `each` header",
            )
        })?;
        let key_raw = attr_braced_val(attrs, "key").ok_or_else(|| {
            HtmlxError::new(
                span,
                "`<template each={...}>` requires a braced `key={...}` attribute for retained identity",
            )
        })?;
        let (item_var, list_src) = parse_each_header(each_raw, span)?;
        let list_expr = parse_expr(list_src, span, ctx.loop_vars, ctx.validator)?;
        let mut inner_vars = ctx.loop_vars.to_vec();
        inner_vars.push(item_var.clone());
        let key_expr = parse_expr(key_raw, span, &inner_vars, ctx.validator)?;
        let mut inner_ctx = LowerCtx {
            validator: ctx.validator,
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
                design_count: design.repeat_count,
                span,
            },
            idx + 1,
        ));
    }
    Err(HtmlxError::new(
        span,
        "`<template>` requires `if={...}`, `else`, or `each={...} key={...}`",
    ))
}

fn lower_element_node(
    tag: &str,
    attrs: &[RawAttr],
    children: &[RawNode],
    span: SourceSpan,
    ctx: &mut LowerCtx<'_>,
) -> Result<TemplateNode, HtmlxError> {
    let is_custom = validate_tag_name(tag, false, span)?;
    let attr_ctx = AttrCtx {
        is_custom,
        loop_vars: ctx.loop_vars,
        validator: ctx.validator,
    };
    let parsed_attrs = classify_attrs(attrs, &attr_ctx)?;
    if is_custom {
        let canonical = pascal_to_kebab(&kebab_to_pascal(tag));
        if canonical != tag {
            return Err(HtmlxError::new(
                span,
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
            span,
        }));
    }
    validate_element_node_ref(&parsed_attrs, ctx.in_each, ctx.used_refs, span)?;
    let mut el_children = lower_children(children, ctx)?;
    let inline_text = try_collapse_text_only(&mut el_children);
    Ok(TemplateNode::Element(ElementIr {
        tag: tag.to_string(),
        attrs: parsed_attrs,
        inline_text,
        children: el_children,
        span,
    }))
}

fn lower_component_slots(
    comp_tag: &str,
    children: &[RawNode],
    ctx: &mut LowerCtx<'_>,
) -> Result<SlotFills, HtmlxError> {
    let mut slots: Vec<(Option<String>, Vec<TemplateNode>)> = Vec::new();
    let mut seen_named = BTreeSet::new();
    let mut default_raw: Vec<RawNode> = Vec::new();
    for child in children {
        if matches!(child, RawNode::Text { value, .. } if value.trim().is_empty()) {
            continue;
        }
        if let RawNode::Element {
            tag,
            attrs,
            children: fill_children,
            span: fill_span,
        } = child
            && let Some(slot_name) = tag.strip_prefix("slot:")
        {
            if !is_valid_slot_name(slot_name) {
                return Err(HtmlxError::new(
                    *fill_span,
                    format!(
                        "invalid slot fill `<{tag}>` on `<{comp_tag}>`; use lowercase kebab-case and avoid reserved name `default`"
                    ),
                ));
            }
            if !attrs.is_empty() {
                return Err(HtmlxError::new(
                    *fill_span,
                    format!("slot fill `<{tag}>` does not accept attributes"),
                ));
            }
            if !seen_named.insert(slot_name.to_string()) {
                return Err(HtmlxError::new(
                    *fill_span,
                    format!("duplicate `<{tag}>` fill on `<{comp_tag}>`"),
                ));
            }
            let has_non_ws = fill_children
                .iter()
                .any(|c| !matches!(c, RawNode::Text { value, .. } if value.trim().is_empty()));
            if !has_non_ws {
                return Err(HtmlxError::new(
                    *fill_span,
                    format!("slot fill `<{tag}>` inside `<{comp_tag}>` cannot be empty"),
                ));
            }
            slots.push((
                Some(slot_name.to_string()),
                lower_children(fill_children, ctx)?,
            ));
            continue;
        }
        default_raw.push(child.clone());
    }
    if !default_raw.is_empty() {
        slots.push((None, lower_children(&default_raw, ctx)?));
    }
    Ok(slots)
}

fn try_collapse_text_only(children: &mut Vec<TemplateNode>) -> Option<Vec<TextPart>> {
    if children.is_empty() || !children.iter().all(|c| matches!(c, TemplateNode::Text(..))) {
        return None;
    }
    let mut combined = Vec::new();
    for node in children.drain(..) {
        if let TemplateNode::Text(parts, _) = node {
            combined.extend(parts);
        }
    }
    Some(combined)
}

fn parse_each_header(raw: &str, span: SourceSpan) -> Result<(String, &str), HtmlxError> {
    let trimmed = raw.trim();
    let Some((lhs, rhs)) = trimmed.split_once(" in ") else {
        return Err(HtmlxError::new(
            span,
            format!("invalid `each` syntax `{raw}`; expected `item in items`"),
        ));
    };
    let var = lhs.trim();
    if !is_ident(var) {
        return Err(HtmlxError::new(
            span,
            format!("invalid loop variable `{var}` in `each=\"{raw}\"`"),
        ));
    }
    Ok((var.to_string(), rhs.trim()))
}

fn parse_interpolation(
    text: &str,
    span: SourceSpan,
    loop_vars: &[String],
    validator: Option<&dyn FieldValidator>,
) -> Result<Vec<TextPart>, HtmlxError> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let prefix = rest.get(..open).unwrap_or("");
        if prefix.contains('}') {
            return Err(HtmlxError::new(
                span,
                "unexpected `}` in `.htmlx` text; use `&rbrace;` for a literal brace",
            ));
        }
        if !prefix.is_empty() {
            parts.push(TextPart::Literal(decode_html_entities(prefix)));
        }
        let after_open = rest.get(open + 1..).unwrap_or("");
        if after_open.starts_with('{') {
            return Err(HtmlxError::new(
                span,
                "double braces `{{ ... }}` are replaced; use single braces `{expr}`",
            ));
        }
        let Some(close) = find_single_brace_close(after_open) else {
            return Err(HtmlxError::new(
                span,
                "unclosed `{` interpolation in `.htmlx`",
            ));
        };
        parts.push(TextPart::Expr(parse_expr(
            after_open.get(..close).unwrap_or(""),
            span,
            loop_vars,
            validator,
        )?));
        rest = after_open.get(close + 1..).unwrap_or("");
    }
    if rest.contains('}') {
        return Err(HtmlxError::new(
            span,
            "unexpected `}` in `.htmlx` text; use `&rbrace;` for a literal brace",
        ));
    }
    if !rest.is_empty() {
        parts.push(TextPart::Literal(decode_html_entities(rest)));
    }
    Ok(parts)
}

fn has_attr(attrs: &[RawAttr], name: &str) -> bool {
    attrs.iter().any(|a| a.name == name)
}

fn attr_braced_val<'a>(attrs: &'a [RawAttr], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|a| a.name == name)
        .and_then(|a| a.value.as_ref())
        .and_then(RawAttrValue::as_braced)
}

fn validate_template_attrs(
    attrs: &[RawAttr],
    mode: &str,
    allowed: &[&str],
    design_target: DesignTarget,
) -> Result<DesignAttrs, HtmlxError> {
    let mut design = DesignAttrs::default();
    for attr in attrs {
        if attr.name.starts_with("d:") {
            let val = match attr.value.as_ref() {
                Some(RawAttrValue::Quoted(s)) => Some(s.as_str()),
                Some(RawAttrValue::Braced(_)) => {
                    return Err(HtmlxError::new(
                        attr.span,
                        format!(
                            "design-time attribute `{}` requires a quoted value (`\"...\"`)",
                            attr.name
                        ),
                    ));
                }
                None => None,
            };
            apply_design_attr(&mut design, &attr.name, val, design_target, attr.span)?;
            continue;
        }
        if !allowed.contains(&attr.name.as_str()) {
            return Err(HtmlxError::new(
                attr.span,
                format!(
                    "unsupported attribute `{}` on `<template {mode}>`",
                    attr.name
                ),
            ));
        }
    }
    Ok(design)
}

fn parse_if_tail(
    raw: &[RawNode],
    start: usize,
    ctx: &mut LowerCtx<'_>,
) -> Result<(Vec<TemplateNode>, bool, usize), HtmlxError> {
    match next_significant_template(raw, start) {
        Some((ei, ea, ec, espan)) if has_attr(ea, "else-if") => {
            let design =
                validate_template_attrs(ea, "else-if", &["else-if"], DesignTarget::IfTemplate)?;
            let elif_raw = attr_braced_val(ea, "else-if").ok_or_else(|| {
                HtmlxError::new(
                    espan,
                    "`<template else-if={...}>` requires a braced expression",
                )
            })?;
            let elif_cond = parse_expr(elif_raw, espan, ctx.loop_vars, ctx.validator)?;
            let elif_then = lower_children(ec, ctx)?;
            let (elif_else, elif_has_else, next_idx) = parse_if_tail(raw, ei + 1, ctx)?;
            Ok((
                vec![TemplateNode::If {
                    cond: elif_cond,
                    then_children: elif_then,
                    else_children: elif_else,
                    has_else: elif_has_else,
                    design_if: design.if_override,
                    span: espan,
                }],
                true,
                next_idx,
            ))
        }
        Some((ei, ea, ec, _espan)) if has_attr(ea, "else") => {
            drop(validate_template_attrs(
                ea,
                "else",
                &["else"],
                DesignTarget::None,
            )?);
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
) -> Option<(usize, &[RawAttr], &[RawNode], SourceSpan)> {
    for (idx, node) in raw.iter().enumerate().skip(start) {
        match node {
            RawNode::Text { value, .. } if value.trim().is_empty() => continue,
            RawNode::Element {
                tag,
                attrs,
                children,
                span,
            } if tag == "template" => return Some((idx, attrs, children, *span)),
            _ => return None,
        }
    }
    None
}
