//! Known CSS property registry, `var()` syntax validation, and viewport/container unit scans.

use crate::rule_index::{RawDeclaration, SheetFlags};

pub(crate) const KNOWN_CSS_PROPS: &[&str] = &[
    "all",
    "display",
    "position",
    "box-sizing",
    "overflow",
    "overflow-x",
    "overflow-y",
    "z-index",
    "aspect-ratio",
    "width",
    "height",
    "min-width",
    "min-height",
    "max-width",
    "max-height",
    "inline-size",
    "block-size",
    "min-inline-size",
    "min-block-size",
    "max-inline-size",
    "max-block-size",
    "top",
    "right",
    "bottom",
    "left",
    "inset",
    "inset-inline",
    "inset-inline-start",
    "inset-inline-end",
    "inset-block",
    "inset-block-start",
    "inset-block-end",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "margin-inline",
    "margin-inline-start",
    "margin-inline-end",
    "margin-block",
    "margin-block-start",
    "margin-block-end",
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "padding-inline",
    "padding-inline-start",
    "padding-inline-end",
    "padding-block",
    "padding-block-start",
    "padding-block-end",
    "flex",
    "flex-direction",
    "flex-wrap",
    "flex-flow",
    "flex-grow",
    "flex-shrink",
    "flex-basis",
    "justify-content",
    "align-items",
    "align-self",
    "justify-items",
    "justify-self",
    "place-items",
    "place-self",
    "gap",
    "row-gap",
    "column-gap",
    "grid-template-columns",
    "grid-template-rows",
    "grid-auto-flow",
    "grid-column",
    "grid-column-start",
    "grid-column-end",
    "grid-row",
    "grid-row-start",
    "grid-row-end",
    "color",
    "color-scheme",
    "opacity",
    "visibility",
    "pointer-events",
    "user-select",
    "-webkit-user-select",
    "cursor",
    "caret-color",
    "accent-color",
    "scrollbar-color",
    "scrollbar-width",
    "appearance",
    "object-fit",
    "background",
    "background-color",
    "background-image",
    "background-size",
    "background-position",
    "border",
    "border-width",
    "border-style",
    "border-color",
    "border-top",
    "border-right",
    "border-bottom",
    "border-left",
    "border-top-width",
    "border-right-width",
    "border-bottom-width",
    "border-left-width",
    "border-top-style",
    "border-right-style",
    "border-bottom-style",
    "border-left-style",
    "border-top-color",
    "border-right-color",
    "border-bottom-color",
    "border-left-color",
    "border-inline",
    "border-inline-start",
    "border-inline-end",
    "border-inline-start-width",
    "border-inline-end-width",
    "border-inline-start-style",
    "border-inline-end-style",
    "border-inline-start-color",
    "border-inline-end-color",
    "border-block",
    "border-block-start",
    "border-block-end",
    "border-block-start-width",
    "border-block-end-width",
    "border-block-start-style",
    "border-block-end-style",
    "border-block-start-color",
    "border-block-end-color",
    "border-radius",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
    "border-start-start-radius",
    "border-start-end-radius",
    "border-end-start-radius",
    "border-end-end-radius",
    "outline",
    "outline-width",
    "outline-style",
    "outline-color",
    "outline-offset",
    "box-shadow",
    "filter",
    "backdrop-filter",
    "-webkit-backdrop-filter",
    "transform",
    "transform-origin",
    "perspective",
    "perspective-origin",
    "transform-style",
    "backface-visibility",
    "translate",
    "rotate",
    "scale",
    "clip-path",
    "transition",
    "transition-property",
    "transition-duration",
    "transition-timing-function",
    "transition-delay",
    "animation",
    "animation-name",
    "animation-duration",
    "animation-timing-function",
    "animation-delay",
    "animation-iteration-count",
    "animation-direction",
    "animation-fill-mode",
    "animation-play-state",
    "font",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "font-variation-settings",
    "line-height",
    "letter-spacing",
    "text-align",
    "direction",
    "white-space",
    "word-break",
    "overflow-wrap",
    "word-wrap",
    "text-overflow",
    "line-clamp",
    "-webkit-line-clamp",
    "text-box",
    "text-box-trim",
    "text-box-edge",
    "content",
    "container",
    "container-type",
    "container-name",
    "content-visibility",
    "contain-intrinsic-size",
    "contain-intrinsic-width",
    "contain-intrinsic-height",
];

pub(super) fn is_known_css_property(name: &str) -> bool {
    KNOWN_CSS_PROPS.contains(&name)
}

mod tokens;
pub(super) use tokens::{
    contains_css_var_function, has_css_ident_token, has_relative_color_from, has_valid_var_syntax,
};

fn scan_value_unit_flags(raw: &str) -> (bool, bool, bool) {
    let bytes = raw.as_bytes();
    let (mut has_w, mut has_h, mut has_cq) = (false, false, false);
    for (i, b) in bytes.iter().enumerate() {
        if i == 0 || !bytes[i - 1].is_ascii_digit() || !b.is_ascii_alphabetic() {
            continue;
        }
        let tail = &bytes[i..];
        let unit_len = tail.iter().take_while(|c| c.is_ascii_alphabetic()).count();
        if !(2..=5).contains(&unit_len) {
            continue;
        }
        if bytes
            .get(i + unit_len)
            .is_some_and(u8::is_ascii_alphanumeric)
        {
            continue;
        }
        match tail[..unit_len].to_ascii_lowercase().as_slice() {
            b"vw" | b"dvw" | b"svw" | b"lvw" | b"vi" => has_w = true,
            b"vh" | b"dvh" | b"svh" | b"lvh" | b"vb" => has_h = true,
            b"vmin" | b"vmax" => {
                has_w = true;
                has_h = true;
            }
            b"cqw" | b"cqi" | b"cqh" | b"cqb" | b"cqmin" | b"cqmax" => has_cq = true,
            _ => {}
        }
        if has_w && has_h && has_cq {
            break;
        }
    }
    (has_w, has_h, has_cq)
}

/// Inspects a declaration list to update stylesheet metadata (`has_size_containers`, `uses_viewport_units`).
pub(crate) fn scan_block_metadata(decls: &[RawDeclaration], flags: &mut SheetFlags) {
    for d in decls {
        let (has_w, has_h, has_cq) = scan_value_unit_flags(&d.value);
        if has_w {
            flags.set_viewport_w();
        }
        if has_h {
            flags.set_viewport_h();
        }
        if has_cq {
            flags.set_container_units();
        }
        let val_low = d.value.to_ascii_lowercase();
        if !flags.has_size_containers()
            && (d.name == "container-type" || d.name == "container")
            && (val_low.contains("inline-size") || val_low.contains("size"))
        {
            flags.set_size_containers();
        }
    }
}
