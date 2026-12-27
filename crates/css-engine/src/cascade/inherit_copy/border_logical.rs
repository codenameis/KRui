//! Physical and logical border, border-radius, margin, padding, and inset inheritance helpers.

use crate::calc_expr::CssDimValue;
use crate::computed_style::ComputedNodeStyle;
use krui_style::TextDirection;

pub(super) fn side_idx(prop: &str) -> usize {
    if prop.contains("top") {
        0
    } else if prop.contains("right") {
        1
    } else if prop.contains("bottom") {
        2
    } else {
        3
    }
}

#[inline]
pub(super) fn copy_mask_bit(dst: &mut u8, src: u8, bit: u8) {
    if (src & bit) != 0 {
        *dst |= bit;
    } else {
        *dst &= !bit;
    }
}

pub(super) fn src_inset_dim(src: &ComputedNodeStyle, idx: usize) -> CssDimValue {
    src.deferred.as_deref().map_or_else(
        || {
            let d = match idx {
                0 => src.layout.inset.top,
                1 => src.layout.inset.right,
                2 => src.layout.inset.bottom,
                _ => src.layout.inset.left,
            };
            CssDimValue::from_krui_dimension(d)
        },
        |def| def.inset[idx].clone(),
    )
}

fn logical_side_mask(suffix: &str, rtl: bool) -> Option<u8> {
    Some(match suffix {
        "inline" => 0x0A,
        "block" => 0x05,
        "inline-start" if rtl => 0x02,
        "inline-start" => 0x08,
        "inline-end" if rtl => 0x08,
        "inline-end" => 0x02,
        "block-start" => 0x01,
        "block-end" => 0x04,
        _ => return None,
    })
}

fn copy_logical_box_edges(
    prop: &str,
    src: &ComputedNodeStyle,
    dst: &mut ComputedNodeStyle,
) -> bool {
    let rtl = matches!(dst.text.direction, TextDirection::Rtl);
    if let Some(mask) = prop
        .strip_prefix("margin-")
        .and_then(|s| logical_side_mask(s, rtl))
    {
        let sm = src.inherited_margin_dims();
        let dm = &mut dst.deferred_mut().margin;
        for i in 0..4 {
            if (mask & (1_u8 << i)) != 0 {
                dm[i] = sm[i].clone();
            }
        }
        return true;
    }
    if let Some(mask) = prop
        .strip_prefix("padding-")
        .and_then(|s| logical_side_mask(s, rtl))
    {
        let sp = src.inherited_padding_dims();
        let dp = &mut dst.deferred_mut().padding;
        for i in 0..4 {
            if (mask & (1_u8 << i)) != 0 {
                dp[i] = sp[i].clone();
            }
        }
        return true;
    }
    if let Some(mask) = prop
        .strip_prefix("inset-")
        .and_then(|s| logical_side_mask(s, rtl))
    {
        let si = [
            src_inset_dim(src, 0),
            src_inset_dim(src, 1),
            src_inset_dim(src, 2),
            src_inset_dim(src, 3),
        ];
        let di = &mut dst.deferred_mut().inset;
        for i in 0..4 {
            if (mask & (1_u8 << i)) != 0 {
                di[i] = si[i].clone();
            }
        }
        return true;
    }
    false
}

pub(super) fn copy_border_or_logical_prop(
    prop: &str,
    src: &ComputedNodeStyle,
    dst: &mut ComputedNodeStyle,
) -> bool {
    if copy_logical_box_edges(prop, src, dst) {
        return true;
    }
    let rtl = matches!(dst.text.direction, TextDirection::Rtl);
    if copy_border_radius_prop(prop, src, dst, rtl) {
        return true;
    }
    let prop = crate::cascade::reverts::canonical_physical_prop(prop, rtl).unwrap_or(prop);
    match prop {
        "border" => copy_border_mask(0x0F, src, dst),
        "border-top" | "border-block-start" => copy_border_mask(0x01, src, dst),
        "border-right" => copy_border_mask(0x02, src, dst),
        "border-bottom" | "border-block-end" => copy_border_mask(0x04, src, dst),
        "border-left" => copy_border_mask(0x08, src, dst),
        "border-inline" => copy_border_mask(0x0A, src, dst),
        "border-block" => copy_border_mask(0x05, src, dst),
        "border-inline-start" => copy_border_mask(if rtl { 0x02 } else { 0x08 }, src, dst),
        "border-inline-end" => copy_border_mask(if rtl { 0x08 } else { 0x02 }, src, dst),
        "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color"
        | "border-top-width"
        | "border-right-width"
        | "border-bottom-width"
        | "border-left-width"
        | "border-top-style"
        | "border-right-style"
        | "border-bottom-style"
        | "border-left-style" => copy_border_side_prop(prop, src, dst),
        _ => return false,
    }
    true
}

fn copy_border_radius_prop(
    prop: &str,
    src: &ComputedNodeStyle,
    dst: &mut ComputedNodeStyle,
    rtl: bool,
) -> bool {
    match prop {
        "border-radius" => {
            dst.paint.border_radius = src.paint.border_radius;
            dst.paint.corner_radii = src.paint.corner_radii;
            dst.paint.corner_radii_pct_mask = src.paint.corner_radii_pct_mask;
        }
        "border-top-left-radius" => {
            dst.paint.corner_radii.top_left = src.paint.corner_radii.top_left;
            copy_corner_pct_and_max(dst, src, 0x01);
        }
        "border-top-right-radius" => {
            dst.paint.corner_radii.top_right = src.paint.corner_radii.top_right;
            copy_corner_pct_and_max(dst, src, 0x02);
        }
        "border-bottom-right-radius" => {
            dst.paint.corner_radii.bottom_right = src.paint.corner_radii.bottom_right;
            copy_corner_pct_and_max(dst, src, 0x04);
        }
        "border-bottom-left-radius" => {
            dst.paint.corner_radii.bottom_left = src.paint.corner_radii.bottom_left;
            copy_corner_pct_and_max(dst, src, 0x08);
        }
        "border-start-start-radius"
        | "border-start-end-radius"
        | "border-end-end-radius"
        | "border-end-start-radius" => {
            if let Some(idx) = crate::prop_paint::borders::logical_corner_index(prop, rtl) {
                let (dst_r, src_r) = match idx {
                    0 => (
                        &mut dst.paint.corner_radii.top_left,
                        src.paint.corner_radii.top_left,
                    ),
                    1 => (
                        &mut dst.paint.corner_radii.top_right,
                        src.paint.corner_radii.top_right,
                    ),
                    2 => (
                        &mut dst.paint.corner_radii.bottom_right,
                        src.paint.corner_radii.bottom_right,
                    ),
                    _ => (
                        &mut dst.paint.corner_radii.bottom_left,
                        src.paint.corner_radii.bottom_left,
                    ),
                };
                *dst_r = src_r;
                copy_corner_pct_and_max(dst, src, 1_u8 << idx);
            }
        }
        _ => return false,
    }
    true
}

fn copy_corner_pct_and_max(dst: &mut ComputedNodeStyle, src: &ComputedNodeStyle, bit: u8) {
    copy_mask_bit(
        &mut dst.paint.corner_radii_pct_mask,
        src.paint.corner_radii_pct_mask,
        bit,
    );
    dst.paint.border_radius = if dst.paint.corner_radii_pct_mask == 0 {
        dst.paint.corner_radii.max_radius()
    } else {
        0.0
    };
}

pub(super) fn copy_border_width_all(src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
    for s in 0..4 {
        copy_border_side_width(s, src, dst);
    }
}

pub(super) fn copy_border_color_all(src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
    for s in 0..4 {
        copy_border_side_color(s, src, dst);
    }
}

fn copy_border_mask(mask: u8, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
    for s in 0..4 {
        if (mask & (1_u8 << s)) == 0 {
            continue;
        }
        copy_border_side_width(s, src, dst);
        copy_border_side_style(s, src, dst);
        copy_border_side_color(s, src, dst);
    }
}

fn copy_border_side_prop(prop: &str, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
    let s = side_idx(prop);
    if prop.ends_with("-color") {
        copy_border_side_color(s, src, dst);
    } else if prop.ends_with("-style") {
        copy_border_side_style(s, src, dst);
    } else {
        copy_border_side_width(s, src, dst);
    }
}

fn copy_border_side_color(s: usize, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
    let col = if (src.border_color_explicit_mask & (1_u8 << s)) == 0
        && src.paint.border_style_mask == 0
    {
        src.paint.text_color
    } else {
        src.paint
            .border_side_colors
            .map_or(src.paint.border_color, |arr| arr[s])
    };
    let mut dst_sides = dst
        .paint
        .border_side_colors
        .unwrap_or([dst.paint.border_color; 4]);
    dst_sides[s] = col;
    dst.paint.border_color = dst_sides[0];
    dst.paint.border_side_colors = Some(dst_sides);
    dst.border_color_explicit_mask |= 1_u8 << s;
}

fn copy_border_side_style(s: usize, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
    let bit = 1_u8 << s;
    let mut paint_mask = dst.paint.border_style_mask;
    copy_mask_bit(&mut paint_mask, src.paint.border_style_mask, bit);
    let _ = dst.paint.set_border_style_mask(paint_mask);
    copy_mask_bit(
        &mut dst.layout.border_style_mask,
        src.layout.border_style_mask,
        bit,
    );
}

fn copy_border_side_width(s: usize, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
    let src_e = src.paint.effective_border_edges(&src.layout);
    let mut dst_e = dst.layout.raw_border_edges();
    match s {
        0 => dst_e.top = src_e.top,
        1 => dst_e.right = src_e.right,
        2 => dst_e.bottom = src_e.bottom,
        _ => dst_e.left = src_e.left,
    }
    dst.layout.border_edges = Some(dst_e);
    dst.layout.border_width = dst_e.top.max(dst_e.right).max(dst_e.bottom).max(dst_e.left);
    let _ = dst.paint.set_raw_border_width(dst.layout.border_width);
}
