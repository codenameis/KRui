//! HTML5 tag allowlists, void-tag classification, legacy attribute bans, and directive parsing.

mod attr_safety;
use self::attr_safety::{is_forbidden_raw_attr, is_legacy_layout_attr, is_unsafe_url_attr};
pub(super) use self::attr_safety::{is_ident, validate_design_attr};

use crate::expr_parse::{Expr, parse_expr};
use crate::struct_analyze::{ComponentSpec, FieldRole};
use proc_macro2::Span;

const FORBIDDEN_WRAPPER_TAGS: &[&str] = &["ui-control", "ui-panel", "widget", "view"];

const FORBIDDEN_STYLE_TAGS: &[&str] = &["script", "style"];

const VOID_HTML_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

const STANDARD_HTML_TAGS: &[&str] = &[
    "a",
    "abbr",
    "address",
    "area",
    "article",
    "aside",
    "audio",
    "b",
    "base",
    "bdi",
    "bdo",
    "blockquote",
    "br",
    "button",
    "canvas",
    "caption",
    "cite",
    "code",
    "col",
    "colgroup",
    "data",
    "datalist",
    "dd",
    "del",
    "details",
    "dfn",
    "dialog",
    "div",
    "dl",
    "dt",
    "em",
    "embed",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "i",
    "iframe",
    "img",
    "input",
    "ins",
    "kbd",
    "label",
    "legend",
    "li",
    "link",
    "main",
    "map",
    "mark",
    "menu",
    "meta",
    "meter",
    "nav",
    "noscript",
    "object",
    "ol",
    "optgroup",
    "option",
    "output",
    "p",
    "param",
    "picture",
    "pre",
    "progress",
    "q",
    "rp",
    "rt",
    "ruby",
    "s",
    "samp",
    "search",
    "section",
    "select",
    "slot",
    "small",
    "source",
    "span",
    "strong",
    "sub",
    "summary",
    "sup",
    "svg",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "track",
    "u",
    "ul",
    "var",
    "video",
    "viewport",
    "wbr",
];

#[derive(Clone, Debug)]
pub(super) struct RawAttr {
    pub(super) name: String,
    pub(super) value: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EventArg {
    None,
    Value,
    Event,
}

#[derive(Clone, Debug)]
pub(crate) struct EventBinding {
    pub(crate) kebab_name: String,
    pub(crate) stop_propagation: bool,
    pub(crate) prevent_default: bool,
    pub(crate) handler: String,
    pub(crate) arg: EventArg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TwoWayBindKind {
    Value,
    Checked,
}

#[derive(Clone, Debug)]
pub(crate) struct TwoWayBind {
    pub(crate) kind: TwoWayBindKind,
    pub(crate) path: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedAttrs {
    pub(crate) static_classes: Vec<String>,
    pub(crate) static_attrs: Vec<(String, String)>,
    pub(crate) bound_attrs: Vec<(String, Expr)>,
    pub(crate) class_toggles: Vec<(String, Expr)>,
    pub(crate) css_vars: Vec<(String, Expr)>,
    pub(crate) events: Vec<EventBinding>,
    pub(crate) two_way_binds: Vec<TwoWayBind>,
    pub(crate) node_ref: Option<String>,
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
        }
    }
}

pub(super) fn is_void_tag(tag: &str) -> bool {
    VOID_HTML_TAGS.contains(&tag)
}

pub(crate) fn is_standard_html_tag(tag: &str) -> bool {
    tag != "template" && STANDARD_HTML_TAGS.contains(&tag)
}

pub(super) fn validate_tag_name(tag: &str, is_root: bool, span: Span) -> syn::Result<bool> {
    if FORBIDDEN_STYLE_TAGS.contains(&tag) {
        return Err(syn::Error::new(
            span,
            format!("`<{tag}>` tags are forbidden inside `.htmlx` templates"),
        ));
    }
    if FORBIDDEN_WRAPPER_TAGS.contains(&tag) {
        return Err(syn::Error::new(
            span,
            format!("fake wrapper tag `<{tag}>` is forbidden; use a single standard HTML5 root"),
        ));
    }
    if tag == "template" {
        if is_root {
            return Err(syn::Error::new(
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
            return Err(syn::Error::new(
                span,
                format!("`.htmlx` root must be a standard HTML5 element, not `<{tag}>`"),
            ));
        }
        return Ok(true);
    }
    Err(syn::Error::new(
        span,
        format!("unknown or invalid tag `<{tag}>` in `.htmlx`"),
    ))
}

pub(crate) fn is_valid_slot_name(name: &str) -> bool {
    !name.is_empty()
        && name != "default"
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && !name.ends_with('-')
        && !name.contains("--")
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(crate) fn is_valid_custom_tag(tag: &str) -> bool {
    tag.contains('-')
        && tag.starts_with(|c: char| c.is_ascii_lowercase())
        && !tag.ends_with('-')
        && tag
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(super) fn classify_attrs(
    raw_attrs: &[RawAttr],
    is_custom_component: bool,
    span: Span,
    spec: &ComponentSpec,
    loop_vars: &[String],
) -> syn::Result<ParsedAttrs> {
    let mut parsed = ParsedAttrs::empty();
    for attr in raw_attrs {
        let name = attr.name.as_str();
        let name_low = name.to_ascii_lowercase();
        if name_low == "slot" || name_low == ":slot" {
            return Err(syn::Error::new(
                span,
                "use `<slot:NAME>...</slot:NAME>` directly inside the custom component instead of `slot=\"...\"`",
            ));
        }
        if name_low == ":ref" {
            return Err(syn::Error::new(
                span,
                "dynamic `:ref` is unsupported; use static `ref=\"field_name\"`",
            ));
        }
        if name_low == "ref" {
            let r = parse_node_ref_attr(attr.value.as_deref(), is_custom_component, span, spec)?;
            if parsed.node_ref.replace(r).is_some() {
                return Err(syn::Error::new(
                    span,
                    "duplicate `ref` attribute on the same element",
                ));
            }
            continue;
        }
        if name.starts_with("d:") {
            validate_design_attr(name, attr.value.as_deref(), false, span)?;
            continue;
        }
        if is_legacy_layout_attr(&name_low) {
            return Err(syn::Error::new(
                span,
                format!(
                    "inline/legacy layout attribute `{name}` is forbidden in `.htmlx`; move styling to `<name>.css`"
                ),
            ));
        }
        if is_forbidden_raw_attr(name) {
            return Err(syn::Error::new(
                span,
                format!(
                    "unsafe HTML attribute `{name}` is forbidden in `.htmlx`; use `@event` bindings instead"
                ),
            ));
        }
        if let Some(bind_prop) = name.strip_prefix("bind:") {
            let bind = parse_two_way_bind(
                bind_prop,
                attr.value.as_deref(),
                is_custom_component,
                span,
                spec,
                loop_vars,
            )?;
            parsed.two_way_binds.push(bind);
            continue;
        }
        if let Some(binding_name) = name.strip_prefix(':') {
            let val = attr.value.as_deref().ok_or_else(|| {
                syn::Error::new(span, format!("binding attribute `{name}` requires a value"))
            })?;
            parse_colon_binding(
                ColonBind {
                    name: binding_name,
                    val,
                    is_custom: is_custom_component,
                },
                &mut parsed,
                span,
                spec,
                loop_vars,
            )?;
            continue;
        }
        if let Some(ev_raw) = name.strip_prefix('@') {
            parsed.events.push(parse_checked_event_attr(
                name,
                ev_raw,
                attr.value.as_deref(),
                is_custom_component,
                span,
            )?);
            continue;
        }
        let val = attr.value.clone().unwrap_or_default();
        if is_unsafe_url_attr(name, &val) {
            return Err(syn::Error::new(
                span,
                format!("unsafe URL scheme in attribute `{name}` is forbidden in `.htmlx`"),
            ));
        }
        if name_low == "class" {
            if is_custom_component {
                parsed.static_attrs.push((name_low, val));
            } else {
                for cls in val.split_whitespace() {
                    parsed.static_classes.push(cls.to_string());
                }
            }
        } else if is_custom_component {
            return Err(syn::Error::new(
                span,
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

struct ColonBind<'a> {
    name: &'a str,
    val: &'a str,
    is_custom: bool,
}

fn parse_node_ref_attr(
    raw_val: Option<&str>,
    is_custom_component: bool,
    span: Span,
    spec: &ComponentSpec,
) -> syn::Result<String> {
    if is_custom_component {
        return Err(syn::Error::new(
            span,
            "`ref` is unsupported on custom component tags to preserve encapsulation",
        ));
    }
    let name = raw_val
        .map(str::trim)
        .filter(|s| !s.is_empty() && is_ident(s))
        .ok_or_else(|| {
            syn::Error::new(
                span,
                "`ref=\"field_name\"` requires a valid `NodeRef` field identifier",
            )
        })?;
    let Some(field) = spec.find_field(name) else {
        return Err(syn::Error::new(
            span,
            format!(
                "unknown field `{name}` in `ref=\"{name}\"` for `{}`",
                spec.ident
            ),
        ));
    };
    if !matches!(field.role, FieldRole::NodeRef) {
        return Err(syn::Error::new(
            span,
            format!("`ref=\"{name}\"` requires `{name}` to have type `NodeRef`"),
        ));
    }
    Ok(name.to_string())
}

pub(crate) fn validate_element_node_ref(
    attrs: &ParsedAttrs,
    in_each: bool,
    used_refs: &mut std::collections::BTreeSet<String>,
    span: Span,
) -> syn::Result<()> {
    let Some(name) = attrs.node_ref.as_deref() else {
        return Ok(());
    };
    if in_each {
        return Err(syn::Error::new(
            span,
            format!("`ref=\"{name}\"` cannot appear inside `<template each>`"),
        ));
    }
    if !used_refs.insert(name.to_string()) {
        return Err(syn::Error::new(
            span,
            format!("duplicate `ref=\"{name}\"` in the same component template"),
        ));
    }
    Ok(())
}

fn parse_two_way_bind(
    bind_prop: &str,
    raw_val: Option<&str>,
    is_custom_component: bool,
    span: Span,
    spec: &ComponentSpec,
    loop_vars: &[String],
) -> syn::Result<TwoWayBind> {
    if is_custom_component {
        return Err(syn::Error::new(
            span,
            "`bind:*` is only supported on native HTML form elements, not custom components",
        ));
    }
    let kind = match bind_prop {
        "value" => TwoWayBindKind::Value,
        "checked" => TwoWayBindKind::Checked,
        other => {
            return Err(syn::Error::new(
                span,
                format!("unsupported `bind:{other}`; only `bind:value` and `bind:checked` exist"),
            ));
        }
    };
    let val = raw_val.ok_or_else(|| {
        syn::Error::new(
            span,
            format!("`bind:{bind_prop}` requires a mutable local field path"),
        )
    })?;
    let Expr::Path(path) = parse_expr(val, span, spec, loop_vars)? else {
        return Err(syn::Error::new(
            span,
            format!("`bind:{bind_prop}` requires a plain field path, not an expression"),
        ));
    };
    let Some(root) = path.first() else {
        return Err(syn::Error::new(span, "empty `bind:` target path"));
    };
    if loop_vars.iter().any(|v| v == root) {
        return Err(syn::Error::new(
            span,
            format!("`bind:{bind_prop}` cannot mutate loop variable `{root}`"),
        ));
    }
    let Some(field) = spec.find_field(root) else {
        return Err(syn::Error::new(
            span,
            format!("unknown field `{root}` in `bind:{bind_prop}`"),
        ));
    };
    if !matches!(field.role, FieldRole::Local) {
        let role_name = match field.role {
            FieldRole::Prop { .. } => "Prop",
            FieldRole::Emit { .. } => "Emit",
            FieldRole::Use { .. } => "Use",
            FieldRole::Job { .. } => "Job",
            FieldRole::NodeRef => "NodeRef",
            FieldRole::StylesheetSlot => "StylesheetSlot",
            FieldRole::Local => "Local",
        };
        return Err(syn::Error::new(
            span,
            format!("`bind:{bind_prop}` target `{root}` must be a local field, not `{role_name}`"),
        ));
    }
    Ok(TwoWayBind { kind, path })
}

pub(crate) fn validate_element_two_way_binds(
    tag: &str,
    attrs: &ParsedAttrs,
    span: Span,
) -> syn::Result<()> {
    if attrs.two_way_binds.is_empty() {
        return Ok(());
    }
    if attrs.two_way_binds.len() > 1 {
        return Err(syn::Error::new(
            span,
            "an element may declare at most one `bind:value` or `bind:checked` directive",
        ));
    }
    let bind = &attrs.two_way_binds[0];
    let has_input = attrs.events.iter().any(|e| e.kebab_name == "input");
    match bind.kind {
        TwoWayBindKind::Value => {
            if !matches!(tag, "input" | "textarea" | "select") {
                return Err(syn::Error::new(
                    span,
                    format!(
                        "`bind:value` is unsupported on `<{tag}>`; use `<input>`, `<textarea>`, or `<select>`"
                    ),
                ));
            }
            if attrs.bound_attrs.iter().any(|(k, _)| k == "value") || has_input {
                return Err(syn::Error::new(
                    span,
                    "`bind:value` conflicts with `:value` or `@input` on the same element",
                ));
            }
        }
        TwoWayBindKind::Checked => {
            if tag != "input" {
                return Err(syn::Error::new(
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
                return Err(syn::Error::new(
                    span,
                    "`bind:checked` requires an explicit static `<input type=\"checkbox\">`",
                ));
            }
            if attrs.bound_attrs.iter().any(|(k, _)| k == "checked") || has_input {
                return Err(syn::Error::new(
                    span,
                    "`bind:checked` conflicts with `:checked` or `@input` on the same element",
                ));
            }
        }
    }
    Ok(())
}

fn parse_colon_binding(
    bind: ColonBind<'_>,
    parsed: &mut ParsedAttrs,
    span: Span,
    spec: &ComponentSpec,
    loop_vars: &[String],
) -> syn::Result<()> {
    let (binding_name, val, is_custom_component) = (bind.name, bind.val, bind.is_custom);
    let bind_low = binding_name.to_ascii_lowercase();
    if is_custom_component && bind_low.starts_with("style.") {
        return Err(syn::Error::new(
            span,
            "`:style.--*` bindings are unsupported on custom component tags; pass a `:prop` or style via CSS",
        ));
    }
    if !is_custom_component && is_legacy_layout_attr(&bind_low) {
        return Err(syn::Error::new(
            span,
            format!("inline/legacy layout binding `:{binding_name}` is forbidden in `.htmlx`"),
        ));
    }
    if bind_low == "style" {
        return Err(syn::Error::new(
            span,
            "arbitrary `:style` string binding is forbidden; use `:style.--var-name=\"expr\"`",
        ));
    }
    if !is_custom_component && is_forbidden_raw_attr(&bind_low) {
        return Err(syn::Error::new(
            span,
            format!("unsafe HTML attribute binding `:{binding_name}` is forbidden in `.htmlx`"),
        ));
    }
    if bind_low.starts_with("class.") {
        let cls = &binding_name["class.".len()..];
        if cls.is_empty() {
            return Err(syn::Error::new(
                span,
                "empty class name in `:class.` binding",
            ));
        }
        let expr = parse_expr(val, span, spec, loop_vars)?;
        parsed.class_toggles.push((cls.to_string(), expr));
        return Ok(());
    }
    if bind_low.starts_with("style.") {
        let style_prop = &binding_name["style.".len()..];
        if !style_prop.starts_with("--") || style_prop.len() <= 2 {
            return Err(syn::Error::new(
                span,
                format!(
                    "`:style.{style_prop}` is forbidden; only CSS custom properties (`:style.--name`) may be bound"
                ),
            ));
        }
        let expr = parse_expr(val, span, spec, loop_vars)?;
        parsed.css_vars.push((style_prop.to_string(), expr));
        return Ok(());
    }
    let expr = parse_expr(val, span, spec, loop_vars)?;
    if let crate::expr_parse::Expr::Str(ref lit) = expr
        && attr_safety::is_unsafe_url_attr(&bind_low, lit)
    {
        return Err(syn::Error::new(
            span,
            format!("unsafe URL literal in `:{binding_name}` binding"),
        ));
    }
    parsed.bound_attrs.push((
        if is_custom_component {
            binding_name.to_string()
        } else {
            bind_low
        },
        expr,
    ));
    Ok(())
}

fn parse_checked_event_attr(
    name: &str,
    ev_raw: &str,
    raw_val: Option<&str>,
    is_custom_component: bool,
    span: Span,
) -> syn::Result<EventBinding> {
    let val = raw_val.ok_or_else(|| {
        syn::Error::new(span, format!("event attribute `{name}` requires a handler"))
    })?;
    let ev = parse_event_binding(ev_raw, val, span)?;
    if is_custom_component && (ev.stop_propagation || ev.prevent_default) {
        return Err(syn::Error::new(
            span,
            "`.stop` / `.prevent` modifiers are unsupported on custom component emits",
        ));
    }
    if is_custom_component && ev.arg == EventArg::Event {
        return Err(syn::Error::new(
            span,
            "custom component emit uses `$value`, not `$event`",
        ));
    }
    Ok(ev)
}

fn parse_event_binding(ev_raw: &str, handler_raw: &str, span: Span) -> syn::Result<EventBinding> {
    let mut parts = ev_raw.split('.');
    let kebab_name = parts.next().unwrap_or_default();
    if kebab_name.is_empty() {
        return Err(syn::Error::new(span, "empty event name after `@`"));
    }
    let mut stop_propagation = false;
    let mut prevent_default = false;
    for modifier in parts {
        match modifier {
            "stop" if !stop_propagation => stop_propagation = true,
            "prevent" if !prevent_default => prevent_default = true,
            "stop" | "prevent" => {
                return Err(syn::Error::new(
                    span,
                    format!("duplicate event modifier `.{modifier}` on `@{ev_raw}`"),
                ));
            }
            _ => {
                return Err(syn::Error::new(
                    span,
                    format!("unsupported event modifier `.{modifier}` on `@{ev_raw}`"),
                ));
            }
        }
    }
    let trimmed = handler_raw.trim();
    if let Some((handler_raw_name, rest)) = trimmed.split_once('(') {
        let Some(arg_raw) = rest.strip_suffix(')') else {
            return Err(syn::Error::new(
                span,
                format!("malformed event handler `{handler_raw}`"),
            ));
        };
        let handler = handler_raw_name.trim();
        let arg = match arg_raw.trim() {
            "$value" => EventArg::Value,
            "$event" => EventArg::Event,
            _ => {
                return Err(syn::Error::new(
                    span,
                    format!(
                        "event handler `{handler_raw}` must be `handler`, `handler($value)`, or `handler($event)`"
                    ),
                ));
            }
        };
        if !is_ident(handler) {
            return Err(syn::Error::new(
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
        Err(syn::Error::new(
            span,
            format!(
                "event handler `{handler_raw}` must be a method identifier, `method($value)`, or `method($event)`"
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::struct_analyze::{ComponentKind, ComponentSpec};

    #[test]
    fn custom_component_allows_on_prefixed_props_while_html_rejects() {
        let spec = ComponentSpec {
            ident: syn::parse_str("Host").expect("ident"),
            kind: ComponentKind::Widget,
            kebab_tag: "host".to_string(),
            before_reconcile: None,
            fields: vec![],
        };
        let raw_online = vec![RawAttr {
            name: ":online".to_string(),
            value: Some("true".to_string()),
        }];
        let raw_click = vec![RawAttr {
            name: ":onclick".to_string(),
            value: Some("true".to_string()),
        }];
        assert!(classify_attrs(&raw_online, true, Span::call_site(), &spec, &[]).is_ok());
        assert!(classify_attrs(&raw_click, false, Span::call_site(), &spec, &[]).is_err());
    }
}
