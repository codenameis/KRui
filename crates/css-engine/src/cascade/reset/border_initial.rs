//! Border and outline W3C initial-value reset helpers for `cascade::reset`.

use crate::computed_style::ComputedNodeStyle;
use krui_style::{Color, CornerRadii, TextDirection};

pub(super) fn reset_border_or_outline_initial(prop: &str, style: &mut ComputedNodeStyle) -> bool {
    let rtl = matches!(style.text.direction, TextDirection::Rtl);
    if reset_border_radius_or_outline_initial(prop, style, rtl) {
        return true;
    }
    let prop = crate::cascade::reverts::canonical_physical_prop(prop, rtl).unwrap_or(prop);
    match prop {
        "border" => {
            style.layout.border_width = 0.0;
            style.layout.border_edges = None;
            style.layout.border_style_mask = 0;
            style.paint.raw_border_width = 0.0;
            style.paint.border_width = 0.0;
            style.paint.border_style_mask = 0;
            style.paint.border_color = Color::TRANSPARENT;
            style.paint.border_side_colors = None;
            style.border_color_explicit_mask = 0;
        }
        "border-top" | "border-block-start" => reset_border_side_mask(0x01, style),
        "border-right" => reset_border_side_mask(0x02, style),
        "border-bottom" | "border-block-end" => reset_border_side_mask(0x04, style),
        "border-left" => reset_border_side_mask(0x08, style),
        "border-inline" => reset_border_side_mask(0x0A, style),
        "border-block" => reset_border_side_mask(0x05, style),
        "border-inline-start" => reset_border_side_mask(if rtl { 0x02 } else { 0x08 }, style),
        "border-inline-end" => reset_border_side_mask(if rtl { 0x08 } else { 0x02 }, style),
        "border-width" => {
            style.layout.border_width = 0.0;
            style.layout.border_edges = None;
            style.paint.set_raw_border_width(0.0);
        }
        "border-style" => {
            let _ = style.paint.set_border_style_mask(0);
            style.layout.border_style_mask = 0;
        }
        "border-color" => {
            style.paint.border_color = Color::TRANSPARENT;
            style.paint.border_side_colors = None;
            style.border_color_explicit_mask = 0;
        }
        "border-top-width" => reset_side_width(0, style),
        "border-right-width" => reset_side_width(1, style),
        "border-bottom-width" => reset_side_width(2, style),
        "border-left-width" => reset_side_width(3, style),
        "border-top-style" => reset_side_style(0, style),
        "border-right-style" => reset_side_style(1, style),
        "border-bottom-style" => reset_side_style(2, style),
        "border-left-style" => reset_side_style(3, style),
        "border-top-color" => reset_side_color(0, style),
        "border-right-color" => reset_side_color(1, style),
        "border-bottom-color" => reset_side_color(2, style),
        "border-left-color" => reset_side_color(3, style),
        _ => return false,
    }
    true
}

fn reset_border_radius_or_outline_initial(
    prop: &str,
    style: &mut ComputedNodeStyle,
    rtl: bool,
) -> bool {
    match prop {
        "border-radius" => {
            style.paint.border_radius = 0.0;
            style.paint.corner_radii = CornerRadii::ZERO;
            style.paint.corner_radii_pct_mask = 0;
        }
        "border-top-left-radius" => reset_corner_radius(0, style),
        "border-top-right-radius" => reset_corner_radius(1, style),
        "border-bottom-right-radius" => reset_corner_radius(2, style),
        "border-bottom-left-radius" => reset_corner_radius(3, style),
        "border-start-start-radius"
        | "border-start-end-radius"
        | "border-end-end-radius"
        | "border-end-start-radius" => {
            if let Some(idx) = crate::prop_paint::borders::logical_corner_index(prop, rtl) {
                reset_corner_radius(idx, style);
            }
        }
        "outline" => {
            style.outline_meta = crate::prop_paint::borders::OutlineMeta::default();
            style.paint.outline_width = 0.0;
            style.paint.outline_offset = 0.0;
            style.paint.outline_color = Color::TRANSPARENT;
        }
        "outline-width" => {
            style.outline_meta.raw_width = None;
            style.paint.outline_width = style.outline_meta.effective_width();
        }
        "outline-style" => {
            style.outline_meta.style = crate::prop_paint::borders::OutlineLineMode::None;
            style.paint.outline_width = style.outline_meta.effective_width();
        }
        "outline-color" => style.paint.outline_color = Color::TRANSPARENT,
        "outline-offset" => style.paint.outline_offset = 0.0,
        _ => return false,
    }
    true
}

fn reset_border_side_mask(mask: u8, style: &mut ComputedNodeStyle) {
    for side in 0..4 {
        if (mask & (1_u8 << side)) != 0 {
            reset_side_width(side, style);
            reset_side_style(side, style);
            reset_side_color(side, style);
        }
    }
}

fn reset_corner_radius(corner: usize, style: &mut ComputedNodeStyle) {
    match corner {
        0 => style.paint.corner_radii.top_left = 0.0,
        1 => style.paint.corner_radii.top_right = 0.0,
        2 => style.paint.corner_radii.bottom_right = 0.0,
        _ => style.paint.corner_radii.bottom_left = 0.0,
    }
    style.paint.corner_radii_pct_mask &= !(1_u8 << corner);
    style.paint.border_radius = if style.paint.corner_radii_pct_mask == 0 {
        style.paint.corner_radii.max_radius()
    } else {
        0.0
    };
}

fn reset_side_style(side: usize, style: &mut ComputedNodeStyle) {
    let next = style.layout.border_style_mask & !(1_u8 << side);
    style.layout.border_style_mask = next;
    let _ = style.paint.set_border_style_mask(next);
}

fn reset_side_color(side: usize, style: &mut ComputedNodeStyle) {
    style.border_color_explicit_mask &= !(1_u8 << side);
    if let Some(mut sides) = style.paint.border_side_colors {
        sides[side] = Color::TRANSPARENT;
        style.paint.border_side_colors = Some(sides);
    } else if style.border_color_explicit_mask == 0 {
        style.paint.border_color = Color::TRANSPARENT;
    }
}

fn reset_side_width(side: usize, style: &mut ComputedNodeStyle) {
    let mut edges = style.layout.raw_border_edges();
    match side {
        0 => edges.top = 0.0,
        1 => edges.right = 0.0,
        2 => edges.bottom = 0.0,
        _ => edges.left = 0.0,
    }
    style.layout.border_edges = Some(edges);
    style.layout.border_width = edges.top.max(edges.right).max(edges.bottom).max(edges.left);
    let _ = style.paint.set_raw_border_width(style.layout.border_width);
}
