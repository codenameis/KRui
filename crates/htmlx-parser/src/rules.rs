//! Tag, attribute, directive, two-way binding, and event classification rules for `.htmlx`.

use crate::attr_safety::{
    DesignAttrs, DesignTarget, FORBIDDEN_STYLE_TAGS, FORBIDDEN_WRAPPER_TAGS, apply_design_attr,
    is_forbidden_raw_attr, is_ident, is_legacy_layout_attr, is_standard_html_tag,
    is_unsafe_url_attr,
};
use crate::expr_parse::{Expr, FieldValidator, parse_expr};
use crate::reader::RawAttr;
use crate::span::{HtmlxError, SourceSpan};
use std::collections::BTreeSet;

/// Argument mode passed to an `@event` handler method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventArg {
    None,
    Value,
    Event,
}

/// Parsed `@event[.stop][.prevent]="handler[($value|$event)]"` binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventBinding {
    pub kebab_name: String,
    pub stop_propagation: bool,
    pub prevent_default: bool,
    pub handler: String,
    pub arg: EventArg,
}

/// Form control target property for `bind:*` two-way bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TwoWayBindKind {
    Value,
    Checked,
}

/// Parsed `bind:value` / `bind:checked` binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TwoWayBind {
    pub kind: TwoWayBindKind,
    pub path: Vec<String>,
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
    pub two_way_binds: Vec<TwoWayBind>,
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
            two_way_binds: Vec::new(),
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
                "dynamic `:ref` is unsupported; use static `ref=\"field_name\"`",
            ));
        }
        if name_low == "ref" {
            let r = parse_node_ref_attr(attr.value.as_deref(), ctx, attr_span)?;
            if parsed.node_ref.replace(r).is_some() {
                return Err(HtmlxError::new(
                    attr_span,
                    "duplicate `ref` attribute on the same element",
                ));
            }
            continue;
        }
        if name.starts_with("d:") {
            apply_design_attr(
                &mut parsed.design,
                name,
                attr.value.as_deref(),
                DesignTarget::Element,
                attr_span,
            )?;
            continue;
        }
        if is_legacy_layout_attr(&name_low) {
            return Err(HtmlxError::new(
                attr_span,
                format!(
                    "inline/legacy layout attribute `{name}` is forbidden in `.htmlx`; move styling to `<name>.css`"
                ),
            ));
        }
        if is_forbidden_raw_attr(name) {
            return Err(HtmlxError::new(
                attr_span,
                format!(
                    "unsafe HTML attribute `{name}` is forbidden in `.htmlx`; use `@event` bindings instead"
                ),
            ));
        }
        if let Some(bind_prop) = name.strip_prefix("bind:") {
            parsed.two_way_binds.push(parse_two_way_bind(
                bind_prop,
                attr.value.as_deref(),
                ctx,
                attr_span,
            )?);
            continue;
        }
        if let Some(binding_name) = name.strip_prefix(':') {
            let val = attr.value.as_deref().ok_or_else(|| {
                HtmlxError::new(
                    attr_span,
                    format!("binding attribute `{name}` requires a value"),
                )
            })?;
            parse_colon_binding(binding_name, val, ctx, attr_span, &mut parsed)?;
            continue;
        }
        if let Some(ev_raw) = name.strip_prefix('@') {
            parsed.events.push(parse_checked_event_attr(
                name,
                ev_raw,
                attr.value.as_deref(),
                ctx.is_custom,
                attr_span,
            )?);
            continue;
        }
        let val = attr.value.clone().unwrap_or_default();
        if is_unsafe_url_attr(name, &val) {
            return Err(HtmlxError::new(
                attr_span,
                format!("unsafe URL scheme in attribute `{name}` is forbidden in `.htmlx`"),
            ));
        }
        if name_low == "class" {
            if ctx.is_custom {
                parsed.static_attrs.push((name_low, val));
            } else {
                for cls in val.split_whitespace() {
                    parsed.static_classes.push(cls.to_string());
                }
            }
        } else if ctx.is_custom {
            return Err(HtmlxError::new(
                attr_span,
                format!(
                    "static attribute `{name}` is unsupported on custom component tags; pass a `:prop` or set it inside the child template"
                ),
            ));
        } else {
            parsed.static_attrs.push((name.to_string(), val));
        }
    }
    Ok(parsed)
}

fn parse_node_ref_attr(
    raw_val: Option<&str>,
    ctx: &AttrCtx<'_>,
    span: SourceSpan,
) -> Result<String, HtmlxError> {
    if ctx.is_custom {
        return Err(HtmlxError::new(
            span,
            "`ref` is unsupported on custom component tags to preserve encapsulation",
        ));
    }
    let name = raw_val
        .map(str::trim)
        .filter(|s| !s.is_empty() && is_ident(s))
        .ok_or_else(|| {
            HtmlxError::new(
                span,
                "`ref=\"field_name\"` requires a valid `NodeRef` field identifier",
            )
        })?;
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
            format!("`ref=\"{name}\"` cannot appear inside `<template each>`"),
        ));
    }
    if !used_refs.insert(name.to_string()) {
        return Err(HtmlxError::new(
            span,
            format!("duplicate `ref=\"{name}\"` in the same component template"),
        ));
    }
    Ok(())
}

fn parse_two_way_bind(
    bind_prop: &str,
    raw_val: Option<&str>,
    ctx: &AttrCtx<'_>,
    span: SourceSpan,
) -> Result<TwoWayBind, HtmlxError> {
    if ctx.is_custom {
        return Err(HtmlxError::new(
            span,
            "`bind:*` is only supported on native HTML form elements, not custom components",
        ));
    }
    let kind = match bind_prop {
        "value" => TwoWayBindKind::Value,
        "checked" => TwoWayBindKind::Checked,
        other => {
            return Err(HtmlxError::new(
                span,
                format!("unsupported `bind:{other}`; only `bind:value` and `bind:checked` exist"),
            ));
        }
    };
    let val = raw_val.ok_or_else(|| {
        HtmlxError::new(
            span,
            format!("`bind:{bind_prop}` requires a mutable local field path"),
        )
    })?;
    let Expr::Path(path) = parse_expr(val, span, ctx.loop_vars, ctx.validator)? else {
        return Err(HtmlxError::new(
            span,
            format!("`bind:{bind_prop}` requires a plain field path, not an expression"),
        ));
    };
    let Some(root) = path.first() else {
        return Err(HtmlxError::new(span, "empty `bind:` target path"));
    };
    if ctx.loop_vars.iter().any(|v| v == root) {
        return Err(HtmlxError::new(
            span,
            format!("`bind:{bind_prop}` cannot mutate loop variable `{root}`"),
        ));
    }
    if let Some(v) = ctx.validator {
        v.validate_bind_root(bind_prop, root)
            .map_err(|msg| HtmlxError::new(span, msg))?;
    }
    Ok(TwoWayBind { kind, path })
}

pub(super) fn validate_element_two_way_binds(
    tag: &str,
    attrs: &ParsedAttrs,
    span: SourceSpan,
) -> Result<(), HtmlxError> {
    let Some(bind) = attrs.two_way_binds.first() else {
        return Ok(());
    };
    if attrs.two_way_binds.len() > 1 {
        return Err(HtmlxError::new(
            span,
            "an element may declare at most one `bind:value` or `bind:checked` directive",
        ));
    }
    let has_input = attrs.events.iter().any(|e| e.kebab_name == "input");
    match bind.kind {
        TwoWayBindKind::Value => {
            if !matches!(tag, "input" | "textarea" | "select") {
                return Err(HtmlxError::new(
                    span,
                    format!(
                        "`bind:value` is unsupported on `<{tag}>`; use `<input>`, `<textarea>`, or `<select>`"
                    ),
                ));
            }
            if attrs.bound_attrs.iter().any(|(k, _)| k == "value") || has_input {
                return Err(HtmlxError::new(
                    span,
                    "`bind:value` conflicts with `:value` or `@input` on the same element",
                ));
            }
        }
        TwoWayBindKind::Checked => {
            if tag != "input" {
                return Err(HtmlxError::new(
                    span,
                    format!("`bind:checked` is only supported on `<input>`, not `<{tag}>`"),
                ));
            }
            let is_checkbox = attrs
                .static_attrs
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("type") && v.eq_ignore_ascii_case("checkbox"));
            if !is_checkbox
                || attrs
                    .bound_attrs
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("type"))
            {
                return Err(HtmlxError::new(
                    span,
                    "`bind:checked` requires an explicit static `<input type=\"checkbox\">`",
                ));
            }
            if attrs.bound_attrs.iter().any(|(k, _)| k == "checked") || has_input {
                return Err(HtmlxError::new(
                    span,
                    "`bind:checked` conflicts with `:checked` or `@input` on the same element",
                ));
            }
        }
    }
    Ok(())
}

fn parse_colon_binding(
    binding_name: &str,
    val: &str,
    ctx: &AttrCtx<'_>,
    span: SourceSpan,
    parsed: &mut ParsedAttrs,
) -> Result<(), HtmlxError> {
    let bind_low = binding_name.to_ascii_lowercase();
    if ctx.is_custom && bind_low.starts_with("style.") {
        return Err(HtmlxError::new(
            span,
            "`:style.--*` bindings are unsupported on custom component tags; pass a `:prop` or style via CSS",
        ));
    }
    if !ctx.is_custom && is_legacy_layout_attr(&bind_low) {
        return Err(HtmlxError::new(
            span,
            format!("inline/legacy layout binding `:{binding_name}` is forbidden in `.htmlx`"),
        ));
    }
    if bind_low == "style" {
        return Err(HtmlxError::new(
            span,
            "arbitrary `:style` string binding is forbidden; use `:style.--var-name=\"expr\"`",
        ));
    }
    if !ctx.is_custom && is_forbidden_raw_attr(&bind_low) {
        return Err(HtmlxError::new(
            span,
            format!("unsafe HTML attribute binding `:{binding_name}` is forbidden in `.htmlx`"),
        ));
    }
    if bind_low.starts_with("class.") {
        let cls = binding_name.get("class.".len()..).unwrap_or("");
        if cls.is_empty() {
            return Err(HtmlxError::new(
                span,
                "empty class name in `:class.` binding",
            ));
        }
        let expr = parse_expr(val, span, ctx.loop_vars, ctx.validator)?;
        parsed.class_toggles.push((cls.to_string(), expr));
        return Ok(());
    }
    if bind_low.starts_with("style.") {
        let style_prop = binding_name.get("style.".len()..).unwrap_or("");
        if !style_prop.starts_with("--") || style_prop.len() <= 2 {
            return Err(HtmlxError::new(
                span,
                format!(
                    "`:style.{style_prop}` is forbidden; only CSS custom properties (`:style.--name`) may be bound"
                ),
            ));
        }
        let expr = parse_expr(val, span, ctx.loop_vars, ctx.validator)?;
        parsed.css_vars.push((style_prop.to_string(), expr));
        return Ok(());
    }
    let expr = parse_expr(val, span, ctx.loop_vars, ctx.validator)?;
    if let Expr::Str(ref lit) = expr
        && is_unsafe_url_attr(&bind_low, lit)
    {
        return Err(HtmlxError::new(
            span,
            format!("unsafe URL literal in `:{binding_name}` binding"),
        ));
    }
    let key = if ctx.is_custom {
        if !is_valid_kebab_ident(binding_name) {
            return Err(HtmlxError::new(
                span,
                format!("invalid custom component prop name `:{binding_name}`"),
            ));
        }
        binding_name.to_string()
    } else {
        bind_low
    };
    parsed.bound_attrs.push((key, expr));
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
    raw_val: Option<&str>,
    is_custom: bool,
    span: SourceSpan,
) -> Result<EventBinding, HtmlxError> {
    let val = raw_val.ok_or_else(|| {
        HtmlxError::new(span, format!("event attribute `{name}` requires a handler"))
    })?;
    let ev = parse_event_binding(ev_raw, val, span)?;
    if is_custom && (ev.stop_propagation || ev.prevent_default) {
        return Err(HtmlxError::new(
            span,
            "`.stop` / `.prevent` modifiers are unsupported on custom component emits",
        ));
    }
    if is_custom && ev.arg == EventArg::Event {
        return Err(HtmlxError::new(
            span,
            "custom component emit uses `$value`, not `$event`",
        ));
    }
    if is_custom && !is_valid_kebab_ident(&ev.kebab_name) {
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
        let arg = match arg_raw.trim() {
            "$value" => EventArg::Value,
            "$event" => EventArg::Event,
            _ => {
                return Err(HtmlxError::new(
                    span,
                    format!(
                        "event handler `{handler_raw}` must be `handler`, `handler($value)`, or `handler($event)`"
                    ),
                ));
            }
        };
        if !is_ident(handler) {
            return Err(HtmlxError::new(
                span,
                format!(
                    "event handler `{handler_raw}` must be `handler`, `handler($value)`, or `handler($event)`"
                ),
            ));
        }
        Ok(EventBinding {
            kebab_name: kebab_name.to_string(),
            stop_propagation,
            prevent_default,
            handler: handler.to_string(),
            arg,
        })
    } else if is_ident(trimmed) {
        Ok(EventBinding {
            kebab_name: kebab_name.to_string(),
            stop_propagation,
            prevent_default,
            handler: trimmed.to_string(),
            arg: EventArg::None,
        })
    } else {
        Err(HtmlxError::new(
            span,
            format!(
                "event handler `{handler_raw}` must be a method identifier, `method($value)`, or `method($event)`"
            ),
        ))
    }
}
