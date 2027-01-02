//! Tag, attribute, directive, two-way binding, and event classification rules for `.htmlx`.

use crate::attr_safety::{
    DesignAttrs, DesignTarget, FORBIDDEN_STYLE_TAGS, FORBIDDEN_WRAPPER_TAGS, apply_design_attr,
    is_forbidden_raw_attr, is_ident, is_legacy_layout_attr, is_standard_html_tag,
    is_unsafe_url_attr,
};
use crate::expr_parse::{Expr, FieldValidator, parse_expr};
use crate::reader::{RawAttr, RawAttrValue};
use crate::span::{HtmlxError, SourceSpan};
use std::collections::BTreeSet;

/// Argument mode passed to an `@event` handler method.
#[derive(Clone, Debug, PartialEq)]
pub enum EventArg {
    Auto,
    Expr(Expr),
}

/// Parsed `@event[.stop][.prevent]={handler[(arg_expr)]}` binding.
#[derive(Clone, Debug, PartialEq)]
pub struct EventBinding {
    pub kebab_name: String,
    pub stop_propagation: bool,
    pub prevent_default: bool,
    pub handler: String,
    pub arg: EventArg,
}

/// Classified attributes on an HTML element or custom component tag.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedAttrs {
    pub static_classes: Vec<String>,
    pub static_attrs: Vec<(String, String)>,
    pub bound_attrs: Vec<(String, Expr)>,
    pub class_toggles: Vec<(String, Expr)>,
    pub css_vars: Vec<(String, Expr)>,
    pub events: Vec<EventBinding>,
    pub node_ref: Option<String>,
    pub design: DesignAttrs,
}

impl ParsedAttrs {
    fn empty() -> Self {
        Self {
            static_classes: Vec::new(),
            static_attrs: Vec::new(),
            bound_attrs: Vec::new(),
            class_toggles: Vec::new(),
            css_vars: Vec::new(),
            events: Vec::new(),
            node_ref: None,
            design: DesignAttrs::default(),
        }
    }
}

pub(super) struct AttrCtx<'a> {
    pub(super) is_custom: bool,
    pub(super) loop_vars: &'a [String],
    pub(super) validator: Option<&'a dyn FieldValidator>,
}

/// Returns `true` when `name` is a valid lowercase kebab-case slot name (not `default`).
#[must_use]
pub fn is_valid_slot_name(name: &str) -> bool {
    !name.is_empty()
        && name != "default"
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && !name.ends_with('-')
        && !name.contains("--")
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Returns `true` when `tag` is a valid custom kebab-case component element name.
#[must_use]
pub fn is_valid_custom_tag(tag: &str) -> bool {
    tag.contains('-')
        && tag.starts_with(|c: char| c.is_ascii_lowercase())
        && !tag.ends_with('-')
        && tag
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(super) fn validate_tag_name(
    tag: &str,
    is_root: bool,
    span: SourceSpan,
) -> Result<bool, HtmlxError> {
    if FORBIDDEN_STYLE_TAGS.contains(&tag) {
        return Err(HtmlxError::new(
            span,
            format!("`<{tag}>` tags are forbidden inside `.htmlx` templates"),
        ));
    }
    if FORBIDDEN_WRAPPER_TAGS.contains(&tag) {
        return Err(HtmlxError::new(
            span,
            format!("fake wrapper tag `<{tag}>` is forbidden; use a single standard HTML5 root"),
        ));
    }
    if tag == "template" {
        if is_root {
            return Err(HtmlxError::new(
                span,
                "`<template>` cannot be the top-level root element of an `.htmlx` file",
            ));
        }
        return Ok(false);
    }
    if is_standard_html_tag(tag) {
        return Ok(false);
    }
    if is_valid_custom_tag(tag) {
        if is_root {
            return Err(HtmlxError::new(
                span,
                format!("`.htmlx` root must be a standard HTML5 element, not `<{tag}>`"),
            ));
        }
        return Ok(true);
    }
    Err(HtmlxError::new(
        span,
        format!("unknown or invalid tag `<{tag}>` in `.htmlx`"),
    ))
}

pub(super) fn classify_attrs(
    raw_attrs: &[RawAttr],
    ctx: &AttrCtx<'_>,
) -> Result<ParsedAttrs, HtmlxError> {
    let mut parsed = ParsedAttrs::empty();
    for attr in raw_attrs {
        let name = attr.name.as_str();
        let name_low = name.to_ascii_lowercase();
        let attr_span = attr.span;
        if name_low == "slot" || name_low == ":slot" {
            return Err(HtmlxError::new(
                attr_span,
                "use `<slot:NAME>...</slot:NAME>` directly inside the custom component instead of `slot=\"...\"`",
            ));
        }
        if name_low == ":ref" {
            return Err(HtmlxError::new(
                attr_span,
                "dynamic `:ref` is unsupported; use `ref={field_name}`",
            ));
        }
        if name_low == "ref" {
            let r = parse_node_ref_attr(attr.value.as_ref(), ctx, attr_span)?;
            if parsed.node_ref.replace(r).is_some() {
                return Err(HtmlxError::new(
                    attr_span,
                    "duplicate `ref` attribute on the same element",
                ));
            }
            continue;
        }
        if name_low.starts_with("bind:") {
            return Err(HtmlxError::new(
                attr_span,
                "legacy `bind:*` is removed; write `value={field}` or `checked={field}` directly",
            ));
        }
        if name.starts_with("d:") {
            let val = match attr.value.as_ref() {
                Some(RawAttrValue::Quoted(s)) => Some(s.as_str()),
                Some(RawAttrValue::Braced(_)) => {
                    return Err(HtmlxError::new(
                        attr_span,
                        format!(
                            "design-time attribute `{name}` requires a quoted value (`\"...\"`)"
                        ),
                    ));
                }
                None => None,
            };
            apply_design_attr(
                &mut parsed.design,
                name,
                val,
                DesignTarget::Element,
                attr_span,
            )?;
            continue;
        }
        if name.starts_with(':') {
            return Err(HtmlxError::new(
                attr_span,
                format!(
                    "leading `:` binding prefix is removed on `{name}`; use `prop={{expr}}`, `class.name={{expr}}`, or `style.--var={{expr}}`"
                ),
            ));
        }
        if is_forbidden_raw_attr(name) {
            return Err(HtmlxError::new(
                attr_span,
                format!(
                    "unsafe HTML attribute `{name}` is forbidden in `.htmlx`; use `@event={{handler}}` bindings instead"
                ),
            ));
        }
        if let Some(ev_raw) = name.strip_prefix('@') {
            parsed.events.push(parse_checked_event_attr(
                name,
                ev_raw,
                attr.value.as_ref(),
                ctx,
                attr_span,
            )?);
            continue;
        }
        if name_low.starts_with("class.") {
            parse_class_toggle_attr(name, attr.value.as_ref(), ctx, attr_span, &mut parsed)?;
            continue;
        }
        if name_low.starts_with("style.") {
            parse_css_var_attr(name, attr.value.as_ref(), ctx, attr_span, &mut parsed)?;
            continue;
        }
        if name_low == "style" {
            return Err(HtmlxError::new(
                attr_span,
                "arbitrary `style` attribute is forbidden in `.htmlx`; move styling to `<name>.css` or use `style.--var={expr}`",
            ));
        }
        if !ctx.is_custom && is_legacy_layout_attr(&name_low) {
            return Err(HtmlxError::new(
                attr_span,
                format!(
                    "inline/legacy layout attribute `{name}` is forbidden in `.htmlx`; move styling to `<name>.css`"
                ),
            ));
        }
        classify_value_attr(
            name,
            &name_low,
            attr.value.as_ref(),
            ctx,
            attr_span,
            &mut parsed,
        )?;
    }
    Ok(parsed)
}

fn classify_value_attr(
    name: &str,
    name_low: &str,
    raw_val: Option<&RawAttrValue>,
    ctx: &AttrCtx<'_>,
    span: SourceSpan,
    parsed: &mut ParsedAttrs,
) -> Result<(), HtmlxError> {
    if ctx.is_custom {
        if !is_valid_kebab_ident(name) {
            return Err(HtmlxError::new(
                span,
                format!("invalid custom component prop name `{name}`"),
            ));
        }
        if name_low != "class"
            && (parsed.static_attrs.iter().any(|(k, _)| k == name)
                || parsed.bound_attrs.iter().any(|(k, _)| k == name))
        {
            return Err(HtmlxError::new(
                span,
                format!("duplicate prop `{name}` on custom component tag"),
            ));
        }
        return match raw_val {
            Some(RawAttrValue::Quoted(val)) => {
                parsed.static_attrs.push((name.to_string(), val.clone()));
                Ok(())
            }
            Some(RawAttrValue::Braced(src)) => {
                let expr = parse_expr(src, span, ctx.loop_vars, ctx.validator)?;
                parsed.bound_attrs.push((name.to_string(), expr));
                Ok(())
            }
            None => Err(HtmlxError::new(
                span,
                format!(
                    "custom component prop `{name}` requires a value (`{name}=\"...\"` or `{name}={{expr}}`)"
                ),
            )),
        };
    }
    match raw_val {
        Some(RawAttrValue::Braced(src)) => {
            let expr = parse_expr(src, span, ctx.loop_vars, ctx.validator)?;
            if let Expr::Str(ref lit) = expr
                && is_unsafe_url_attr(name_low, lit)
            {
                return Err(HtmlxError::new(
                    span,
                    format!("unsafe URL literal in `{name}` binding"),
                ));
            }
            parsed.bound_attrs.push((name_low.to_string(), expr));
        }
        Some(RawAttrValue::Quoted(val)) => {
            if is_unsafe_url_attr(name, val) {
                return Err(HtmlxError::new(
                    span,
                    format!("unsafe URL scheme in attribute `{name}` is forbidden in `.htmlx`"),
                ));
            }
            if name_low == "class" {
                for cls in val.split_whitespace() {
                    parsed.static_classes.push(cls.to_string());
                }
            } else {
                parsed.static_attrs.push((name.to_string(), val.clone()));
            }
        }
        None => {
            parsed.static_attrs.push((name.to_string(), String::new()));
        }
    }
    Ok(())
}

fn parse_node_ref_attr(
    raw_val: Option<&RawAttrValue>,
    ctx: &AttrCtx<'_>,
    span: SourceSpan,
) -> Result<String, HtmlxError> {
    if ctx.is_custom {
        return Err(HtmlxError::new(
            span,
            "`ref` is unsupported on custom component tags to preserve encapsulation",
        ));
    }
    let Some(RawAttrValue::Braced(inner)) = raw_val else {
        return Err(HtmlxError::new(
            span,
            "`ref={field_name}` requires a braced `NodeRef` field identifier",
        ));
    };
    let name = inner.trim();
    if name.is_empty() || !is_ident(name) {
        return Err(HtmlxError::new(
            span,
            "`ref={field_name}` requires a valid `NodeRef` field identifier",
        ));
    }
    if let Some(v) = ctx.validator {
        v.validate_node_ref(name)
            .map_err(|msg| HtmlxError::new(span, msg))?;
    }
    Ok(name.to_string())
}

pub(super) fn validate_element_node_ref(
    attrs: &ParsedAttrs,
    in_each: bool,
    used_refs: &mut BTreeSet<String>,
    span: SourceSpan,
) -> Result<(), HtmlxError> {
    let Some(name) = attrs.node_ref.as_deref() else {
        return Ok(());
    };
    if in_each {
        return Err(HtmlxError::new(
            span,
            format!("`ref={{{name}}}` cannot appear inside `<template each>`"),
        ));
    }
    if !used_refs.insert(name.to_string()) {
        return Err(HtmlxError::new(
            span,
            format!("duplicate `ref={{{name}}}` in the same component template"),
        ));
    }
    Ok(())
}

fn parse_class_toggle_attr(
    name: &str,
    raw_val: Option<&RawAttrValue>,
    ctx: &AttrCtx<'_>,
    span: SourceSpan,
    parsed: &mut ParsedAttrs,
) -> Result<(), HtmlxError> {
    let cls = name.get("class.".len()..).unwrap_or("");
    if cls.is_empty() {
        return Err(HtmlxError::new(
            span,
            "empty class name in `class.<name>={expr}` binding",
        ));
    }
    let Some(RawAttrValue::Braced(src)) = raw_val else {
        return Err(HtmlxError::new(
            span,
            format!("`{name}` requires a braced condition (`{name}={{expr}}`)"),
        ));
    };
    let expr = parse_expr(src, span, ctx.loop_vars, ctx.validator)?;
    parsed.class_toggles.push((cls.to_string(), expr));
    Ok(())
}

fn parse_css_var_attr(
    name: &str,
    raw_val: Option<&RawAttrValue>,
    ctx: &AttrCtx<'_>,
    span: SourceSpan,
    parsed: &mut ParsedAttrs,
) -> Result<(), HtmlxError> {
    if ctx.is_custom {
        return Err(HtmlxError::new(
            span,
            "`style.--*` bindings are unsupported on custom component tags; pass a prop or style via CSS",
        ));
    }
    let style_prop = name.get("style.".len()..).unwrap_or("");
    if !style_prop.starts_with("--") || style_prop.len() <= 2 {
        return Err(HtmlxError::new(
            span,
            format!(
                "`style.{style_prop}` is forbidden; only CSS custom properties (`style.--name={{expr}}`) may be bound"
            ),
        ));
    }
    let Some(RawAttrValue::Braced(src)) = raw_val else {
        return Err(HtmlxError::new(
            span,
            format!("`{name}` requires a braced expression (`{name}={{expr}}`)"),
        ));
    };
    let expr = parse_expr(src, span, ctx.loop_vars, ctx.validator)?;
    parsed.css_vars.push((style_prop.to_string(), expr));
    Ok(())
}

fn is_valid_kebab_ident(name: &str) -> bool {
    !name.is_empty()
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn parse_checked_event_attr(
    name: &str,
    ev_raw: &str,
    raw_val: Option<&RawAttrValue>,
    ctx: &AttrCtx<'_>,
    span: SourceSpan,
) -> Result<EventBinding, HtmlxError> {
    let Some(RawAttrValue::Braced(val)) = raw_val else {
        return Err(HtmlxError::new(
            span,
            format!("event attribute `{name}` requires a braced handler (`{name}={{handler}}`)"),
        ));
    };
    let ev = parse_event_binding(ev_raw, val, ctx, span)?;
    if ctx.is_custom && (ev.stop_propagation || ev.prevent_default) {
        return Err(HtmlxError::new(
            span,
            "`.stop` / `.prevent` modifiers are unsupported on custom component emits",
        ));
    }
    if ctx.is_custom && !is_valid_kebab_ident(&ev.kebab_name) {
        return Err(HtmlxError::new(
            span,
            format!("invalid custom component event name `@{}`", ev.kebab_name),
        ));
    }
    Ok(ev)
}

fn parse_event_binding(
    ev_raw: &str,
    handler_raw: &str,
    ctx: &AttrCtx<'_>,
    span: SourceSpan,
) -> Result<EventBinding, HtmlxError> {
    let mut parts = ev_raw.split('.');
    let kebab_name = parts.next().unwrap_or_default();
    if kebab_name.is_empty() {
        return Err(HtmlxError::new(span, "empty event name after `@`"));
    }
    let mut stop_propagation = false;
    let mut prevent_default = false;
    for modifier in parts {
        match modifier {
            "stop" if !stop_propagation => stop_propagation = true,
            "prevent" if !prevent_default => prevent_default = true,
            "stop" | "prevent" => {
                return Err(HtmlxError::new(
                    span,
                    format!("duplicate event modifier `.{modifier}` on `@{ev_raw}`"),
                ));
            }
            _ => {
                return Err(HtmlxError::new(
                    span,
                    format!("unsupported event modifier `.{modifier}` on `@{ev_raw}`"),
                ));
            }
        }
    }
    let trimmed = handler_raw.trim();
    if let Some((handler_raw_name, rest)) = trimmed.split_once('(') {
        let Some(arg_raw) = rest.strip_suffix(')') else {
            return Err(HtmlxError::new(
                span,
                format!("malformed event handler `{handler_raw}`"),
            ));
        };
        let handler = handler_raw_name.trim();
        if !is_ident(handler) {
            return Err(HtmlxError::new(
                span,
                format!("event handler `{handler_raw}` must be `handler` or `handler(arg_expr)`"),
            ));
        }
        let arg_trimmed = arg_raw.trim();
        if arg_trimmed == "$value" || arg_trimmed == "$event" {
            return Err(HtmlxError::new(
                span,
                format!(
                    "explicit `{arg_trimmed}` is no longer needed; write `@{kebab_name}={{{handler}}}` and accept the payload in your Rust method signature"
                ),
            ));
        }
        let arg_expr = parse_expr(arg_trimmed, span, &[], ctx.validator)?;
        Ok(EventBinding {
            kebab_name: kebab_name.to_string(),
            stop_propagation,
            prevent_default,
            handler: handler.to_string(),
            arg: EventArg::Expr(arg_expr),
        })
    } else if is_ident(trimmed) {
        Ok(EventBinding {
            kebab_name: kebab_name.to_string(),
            stop_propagation,
            prevent_default,
            handler: trimmed.to_string(),
            arg: EventArg::Auto,
        })
    } else {
        Err(HtmlxError::new(
            span,
            format!(
                "event handler `{handler_raw}` must be a method identifier or `method(arg_expr)`"
            ),
        ))
    }
}
