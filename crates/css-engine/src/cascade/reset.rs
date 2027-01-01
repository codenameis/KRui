//! W3C property inheritance classification and `initial` / `inherit` / `unset` / IACVT resets.

mod border_initial;
mod initial_fields;

use initial_fields::{reset_layout_initial, reset_paint_initial, reset_text_initial};
use std::rc::Rc;

use crate::calc_expr::CssDimValue;
use crate::computed_style::ComputedNodeStyle;
use krui_style::DisplayMode;

/// Returns `true` if `prop` inherits by default in CSS (used by `unset` and IACVT fallback).
pub(crate) fn is_inherited_property(prop: &str) -> bool {
    matches!(
        prop,
        "color"
            | "color-scheme"
            | "direction"
            | "font"
            | "font-family"
            | "font-size"
            | "font-style"
            | "font-weight"
            | "font-variation-settings"
            | "letter-spacing"
            | "line-height"
            | "overflow-wrap"
            | "word-wrap"
            | "text-align"
            | "white-space"
            | "word-break"
            | "visibility"
            | "pointer-events"
            | "cursor"
            | "caret-color"
            | "accent-color"
            | "scrollbar-color"
            | "text-box-edge"
            | "--krui-text-box-edge"
    )
}

/// Returns `true` if `kw` is a CSS-wide keyword accepted by `all`.
pub(crate) fn is_all_keyword(kw: &str) -> bool {
    kw.eq_ignore_ascii_case("initial")
        || kw.eq_ignore_ascii_case("inherit")
        || kw.eq_ignore_ascii_case("unset")
        || kw.eq_ignore_ascii_case("revert")
        || kw.eq_ignore_ascii_case("revert-layer")
}

/// Applies `all: initial | inherit | unset | revert | revert-layer` onto `style`.
pub(crate) fn apply_all_shorthand(
    kw: &str,
    default_display: DisplayMode,
    parent: Option<&ComputedNodeStyle>,
    style: &mut ComputedNodeStyle,
) -> bool {
    let custom_props = Rc::clone(&style.inherited.custom_props);
    let prev_dir = (style.text.direction, style.inherited.text.direction);
    if kw.eq_ignore_ascii_case("initial") {
        *style = ComputedNodeStyle::default();
        style.layout.display = DisplayMode::Inline;
    } else if kw.eq_ignore_ascii_case("inherit") {
        if let Some(p) = parent {
            *style = p.clone();
        } else {
            *style = ComputedNodeStyle::default();
        }
    } else if kw.eq_ignore_ascii_case("unset") {
        *style = ComputedNodeStyle::from_parent_inherited(
            parent.map(|p| &p.inherited),
            DisplayMode::Inline,
        );
    } else if kw.eq_ignore_ascii_case("revert") || kw.eq_ignore_ascii_case("revert-layer") {
        *style =
            ComputedNodeStyle::from_parent_inherited(parent.map(|p| &p.inherited), default_display);
    } else {
        style.inherited.custom_props = custom_props;
        return false;
    }
    style.text.direction = prev_dir.0;
    style.inherited.text.direction = prev_dir.1;
    style.inherited.custom_props = custom_props;
    true
}

/// Resets one property to its inherited value or W3C initial value (for `inherit`, `initial`, `unset`, or IACVT).
pub(crate) fn reset_single_property(
    prop: &str,
    use_inherited: bool,
    _default_display: DisplayMode,
    parent: Option<&ComputedNodeStyle>,
    style: &mut ComputedNodeStyle,
) {
    if use_inherited && let Some(p) = parent {
        let _ = super::inherit_copy::copy_prop_from(prop, p, style);
        return;
    }
    let _ = reset_prop_to_initial(prop, style);
}

pub(super) fn reset_prop_to_initial(prop: &str, style: &mut ComputedNodeStyle) -> bool {
    reset_deferred_layout_initial(prop, style)
        || reset_layout_initial(prop, style)
        || border_initial::reset_border_or_outline_initial(prop, style)
        || reset_paint_initial(prop, style)
        || reset_text_initial(prop, style)
}

fn reset_deferred_layout_initial(prop: &str, style: &mut ComputedNodeStyle) -> bool {
    let rtl = matches!(style.text.direction, krui_style::TextDirection::Rtl);
    if prop == "padding" {
        style.layout.explicit_flags.set_padding_explicit(false);
    }
    if !reset_layout_dim_initial(prop, rtl, &mut style.layout) {
        return false;
    }
    if let Some(def) = style.deferred.as_deref_mut() {
        reset_deferred_slot(prop, rtl, def);
    }
    true
}

fn reset_deferred_slot(prop: &str, rtl: bool, def: &mut crate::computed_style::DeferredDims) {
    match prop {
        "width" | "inline-size" => def.width = CssDimValue::Auto,
        "height" | "block-size" => def.height = CssDimValue::Auto,
        "min-width" | "min-inline-size" => def.min_width = CssDimValue::Auto,
        "min-height" | "min-block-size" => def.min_height = CssDimValue::Auto,
        "max-width" | "max-inline-size" => def.max_width = CssDimValue::None,
        "max-height" | "max-block-size" => def.max_height = CssDimValue::None,
        "flex-basis" | "flex" => def.flex_basis = CssDimValue::Auto,
        "inset" => def.inset = [const { CssDimValue::Auto }; 4],
        "inset-inline" => (def.inset[1], def.inset[3]) = (CssDimValue::Auto, CssDimValue::Auto),
        "inset-block" => (def.inset[0], def.inset[2]) = (CssDimValue::Auto, CssDimValue::Auto),
        "margin" => def.margin = [const { CssDimValue::Px(0.0) }; 4],
        "margin-inline" => {
            (def.margin[1], def.margin[3]) = (CssDimValue::Px(0.0), CssDimValue::Px(0.0));
        }
        "margin-block" => {
            (def.margin[0], def.margin[2]) = (CssDimValue::Px(0.0), CssDimValue::Px(0.0));
        }
        "padding" => def.padding = [const { CssDimValue::Px(0.0) }; 4],
        "padding-inline" => {
            (def.padding[1], def.padding[3]) = (CssDimValue::Px(0.0), CssDimValue::Px(0.0));
        }
        "padding-block" => {
            (def.padding[0], def.padding[2]) = (CssDimValue::Px(0.0), CssDimValue::Px(0.0));
        }
        _ => {
            if let Some(s) = prop
                .strip_prefix("margin-")
                .and_then(|x| logical_side_idx(x, rtl))
            {
                def.margin[s] = CssDimValue::Px(0.0);
            } else if let Some(s) = prop
                .strip_prefix("padding-")
                .and_then(|x| logical_side_idx(x, rtl))
            {
                def.padding[s] = CssDimValue::Px(0.0);
            } else if let Some(s) = prop
                .strip_prefix("inset-")
                .and_then(|x| logical_side_idx(x, rtl))
                .or_else(|| physical_side_idx(prop))
            {
                def.inset[s] = CssDimValue::Auto;
            }
        }
    }
}

fn physical_side_idx(prop: &str) -> Option<usize> {
    match prop {
        "top" => Some(0),
        "right" => Some(1),
        "bottom" => Some(2),
        "left" => Some(3),
        _ => None,
    }
}

fn logical_side_idx(suffix: &str, rtl: bool) -> Option<usize> {
    match suffix {
        "top" | "block-start" => Some(0),
        "right" => Some(1),
        "bottom" | "block-end" => Some(2),
        "left" => Some(3),
        "inline-start" => Some(if rtl { 1 } else { 3 }),
        "inline-end" => Some(if rtl { 3 } else { 1 }),
        _ => None,
    }
}

fn reset_layout_dim_initial(prop: &str, rtl: bool, l: &mut krui_style::LayoutStyle) -> bool {
    use krui_style::{Dimension, Edges, InsetEdges};
    match prop {
        "width" | "inline-size" => l.width = Dimension::Auto,
        "height" | "block-size" => l.height = Dimension::Auto,
        "min-width" | "min-inline-size" => l.min_width = Dimension::Auto,
        "min-height" | "min-block-size" => l.min_height = Dimension::Auto,
        "max-width" | "max-inline-size" => l.max_width = Dimension::Auto,
        "max-height" | "max-block-size" => l.max_height = Dimension::Auto,
        "flex-basis" => l.flex_basis = Dimension::Auto,
        "flex" => (l.flex_grow, l.flex_shrink, l.flex_basis) = (0.0, 1.0, Dimension::Auto),
        "inset" => l.inset = InsetEdges::AUTO,
        "inset-inline" => (l.inset.right, l.inset.left) = (Dimension::Auto, Dimension::Auto),
        "inset-block" => (l.inset.top, l.inset.bottom) = (Dimension::Auto, Dimension::Auto),
        "margin" => (l.margin, l.margin_dims) = (Edges::ZERO, None),
        "margin-inline" => {
            set_edge_zero(&mut l.margin, &mut l.margin_dims, 1);
            set_edge_zero(&mut l.margin, &mut l.margin_dims, 3);
        }
        "margin-block" => {
            set_edge_zero(&mut l.margin, &mut l.margin_dims, 0);
            set_edge_zero(&mut l.margin, &mut l.margin_dims, 2);
        }
        "padding" => (l.padding, l.padding_dims) = (Edges::ZERO, None),
        "padding-inline" => {
            set_edge_zero(&mut l.padding, &mut l.padding_dims, 1);
            set_edge_zero(&mut l.padding, &mut l.padding_dims, 3);
        }
        "padding-block" => {
            set_edge_zero(&mut l.padding, &mut l.padding_dims, 0);
            set_edge_zero(&mut l.padding, &mut l.padding_dims, 2);
        }
        _ => {
            if let Some(s) = prop
                .strip_prefix("margin-")
                .and_then(|x| logical_side_idx(x, rtl))
            {
                set_edge_zero(&mut l.margin, &mut l.margin_dims, s);
            } else if let Some(s) = prop
                .strip_prefix("padding-")
                .and_then(|x| logical_side_idx(x, rtl))
            {
                set_edge_zero(&mut l.padding, &mut l.padding_dims, s);
            } else if let Some(s) = prop
                .strip_prefix("inset-")
                .and_then(|x| logical_side_idx(x, rtl))
                .or_else(|| physical_side_idx(prop))
            {
                match s {
                    0 => l.inset.top = Dimension::Auto,
                    1 => l.inset.right = Dimension::Auto,
                    2 => l.inset.bottom = Dimension::Auto,
                    _ => l.inset.left = Dimension::Auto,
                }
            } else {
                return false;
            }
        }
    }
    true
}

fn set_edge_zero(
    edges: &mut krui_style::Edges,
    dims: &mut Option<krui_style::InsetEdges>,
    idx: usize,
) {
    let field = match idx {
        0 => &mut edges.top,
        1 => &mut edges.right,
        2 => &mut edges.bottom,
        _ => &mut edges.left,
    };
    *field = 0.0;
    if let Some(d) = dims.as_mut() {
        let slot = match idx {
            0 => &mut d.top,
            1 => &mut d.right,
            2 => &mut d.bottom,
            _ => &mut d.left,
        };
        *slot = krui_style::Dimension::Px(0.0);
    }
}
