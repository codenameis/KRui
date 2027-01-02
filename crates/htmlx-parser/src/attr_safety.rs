//! HTML5 tag allowlists, XSS/URL guards, and XAML-style `d:*` design-time attribute parsing.

use crate::span::{HtmlxError, SourceSpan};

const LEGACY_LAYOUT_ATTRS: &[&str] = &[
    "gap",
    "padding",
    "margin",
    "bg",
    "background",
    "flex",
    "direction",
    "align",
    "justify",
    "radius",
    "border",
    "shadow",
    "font-size",
    "color",
    "style",
];

pub(super) const FORBIDDEN_WRAPPER_TAGS: &[&str] = &["ui-control", "ui-panel", "widget", "view"];
pub(super) const FORBIDDEN_STYLE_TAGS: &[&str] = &["script", "style"];
pub(super) const VOID_HTML_TAGS: &[&str] = &[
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

/// Design-time attributes (`d:*`) ignored in release codegen and applied by live preview.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesignAttrs {
    pub text: Option<String>,
    pub src: Option<String>,
    pub value: Option<String>,
    pub if_override: Option<bool>,
    pub repeat_count: Option<u32>,
    pub class_toggles: Vec<(String, bool)>,
    pub prop_overrides: Vec<(String, String)>,
}

/// Template mode passed when validating `d:*` attributes on `<template>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DesignTarget {
    None,
    Element,
    IfTemplate,
    EachTemplate,
}

pub(super) fn is_void_tag(tag: &str) -> bool {
    VOID_HTML_TAGS.contains(&tag)
}

/// Payload shape delivered to a standard HTML DOM `@event` handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomEventPayloadKind {
    None,
    StringValue,
    Key,
    Pointer,
    Wheel,
}

/// Metadata for a standard HTML DOM `@event` shared by `ui-macros` and `krui-preview`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DomEventSpec {
    pub name: &'static str,
    pub payload: DomEventPayloadKind,
    pub allows_stop: bool,
    pub allows_prevent: bool,
    pub summary: &'static str,
}

const DESIGN_ATTR_NAMES: &[&str] = &[
    "d:text", "d:src", "d:value", "d:if", "d:count", "d:class.", "d:prop.",
];

const STANDARD_DOM_EVENTS: &[DomEventSpec] = &[
    DomEventSpec {
        name: "click",
        payload: DomEventPayloadKind::None,
        allows_stop: true,
        allows_prevent: false,
        summary: "Fired when the element is clicked. Supports `.stop` modifier.",
    },
    DomEventSpec {
        name: "input",
        payload: DomEventPayloadKind::StringValue,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired on every text value change. Passes current string as `$value`.",
    },
    DomEventSpec {
        name: "change",
        payload: DomEventPayloadKind::StringValue,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired when a form value is committed. Passes current string as `$value`.",
    },
    DomEventSpec {
        name: "keydown",
        payload: DomEventPayloadKind::Key,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired when a key is pressed. Passes key payload as `$event`.",
    },
    DomEventSpec {
        name: "keyup",
        payload: DomEventPayloadKind::Key,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired when a key is released. Passes key payload as `$event`.",
    },
    DomEventSpec {
        name: "focus",
        payload: DomEventPayloadKind::None,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired when the element receives focus.",
    },
    DomEventSpec {
        name: "blur",
        payload: DomEventPayloadKind::None,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired when the element loses focus.",
    },
    DomEventSpec {
        name: "submit",
        payload: DomEventPayloadKind::None,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired when a `<form>` is submitted.",
    },
    DomEventSpec {
        name: "reset",
        payload: DomEventPayloadKind::None,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired when a `<form>` is reset.",
    },
    DomEventSpec {
        name: "pointerdown",
        payload: DomEventPayloadKind::Pointer,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired when a pointer becomes active. Passes pointer payload as `$event`.",
    },
    DomEventSpec {
        name: "pointermove",
        payload: DomEventPayloadKind::Pointer,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired when a pointer moves. Passes pointer payload as `$event`.",
    },
    DomEventSpec {
        name: "pointerup",
        payload: DomEventPayloadKind::Pointer,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired when a pointer is released. Passes pointer payload as `$event`.",
    },
    DomEventSpec {
        name: "pointercancel",
        payload: DomEventPayloadKind::Pointer,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired when a pointer interaction is cancelled. Passes pointer payload as `$event`.",
    },
    DomEventSpec {
        name: "dblclick",
        payload: DomEventPayloadKind::Pointer,
        allows_stop: false,
        allows_prevent: false,
        summary: "Fired on double click. Passes pointer payload as `$event`.",
    },
    DomEventSpec {
        name: "contextmenu",
        payload: DomEventPayloadKind::Pointer,
        allows_stop: false,
        allows_prevent: true,
        summary: "Fired on context menu request. Passes pointer payload as `$event` and supports `.prevent`.",
    },
    DomEventSpec {
        name: "wheel",
        payload: DomEventPayloadKind::Wheel,
        allows_stop: false,
        allows_prevent: true,
        summary: "Fired on scroll wheel input. Passes wheel payload as `$event` and supports `.prevent`.",
    },
];

/// Returns all standard HTML DOM `@event` specs supported by KRui.
#[must_use]
pub fn standard_dom_events() -> &'static [DomEventSpec] {
    STANDARD_DOM_EVENTS
}

/// Looks up a standard HTML DOM `@event` spec by kebab-case name.
#[must_use]
pub fn find_dom_event(name: &str) -> Option<&'static DomEventSpec> {
    STANDARD_DOM_EVENTS.iter().find(|spec| spec.name == name)
}

/// Returns the complete allowlist of standard HTML5 tags recognized in `.htmlx`.
#[must_use]
pub fn standard_html_tags() -> &'static [&'static str] {
    STANDARD_HTML_TAGS
}

/// Returns legacy inline layout attributes disallowed in `.htmlx`.
#[must_use]
pub fn legacy_layout_attrs() -> &'static [&'static str] {
    LEGACY_LAYOUT_ATTRS
}

/// Returns supported XAML-style design-time `d:*` attribute names and prefixes.
#[must_use]
pub fn design_attr_names() -> &'static [&'static str] {
    DESIGN_ATTR_NAMES
}

/// Returns `true` when `tag` is a standard HTML5 tag (excluding `<template>`).
#[must_use]
pub fn is_standard_html_tag(tag: &str) -> bool {
    tag != "template" && STANDARD_HTML_TAGS.contains(&tag)
}

pub(super) fn is_legacy_layout_attr(name_low: &str) -> bool {
    LEGACY_LAYOUT_ATTRS.contains(&name_low)
}

pub(super) fn is_forbidden_raw_attr(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low == "srcdoc" || (low.starts_with("on") && low.len() > 2)
}

fn is_safe_data_image_uri(normalized: &str) -> bool {
    let Some(rest) = normalized.strip_prefix("data:image/") else {
        return false;
    };
    let mime_end = rest.find([';', ',']).unwrap_or(rest.len());
    mime_end < rest.len()
        && matches!(
            &rest[..mime_end],
            "png"
                | "jpeg"
                | "jpg"
                | "gif"
                | "webp"
                | "avif"
                | "bmp"
                | "x-icon"
                | "vnd.microsoft.icon"
        )
}

pub(super) fn is_unsafe_url_attr(name: &str, value: &str) -> bool {
    let low_name = name.to_ascii_lowercase();
    if !matches!(
        low_name.as_str(),
        "href" | "src" | "action" | "formaction" | "xlink:href" | "poster" | "data"
    ) {
        return false;
    }
    let normalized: String = value
        .chars()
        .filter(|c| !c.is_ascii_control() && !c.is_ascii_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    normalized.starts_with("javascript:")
        || normalized.starts_with("vbscript:")
        || (normalized.starts_with("data:") && !is_safe_data_image_uri(&normalized))
}

fn parse_design_bool(val: Option<&str>) -> Option<bool> {
    match val {
        Some("true") => Some(true),
        Some("false") => Some(false),
        _ => None,
    }
}

pub(super) fn apply_design_attr(
    design: &mut DesignAttrs,
    name: &str,
    val: Option<&str>,
    target: DesignTarget,
    span: SourceSpan,
) -> Result<(), HtmlxError> {
    let err = || HtmlxError::new(span, format!("invalid design-time attribute `{name}`"));
    match name {
        "d:text" if target == DesignTarget::Element => {
            design.text = Some(val.unwrap_or_default().to_string());
        }
        "d:src" if target == DesignTarget::Element => {
            let s = val.unwrap_or_default();
            if is_unsafe_url_attr("src", s) {
                return Err(HtmlxError::new(
                    span,
                    "unsafe URL scheme in attribute `d:src` is forbidden in `.htmlx`",
                ));
            }
            design.src = Some(s.to_string());
        }
        "d:value" if target == DesignTarget::Element => {
            design.value = Some(val.unwrap_or_default().to_string());
        }
        "d:if" if target == DesignTarget::IfTemplate => {
            let b = parse_design_bool(val).ok_or_else(err)?;
            design.if_override = Some(b);
        }
        "d:count" if target == DesignTarget::EachTemplate => {
            let n = val.and_then(|v| v.parse::<u32>().ok()).ok_or_else(err)?;
            design.repeat_count = Some(n);
        }
        n if n.starts_with("d:class.") && n.len() > 8 && target == DesignTarget::Element => {
            let b = parse_design_bool(val).ok_or_else(err)?;
            design.class_toggles.push((n[8..].to_string(), b));
        }
        n if n.starts_with("d:prop.") && n.len() > 7 && target == DesignTarget::Element => {
            let prop_path = &n[7..];
            if !is_valid_design_prop_path(prop_path) {
                return Err(err());
            }
            design
                .prop_overrides
                .push((prop_path.to_string(), val.unwrap_or_default().to_string()));
        }
        _ => return Err(err()),
    }
    Ok(())
}

fn is_valid_design_prop_path(path: &str) -> bool {
    !path.is_empty()
        && path.split('.').all(|seg| {
            !seg.is_empty()
                && seg.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && seg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

pub(super) fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_xss_event_attrs_srcdoc_and_unsafe_url_schemes() {
        assert!(is_forbidden_raw_attr("onclick"));
        assert!(is_forbidden_raw_attr("ONERROR"));
        assert!(is_forbidden_raw_attr("srcdoc"));
        assert!(!is_forbidden_raw_attr("id"));
        assert!(is_unsafe_url_attr("href", "java\tscript:alert(1)"));
        assert!(is_unsafe_url_attr("src", "vbscript:msgbox(1)"));
        assert!(is_unsafe_url_attr("data", "data:text/html,<script>"));
        assert!(is_unsafe_url_attr(
            "src",
            "data:image/svg+xml,<svg onload=alert(1)>"
        ));
        assert!(is_unsafe_url_attr(
            "href",
            "data:image/svg+xml;base64,PHN2Zz4="
        ));
        assert!(!is_unsafe_url_attr("src", "data:image/png;base64,AAAA"));
    }

    #[test]
    fn exposes_ssot_dom_events_tags_and_attr_tables() {
        let events = standard_dom_events();
        assert_eq!(events.len(), 16);
        let click = find_dom_event("click").expect("click spec");
        assert_eq!(click.payload, DomEventPayloadKind::None);
        assert!(click.allows_stop && !click.allows_prevent);
        let wheel = find_dom_event("wheel").expect("wheel spec");
        assert_eq!(wheel.payload, DomEventPayloadKind::Wheel);
        assert!(!wheel.allows_stop && wheel.allows_prevent);
        assert_eq!(
            find_dom_event("input").map(|e| e.payload),
            Some(DomEventPayloadKind::StringValue)
        );
        assert!(find_dom_event("hover").is_none());
        assert!(standard_html_tags().contains(&"div"));
        assert!(legacy_layout_attrs().contains(&"style"));
        assert!(design_attr_names().contains(&"d:count"));
    }
}
