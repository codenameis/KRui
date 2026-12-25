//! W3C property inheritance classification and `initial` / `inherit` / `unset` / IACVT resets.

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
    if kw.eq_ignore_ascii_case("initial") {
        *style = ComputedNodeStyle::default();
        style.layout.display = default_display;
    } else if kw.eq_ignore_ascii_case("inherit") {
        if let Some(p) = parent {
            *style = p.clone();
        } else {
            *style = ComputedNodeStyle::default();
        }
    } else if kw.eq_ignore_ascii_case("unset")
        || kw.eq_ignore_ascii_case("revert")
        || kw.eq_ignore_ascii_case("revert-layer")
    {
        *style =
            ComputedNodeStyle::from_parent_inherited(parent.map(|p| &p.inherited), default_display);
    } else {
        style.inherited.custom_props = custom_props;
        return false;
    }
    style.inherited.custom_props = custom_props;
    true
}

/// Resets one property to its inherited value or W3C initial value (for `inherit`, `initial`, `unset`, or IACVT).
pub(crate) fn reset_single_property(
    prop: &str,
    use_inherited: bool,
    default_display: DisplayMode,
    parent: Option<&ComputedNodeStyle>,
    style: &mut ComputedNodeStyle,
) {
    if use_inherited {
        if let Some(p) = parent {
            super::inherit_copy::copy_prop_from(prop, p, style);
            return;
        }
    }
    reset_prop_to_initial(prop, default_display, style);
}

fn reset_prop_to_initial(prop: &str, default_display: DisplayMode, style: &mut ComputedNodeStyle) {
    if reset_deferred_layout_initial(prop, style)
        || reset_layout_initial(prop, default_display, style)
        || reset_paint_initial(prop, style)
    {
        return;
    }
    reset_text_initial(prop, style);
}

fn reset_deferred_layout_initial(prop: &str, style: &mut ComputedNodeStyle) -> bool {
    if prop == "padding" {
        style.layout.explicit_flags.set_padding_explicit(false);
    }
    if !reset_layout_dim_initial(prop, &mut style.layout) {
        return false;
    }
    if let Some(def) = style.deferred.as_deref_mut() {
        reset_deferred_slot(prop, def);
    }
    true
}

fn reset_deferred_slot(prop: &str, def: &mut crate::computed_style::DeferredDims) {
    match prop {
        "width" | "inline-size" => def.width = CssDimValue::Auto,
        "height" | "block-size" => def.height = CssDimValue::Auto,
        "min-width" | "min-inline-size" => def.min_width = CssDimValue::Auto,
        "min-height" | "min-block-size" => def.min_height = CssDimValue::Auto,
        "max-width" | "max-inline-size" => def.max_width = CssDimValue::None,
        "max-height" | "max-block-size" => def.max_height = CssDimValue::None,
        "flex-basis" => def.flex_basis = CssDimValue::Auto,
        "inset" => def.inset = [const { CssDimValue::Auto }; 4],
        "top" | "right" | "bottom" | "left" => def.inset[side_idx(prop)] = CssDimValue::Auto,
        "margin" => def.margin = [const { CssDimValue::Px(0.0) }; 4],
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            def.margin[side_idx(prop)] = CssDimValue::Px(0.0);
        }
        "padding" => def.padding = [const { CssDimValue::Px(0.0) }; 4],
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            def.padding[side_idx(prop)] = CssDimValue::Px(0.0);
        }
        _ => {}
    }
}

fn side_idx(prop: &str) -> usize {
    if prop.ends_with("top") {
        0
    } else if prop.ends_with("right") {
        1
    } else if prop.ends_with("bottom") {
        2
    } else {
        3
    }
}

fn reset_layout_dim_initial(prop: &str, l: &mut krui_style::LayoutStyle) -> bool {
    use krui_style::{Dimension, Edges, InsetEdges};
    match prop {
        "width" | "inline-size" => l.width = Dimension::Auto,
        "height" | "block-size" => l.height = Dimension::Auto,
        "min-width" | "min-inline-size" => l.min_width = Dimension::Auto,
        "min-height" | "min-block-size" => l.min_height = Dimension::Auto,
        "max-width" | "max-inline-size" => l.max_width = Dimension::Auto,
        "max-height" | "max-block-size" => l.max_height = Dimension::Auto,
        "flex-basis" => l.flex_basis = Dimension::Auto,
        "inset" => l.inset = InsetEdges::AUTO,
        "top" => l.inset.top = Dimension::Auto,
        "right" => l.inset.right = Dimension::Auto,
        "bottom" => l.inset.bottom = Dimension::Auto,
        "left" => l.inset.left = Dimension::Auto,
        "margin" => (l.margin, l.margin_dims) = (Edges::ZERO, None),
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            set_edge_zero(&mut l.margin, &mut l.margin_dims, side_idx(prop));
        }
        "padding" => (l.padding, l.padding_dims) = (Edges::ZERO, None),
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            set_edge_zero(&mut l.padding, &mut l.padding_dims, side_idx(prop));
        }
        _ => return false,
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
