//! Scroll-blit (`ScrollShiftHint`) scene overlay, fixed-element, and backdrop safety guards.

use crate::scene::{DrawPrimitive, PaintScene, ScrollShiftHint};
use crate::view_tree::paint_scene::damage_tracker::primitive_bounds_px;
use crate::view_tree::paint_scene::slot_patch::ScrollContainerSlot;
use crate::view_tree::ViewTreeInner;
use krui_layout::LayoutRect;
use krui_style::{Affine2, DamageRect, DisplayMode};

fn has_active_fixed_node(inner: &ViewTreeInner) -> bool {
    inner.dom.fixed_nodes().iter().any(|&fid| {
        inner
            .node(fid)
            .is_some_and(|n| n.alive() && n.style.layout.display != DisplayMode::None)
    })
}

fn clipped_box_px(
    rect: LayoutRect,
    pclip: Option<LayoutRect>,
    scale: f32,
    (phys_w, phys_h): (u32, u32),
    inward: bool,
) -> DamageRect {
    let eff = pclip.map_or(rect, |c| {
        crate::view_tree::clip_shape::intersect_rects(rect, c)
    });
    let (x0, y0) = if inward {
        ((eff.x * scale).ceil(), (eff.y * scale).ceil())
    } else {
        ((eff.x * scale).floor(), (eff.y * scale).floor())
    };
    let (x1, y1) = if inward {
        (
            ((eff.x + eff.width) * scale).floor(),
            ((eff.y + eff.height) * scale).floor(),
        )
    } else {
        (
            ((eff.x + eff.width) * scale).ceil(),
            ((eff.y + eff.height) * scale).ceil(),
        )
    };
    let px0 = (x0.max(0.0) as u32).min(phys_w);
    let py0 = (y0.max(0.0) as u32).min(phys_h);
    let px1 = (x1.max(0.0) as u32).min(phys_w);
    let py1 = (y1.max(0.0) as u32).min(phys_h);
    DamageRect::new(px0, py0, px1.saturating_sub(px0), py1.saturating_sub(py0))
}

fn prim_overlaps_scroll_clip(
    prim: &DrawPrimitive,
    clip: DamageRect,
    scale: f32,
    phys_w: u32,
    phys_h: u32,
) -> bool {
    if let DrawPrimitive::StyledBox {
        rect,
        clip: pclip,
        transform,
        box_shadow: None,
        backdrop_blur_px,
        opacity,
        ..
    } = prim
    {
        if *opacity <= 0.0 {
            return false;
        }
        if *transform == Affine2::IDENTITY && *backdrop_blur_px <= 0.0 {
            let r = clipped_box_px(*rect, *pclip, scale, (phys_w, phys_h), false);
            return !r.is_empty() && r.intersects(clip);
        }
    }
    primitive_bounds_px(prim, scale, phys_w, phys_h)
        .is_some_and(|b| !b.is_empty() && b.intersects(clip))
}

fn prim_is_uniform_solid_covering_clip(
    prim: &DrawPrimitive,
    clip: DamageRect,
    scale: f32,
    phys_w: u32,
    phys_h: u32,
) -> bool {
    let DrawPrimitive::StyledBox {
        rect,
        clip: pclip,
        clip_radius,
        clip_radii,
        transform,
        background_gradient,
        radial_gradient,
        conic_gradient,
        border_width,
        border_radius,
        corner_radii,
        box_shadow,
        backdrop_blur_px,
        ..
    } = prim
    else {
        return false;
    };
    let plain = background_gradient.is_none()
        && radial_gradient.is_none()
        && conic_gradient.is_none()
        && box_shadow.is_none()
        && *backdrop_blur_px <= 0.0
        && *transform == Affine2::IDENTITY
        && *border_width <= 0.0
        && *border_radius <= 0.0
        && *corner_radii == [0.0; 4]
        && *clip_radius <= 0.0
        && *clip_radii == [0.0; 4];
    if !plain {
        return false;
    }
    let b = clipped_box_px(*rect, *pclip, scale, (phys_w, phys_h), true);
    b.x <= clip.x
        && b.y <= clip.y
        && b.x + b.width >= clip.x + clip.width
        && b.y + b.height >= clip.y + clip.height
}

fn scene_layers_safe_for_scroll_shift(
    prev_scene: &PaintScene,
    sc_slot: &ScrollContainerSlot,
    scale: f32,
) -> bool {
    let s = scale.clamp(1.0, 4.0);
    let phys_w = ((prev_scene.width as f32 * s).round() as u32).max(1);
    let phys_h = ((prev_scene.height as f32 * s).round() as u32).max(1);
    let clip = sc_slot.clip_rect_px;
    if sc_slot.prim_end > prev_scene.primitives.len() || sc_slot.prim_start > sc_slot.prim_end {
        return false;
    }
    if prev_scene.primitives[sc_slot.prim_end..]
        .iter()
        .any(|p| prim_overlaps_scroll_clip(p, clip, s, phys_w, phys_h))
    {
        return false;
    }
    if !sc_slot.opaque_solid_bg
        && prev_scene.primitives[..sc_slot.prim_start].iter().any(|p| {
            prim_overlaps_scroll_clip(p, clip, s, phys_w, phys_h)
                && !prim_is_uniform_solid_covering_clip(p, clip, s, phys_w, phys_h)
        })
    {
        return false;
    }
    true
}

fn collect_exposed_scroll_strips(
    clip: DamageRect,
    scrollbar_strip_px: Option<DamageRect>,
    dx_px: i32,
    dy_px: i32,
) -> Vec<DamageRect> {
    let mut rects = Vec::with_capacity(2);
    let aa_pad: u32 = 2;
    if dy_px < 0 {
        let strip_h = (dy_px.unsigned_abs() + aa_pad).min(clip.height);
        rects.push(DamageRect::new(
            clip.x,
            clip.y + clip.height - strip_h,
            clip.width,
            strip_h,
        ));
    } else if dy_px > 0 {
        let strip_h = (dy_px.unsigned_abs() + aa_pad).min(clip.height);
        rects.push(DamageRect::new(clip.x, clip.y, clip.width, strip_h));
    } else if dx_px < 0 {
        let strip_w = (dx_px.unsigned_abs() + aa_pad).min(clip.width);
        rects.push(DamageRect::new(
            clip.x + clip.width - strip_w,
            clip.y,
            strip_w,
            clip.height,
        ));
    } else {
        let strip_w = (dx_px.unsigned_abs() + aa_pad).min(clip.width);
        rects.push(DamageRect::new(clip.x, clip.y, strip_w, clip.height));
    }
    if let Some(sb) = scrollbar_strip_px {
        if !sb.is_empty() {
            rects.push(sb);
            if dx_px != 0 {
                let x0 = (i64::from(sb.x) + i64::from(dx_px)).max(i64::from(clip.x));
                let x1 = (i64::from(sb.x) + i64::from(sb.width) + i64::from(dx_px))
                    .min(i64::from(clip.x) + i64::from(clip.width));
                let y0 = sb.y.max(clip.y);
                let y1 = (sb.y + sb.height).min(clip.y + clip.height);
                if x1 > x0 && y1 > y0 {
                    rects.push(DamageRect::new(x0 as u32, y0, (x1 - x0) as u32, y1 - y0));
                }
            }
        }
    }
    rects
}

fn has_unsafe_scroll_shift_ancestor(
    inner: &ViewTreeInner,
    sc_id: crate::view_tree::NodeId,
) -> bool {
    let max_depth = inner.dom.nodes().len();
    let mut cur = inner.node(sc_id).and_then(|n| n.parent);
    for _ in 0..max_depth {
        let Some(aid) = cur else {
            return false;
        };
        let Some(anc) = inner.node(aid) else {
            return false;
        };
        let ep = inner.active_transition_paint(aid, anc.style.paint);
        let rounded_clip = anc.style.layout.clips_overflow()
            && (ep.border_radius > 0.0 || ep.corner_radii != krui_style::CornerRadii::ZERO);
        let has_affine = ep.effective_affine_for_rect(
            anc.world_rect.x,
            anc.world_rect.y,
            anc.world_rect.width,
            anc.world_rect.height,
        ) != Affine2::IDENTITY;
        let has_3d = ep.standalone_transform.perspective_px.is_some()
            || ep.standalone_transform.preserve_3d
            || crate::view_tree::style_bridge::perspective_geom::planar_has_perspective(
                ep.effective_mat4_for_rect(
                    anc.world_rect.x,
                    anc.world_rect.y,
                    anc.world_rect.width,
                    anc.world_rect.height,
                ),
            );
        if !ep.filter.is_identity()
            || ep.backdrop_blur_px > 0.0
            || ep.opacity < 0.999
            || ep.clip_path.is_some()
            || has_3d
            || has_affine
            || rounded_clip
        {
            return true;
        }
        cur = anc.parent;
    }
    false
}

pub(crate) fn compute_safe_scroll_shift(
    inner: &ViewTreeInner,
    prev_scene: &PaintScene,
    scale: f32,
) -> Option<(ScrollShiftHint, Vec<DamageRect>)> {
    if inner.dirty.has_live_dialogs()
        || !inner.dom.open_popovers().is_empty()
        || inner.interaction.has_select_popup()
        || inner.dirty.tooltip_drawn_last_frame()
        || has_active_fixed_node(inner)
    {
        return None;
    }
    let (sc_id, dx_log, dy_log) = inner.dirty.pending_scroll_shift()?;
    let node = inner.node(sc_id)?;
    if node.has_fixed_or_top_layer_descendant()
        || node.has_unbounded_visual()
        || has_unsafe_scroll_shift_ancestor(inner, sc_id)
    {
        return None;
    }
    let sc_slot = inner.dirty.scroll_slot(sc_id)?;
    if !sc_slot.eligible || !scene_layers_safe_for_scroll_shift(prev_scene, sc_slot, scale) {
        return None;
    }
    let dx_f = dx_log * scale;
    let dy_f = dy_log * scale;
    if (dx_f - dx_f.round()).abs() > 0.05 || (dy_f - dy_f.round()).abs() > 0.05 {
        return None;
    }
    let dx_px = dx_f.round() as i32;
    let dy_px = dy_f.round() as i32;
    if (dx_px == 0) == (dy_px == 0) {
        return None;
    }
    let clip = sc_slot.clip_rect_px;
    if dx_px.unsigned_abs() >= clip.width || dy_px.unsigned_abs() >= clip.height {
        return None;
    }
    let rects = collect_exposed_scroll_strips(clip, sc_slot.scrollbar_strip_px, dx_px, dy_px);
    Some((
        ScrollShiftHint {
            clip_rect_px: clip,
            dx_px,
            dy_px,
        },
        rects,
    ))
}
