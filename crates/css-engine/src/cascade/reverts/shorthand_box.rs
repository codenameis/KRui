//! Box/logical shorthand longhand extraction helpers for CSS Cascade `revert`/`revert-layer`.

use crate::css_split::split_top_level_ws;
use crate::logical_props::canonical_physical_prop;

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
