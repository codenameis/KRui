//! Box/logical shorthand longhand extraction helpers for CSS Cascade `revert`/`revert-layer`.

use crate::css_split::split_top_level_ws;

const LOGICAL_PHYSICAL_MAP: &[(&str, &str, &str)] = &[
    ("margin-inline-start", "margin-left", "margin-right"),
    ("margin-inline-end", "margin-right", "margin-left"),
    ("margin-block-start", "margin-top", "margin-top"),
    ("margin-block-end", "margin-bottom", "margin-bottom"),
    ("padding-inline-start", "padding-left", "padding-right"),
    ("padding-inline-end", "padding-right", "padding-left"),
    ("padding-block-start", "padding-top", "padding-top"),
    ("padding-block-end", "padding-bottom", "padding-bottom"),
    ("inset-inline-start", "left", "right"),
    ("inset-inline-end", "right", "left"),
    ("inset-block-start", "top", "top"),
    ("inset-block-end", "bottom", "bottom"),
    ("border-inline-start", "border-left", "border-right"),
    ("border-inline-end", "border-right", "border-left"),
    ("border-block-start", "border-top", "border-top"),
    ("border-block-end", "border-bottom", "border-bottom"),
    (
        "border-inline-start-width",
        "border-left-width",
        "border-right-width",
    ),
    (
        "border-inline-end-width",
        "border-right-width",
        "border-left-width",
    ),
    (
        "border-block-start-width",
        "border-top-width",
        "border-top-width",
    ),
    (
        "border-block-end-width",
        "border-bottom-width",
        "border-bottom-width",
    ),
    (
        "border-inline-start-style",
        "border-left-style",
        "border-right-style",
    ),
    (
        "border-inline-end-style",
        "border-right-style",
        "border-left-style",
    ),
    (
        "border-block-start-style",
        "border-top-style",
        "border-top-style",
    ),
    (
        "border-block-end-style",
        "border-bottom-style",
        "border-bottom-style",
    ),
    (
        "border-inline-start-color",
        "border-left-color",
        "border-right-color",
    ),
    (
        "border-inline-end-color",
        "border-right-color",
        "border-left-color",
    ),
    (
        "border-block-start-color",
        "border-top-color",
        "border-top-color",
    ),
    (
        "border-block-end-color",
        "border-bottom-color",
        "border-bottom-color",
    ),
    (
        "border-start-start-radius",
        "border-top-left-radius",
        "border-top-right-radius",
    ),
    (
        "border-start-end-radius",
        "border-top-right-radius",
        "border-top-left-radius",
    ),
    (
        "border-end-start-radius",
        "border-bottom-left-radius",
        "border-bottom-right-radius",
    ),
    (
        "border-end-end-radius",
        "border-bottom-right-radius",
        "border-bottom-left-radius",
    ),
];

pub(crate) fn canonical_physical_prop(prop: &str, rtl: bool) -> Option<&'static str> {
    LOGICAL_PHYSICAL_MAP
        .iter()
        .find(|(logical, _, _)| *logical == prop)
        .map(|(_, ltr, r)| if rtl { *r } else { *ltr })
}

pub(super) fn extract_side_from_box_shorthand<'a>(
    sh: &str,
    val: &'a str,
    prop: &str,
    rtl: bool,
) -> Option<&'a str> {
    let toks = split_top_level_ws(val.trim());
    let prop = canonical_physical_prop(prop, rtl).unwrap_or(prop);
    if matches!(
        sh,
        "margin-inline"
            | "margin-block"
            | "padding-inline"
            | "padding-block"
            | "inset-inline"
            | "inset-block"
    ) {
        let is_start = match (sh, prop) {
            ("margin-inline", "margin-left")
            | ("padding-inline", "padding-left")
            | ("inset-inline", "left") => !rtl,
            ("margin-inline", "margin-right")
            | ("padding-inline", "padding-right")
            | ("inset-inline", "right") => rtl,
            ("margin-block", "margin-top")
            | ("padding-block", "padding-top")
            | ("inset-block", "top") => true,
            ("margin-block", "margin-bottom")
            | ("padding-block", "padding-bottom")
            | ("inset-block", "bottom") => false,
            _ => return None,
        };
        return match toks.as_slice() {
            [a] => Some(*a),
            [s, e] => Some(if is_start { *s } else { *e }),
            _ => None,
        };
    }
    let idx = match (sh, prop) {
        ("margin", "margin-top")
        | ("padding", "padding-top")
        | ("inset", "top")
        | ("border-width", "border-top-width")
        | ("border-style", "border-top-style")
        | ("border-color", "border-top-color") => 0,
        ("margin", "margin-right")
        | ("padding", "padding-right")
        | ("inset", "right")
        | ("border-width", "border-right-width")
        | ("border-style", "border-right-style")
        | ("border-color", "border-right-color") => 1,
        ("margin", "margin-bottom")
        | ("padding", "padding-bottom")
        | ("inset", "bottom")
        | ("border-width", "border-bottom-width")
        | ("border-style", "border-bottom-style")
        | ("border-color", "border-bottom-color") => 2,
        ("margin", "margin-left")
        | ("padding", "padding-left")
        | ("inset", "left")
        | ("border-width", "border-left-width")
        | ("border-style", "border-left-style")
        | ("border-color", "border-left-color") => 3,
        ("gap", "row-gap") | ("overflow", "overflow-x") => 0,
        ("gap", "column-gap") | ("overflow", "overflow-y") => 1,
        _ => return None,
    };
    if matches!(sh, "gap" | "overflow") {
        return match toks.as_slice() {
            [a] => Some(*a),
            [a, b] => Some(if idx == 0 { *a } else { *b }),
            _ => None,
        };
    }
    match toks.as_slice() {
        [a] => Some(*a),
        [tb, lr] => Some(if idx % 2 == 0 { *tb } else { *lr }),
        [t, lr, b] => Some(match idx {
            0 => *t,
            2 => *b,
            _ => *lr,
        }),
        [t, r, b, l] => Some([*t, *r, *b, *l][idx]),
        _ => None,
    }
}
