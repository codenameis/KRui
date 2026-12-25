//! Base box, outer/inset shadows, outline ring, and scrollbar thumb primitive emission.

use super::has_non_uniform_per_side_border;
use crate::scene::{DrawPrimitive, PaintScene};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::paint::{push_flat_box, FlatBoxSpec, NodePaintFrame};
use crate::view_tree::scroll::{compute_scrollbar_geometry, SCROLLBAR_THUMB_OPACITY_FACTOR};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color};

pub(super) fn emit_outline_layer(f: &NodePaintFrame, corners: [f32; 4], scene: &mut PaintScene) {
    let (world_rect, clip, transform, opacity, p) = (
        f.world_rect,
        f.clip,
        f.effective_transform,
        f.effective_opacity,
        &f.effective_paint,
    );
    if p.outline_width <= 0.0 || p.outline_color.a == 0 {
        return;
    }
    let expand = p.outline_offset + p.outline_width;
    let rw = world_rect.width + 2.0 * expand;
    let rh = world_rect.height + 2.0 * expand;
    if rw <= 0.5 || rh <= 0.5 {
        return;
    }
    let radius = if p.border_radius > 0.0 {
        (p.border_radius + expand).max(0.0)
    } else {
        0.0
    };
    let expanded_corners = corners.map(|c| if c > 0.0 { (c + expand).max(0.0) } else { 0.0 });
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: LayoutRect {
            x: world_rect.x - expand,
            y: world_rect.y - expand,
            width: rw,
            height: rh,
        },
        clip: clip.rect,
        clip_radius: clip.max_radius(),
        clip_radii: clip.radii,
        transform,
        opacity,
        background_color: Color::TRANSPARENT,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: p.outline_color,
        border_width: p.outline_width,
        border_radius: radius,
        corner_radii: expanded_corners,
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
}

fn split_stack_base_shadow(
    stack: &[krui_style::BoxShadow],
    has_base: bool,
) -> (Option<usize>, Option<usize>, Option<krui_style::BoxShadow>) {
    if !has_base || stack.is_empty() {
        return (None, None, None);
    }
    if let Some(oi) = stack.iter().position(|s| !s.inset && s.color.a > 0) {
        return (Some(oi), None, Some(stack[oi]));
    }
    if let Some(ii) = stack.iter().rposition(|s| s.color.a > 0) {
        return (None, Some(ii), Some(stack[ii]));
    }
    (None, None, None)
}

/// Emits outer shadows, base styled box, and inset shadows onto `scene`.
pub(in crate::view_tree::paint_scene) fn emit_base_and_shadow_boxes(
    f: &NodePaintFrame,
    has_base_visuals: bool,
    scene: &mut PaintScene,
) {
    let corners = f
        .effective_paint
        .resolve_corner_radii(f.world_rect.width, f.world_rect.height);
    let max_corner_r = corners.into_iter().fold(0.0_f32, f32::max);
    let background_gradient = f.effective_paint.background_gradient.map(|mut lg| {
        if !lg.extra_stops.is_empty() {
            let rad = lg.angle_deg.to_radians();
            let span_px = (f.world_rect.width * rad.sin().abs()
                + f.world_rect.height * rad.cos().abs())
            .max(1.0);
            let (resolved, pos3) = lg.extra_stops.resolve_for_span(span_px);
            lg.extra_stops = resolved;
            if let Some(p) = pos3 {
                lg.stop_positions = p;
            }
        }
        lg
    });
    let per_side = has_non_uniform_per_side_border(&f.effective_paint, &f.layout);
    let stack = f.effective_paint.shadow_stack.as_slice();
    let has_stack = !stack.is_empty();
    let (skip_outer, skip_inset, stack_base_sh) = split_stack_base_shadow(stack, has_base_visuals);
    if has_stack {
        for (i, &sh) in stack.iter().enumerate().rev() {
            if !sh.inset && sh.color.a > 0 && Some(i) != skip_outer {
                push_shadow_only_box(f, corners, sh, scene);
            }
        }
    } else if let Some(sec) = f.effective_paint.secondary_shadow.filter(|s| !s.inset) {
        push_shadow_only_box(f, corners, sec, scene);
    }
    if has_base_visuals {
        let eff_edges = f.effective_paint.effective_border_edges(&f.layout);
        let (bw, bc) = if per_side || eff_edges.top <= 0.0 {
            (0.0, Color::TRANSPARENT)
        } else {
            (
                eff_edges.top,
                f.effective_paint
                    .border_side_colors
                    .map_or(f.effective_paint.border_color, |c| c[0]),
            )
        };
        scene.primitives.push(DrawPrimitive::StyledBox {
            rect: f.world_rect,
            clip: f.clip.rect,
            clip_radius: f.clip.max_radius(),
            clip_radii: f.clip.radii,
            transform: f.effective_transform,
            opacity: f.effective_opacity,
            background_color: f.effective_paint.background_color,
            background_gradient,
            radial_gradient: f.radial_gradient,
            conic_gradient: f.conic_gradient,
            border_color: bc,
            border_width: bw,
            border_radius: max_corner_r,
            corner_radii: corners,
            box_shadow: if has_stack {
                stack_base_sh
            } else {
                f.effective_paint.box_shadow
            },
            backdrop_blur_px: f.effective_paint.backdrop_blur_px.max(0.0),
        });
    }
    if has_stack {
        for (i, &sh) in stack.iter().enumerate().rev() {
            if sh.inset && sh.color.a > 0 && Some(i) != skip_inset {
                push_shadow_only_box(f, corners, sh, scene);
            }
        }
    } else if let Some(sec) = f.effective_paint.secondary_shadow.filter(|s| s.inset) {
        push_shadow_only_box(f, corners, sec, scene);
    }
}

fn push_shadow_only_box(
    f: &NodePaintFrame,
    corners: [f32; 4],
    shadow: krui_style::BoxShadow,
    scene: &mut PaintScene,
) {
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: f.world_rect,
        clip: f.clip.rect,
        clip_radius: f.clip.max_radius(),
        clip_radii: f.clip.radii,
        transform: f.effective_transform,
        opacity: f.effective_opacity,
        background_color: Color::TRANSPARENT,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: f.effective_paint.border_radius,
        corner_radii: corners,
        box_shadow: Some(shadow),
        backdrop_blur_px: 0.0,
    });
}

pub(crate) struct ScrollbarThumbSpec {
    pub(crate) world_rect: LayoutRect,
    pub(crate) scroll_y: f32,
    pub(crate) max_scroll_y: f32,
    pub(crate) clip: ClipState,
    pub(crate) effective_transform: Affine2,
    pub(crate) effective_opacity: f32,
    pub(crate) scrollbar_width: krui_style::ScrollbarWidth,
    pub(crate) scrollbar_color: Option<(Color, Color)>,
}

pub(crate) fn emit_scrollbar_thumb(scene: &mut PaintScene, spec: ScrollbarThumbSpec) {
    let ScrollbarThumbSpec {
        world_rect,
        scroll_y,
        max_scroll_y,
        clip,
        effective_transform,
        effective_opacity,
        scrollbar_width,
        scrollbar_color,
    } = spec;
    let Some(geom) =
        compute_scrollbar_geometry(world_rect, scroll_y, max_scroll_y, scrollbar_width)
    else {
        return;
    };
    if let Some((thumb_col, track_col)) = scrollbar_color {
        if track_col.a > 0 {
            push_flat_box(
                scene,
                FlatBoxSpec {
                    rect: geom.track_rect,
                    clip,
                    transform: effective_transform,
                    opacity: effective_opacity,
                    color: track_col,
                    border_radius: geom.thumb_radius,
                },
            );
        }
        push_flat_box(
            scene,
            FlatBoxSpec {
                rect: geom.thumb_rect,
                clip,
                transform: effective_transform,
                opacity: effective_opacity,
                color: thumb_col,
                border_radius: geom.thumb_radius,
            },
        );
        return;
    }
    push_flat_box(
        scene,
        FlatBoxSpec {
            rect: geom.thumb_rect,
            clip,
            transform: effective_transform,
            opacity: effective_opacity * SCROLLBAR_THUMB_OPACITY_FACTOR,
            color: krui_style::UA_SCROLLBAR_THUMB_COLOR,
            border_radius: geom.thumb_radius,
        },
    );
}
