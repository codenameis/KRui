//! Rounded-corner SDF hit-test containment, clip-shape point checks, and layout rect propagation.

use crate::view_tree::clip_shape::{compute_padding_box_clip, normalize_radii_4_core, ClipState};
use krui_layout::LayoutRect;
use krui_style::{Affine2, LayoutStyle, PaintStyle};

/// Returns `true` when `pt` falls inside the padding box clip rect when `clips_self` is active.
pub(crate) fn point_inside_node_clip_pad(
    pt: (f32, f32),
    clips_self: bool,
    world_rect: LayoutRect,
    eff_paint: &PaintStyle,
    layout: &LayoutStyle,
    eff_transform: Affine2,
) -> bool {
    if !clips_self {
        return true;
    }
    let (pad_rect, pad_radii) = compute_padding_box_clip(world_rect, eff_paint, layout);
    let Some(inv) = eff_transform.inverse() else {
        return false;
    };
    let (lx, ly) = inv.transform_point(pt.0, pt.1);
    point_inside_rounded_rect(lx, ly, pad_rect, pad_radii)
}

/// Returns `true` when local coordinate `(px, py)` lies inside `rect` including its 4 rounded corners.
pub(crate) fn point_inside_rounded_rect(
    px: f32,
    py: f32,
    rect: LayoutRect,
    radii: [f32; 4],
) -> bool {
    if !rect.contains(px, py) {
        return false;
    }
    if radii == [0.0; 4] {
        return true;
    }
    let nr = normalize_radii_4_core(rect.width, rect.height, radii);
    let lx = px - rect.x;
    let ly = py - rect.y;
    let w = rect.width;
    let h = rect.height;
    let (r, cx, cy) = if lx < nr[0] && ly < nr[0] {
        (nr[0], nr[0], nr[0])
    } else if lx > w - nr[1] && ly < nr[1] {
        (nr[1], w - nr[1], nr[1])
    } else if lx > w - nr[2] && ly > h - nr[2] {
        (nr[2], w - nr[2], h - nr[2])
    } else if lx < nr[3] && ly > h - nr[3] {
        (nr[3], nr[3], h - nr[3])
    } else {
        return true;
    };
    (lx - cx).hypot(ly - cy) <= r + 1e-3
}

/// Returns `true` when screen coordinate `(x, y)` lies inside `clip`'s rounded padding-box bounds.
#[inline]
pub(crate) fn point_inside_clip(x: f32, y: f32, clip: ClipState) -> bool {
    let Some(rect) = clip.rect else {
        return true;
    };
    point_inside_rounded_rect(x, y, rect, clip.radii)
}
