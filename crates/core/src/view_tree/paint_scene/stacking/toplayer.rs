//! HTML5 Top-Layer discovery, environment computation, `::backdrop` emission, and painting
//! for active `<dialog open>` and `[popover]` overlays above document Stacking Contexts.

use super::{emit_stacking_context, is_top_layer_node, node_is_scroll_and_clip, StackEnv};
use crate::scene::{DrawPrimitive, PaintScene};
use crate::view_tree::pointer_vars::{backdrop_pseudo_of, is_pseudo_node};
use crate::view_tree::semantics::{is_modal_dialog_open, is_node_semantically_hidden};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{Affine2, DisplayMode, PositionMode};

pub(super) struct TopLayerEntry {
    pub(super) node_id: NodeId,
    pub(super) scroll: (f32, f32),
    pub(super) affine: Affine2,
    pub(super) is_dialog: bool,
}

pub(super) fn collect_top_layer_entries(inner: &ViewTreeInner) -> Vec<TopLayerEntry> {
    let has_dialog = inner.dirty.has_live_dialogs();
    if inner.dom.open_popovers().is_empty() && !has_dialog {
        return Vec::new();
    }
    let mut out = Vec::new();
    if has_dialog {
        for &root_id in inner.dom.roots() {
            scan_dialogs_dom_order(inner, root_id, &mut out);
        }
    }
    for &pid in inner.dom.open_popovers() {
        if is_top_layer_node(inner, pid) {
            let (scroll, affine) = compute_top_layer_env(inner, pid);
            out.push(TopLayerEntry {
                node_id: pid,
                scroll,
                affine,
                is_dialog: false,
            });
        }
    }
    out
}

fn scan_dialogs_dom_order(inner: &ViewTreeInner, id: NodeId, out: &mut Vec<TopLayerEntry>) {
    let Some(n) = inner.node(id).filter(|n| n.alive()) else {
        return;
    };
    if !n.is_anchor()
        && (n.style.layout.display == DisplayMode::None || is_node_semantically_hidden(inner, id))
    {
        return;
    }
    if !n.is_anchor() && !is_pseudo_node(inner, id) && is_modal_dialog_open(inner, id) {
        let (scroll, affine) = compute_top_layer_env(inner, id);
        out.push(TopLayerEntry {
            node_id: id,
            scroll,
            affine,
            is_dialog: true,
        });
    }
    let child_len = n.children.len();
    for i in 0..child_len {
        if let Some(cid) = inner.node(id).and_then(|n| n.children.get(i).copied()) {
            scan_dialogs_dom_order(inner, cid, out);
        }
    }
}

fn compute_top_layer_env(inner: &ViewTreeInner, node_id: NodeId) -> ((f32, f32), Affine2) {
    let mut chain = Vec::new();
    let mut cur = inner.node(node_id).and_then(|n| n.parent);
    while let Some(pid) = cur {
        chain.push(pid);
        cur = inner.node(pid).and_then(|n| n.parent);
    }
    chain.reverse();
    let (mut scroll, mut affine) = ((0.0_f32, 0.0_f32), Affine2::IDENTITY);
    for cid in chain {
        let Some(n) = inner.node(cid) else { break };
        if n.is_anchor() || n.style.layout.display == DisplayMode::Contents {
            continue;
        }
        if n.style.layout.position == PositionMode::Fixed {
            scroll = (0.0, 0.0);
        }
        let rect = LayoutRect {
            x: n.world_rect.x - scroll.0,
            y: n.world_rect.y - scroll.1,
            width: n.world_rect.width,
            height: n.world_rect.height,
        };
        let eff = inner.active_transition_paint(cid, n.style.paint);
        affine = affine * eff.effective_affine_for_rect(rect.x, rect.y, rect.width, rect.height);
        if node_is_scroll_and_clip(&n.style.layout).0 {
            if let Some(sc) = inner.scroll(cid) {
                scroll.0 += sc.scroll_x;
                scroll.1 += sc.scroll_y;
            }
        }
    }
    (scroll, affine)
}

pub(super) fn emit_top_layer_pass(
    inner: &mut ViewTreeInner,
    viewport: (u32, u32),
    scene: &mut PaintScene,
) {
    for entry in collect_top_layer_entries(inner) {
        emit_top_layer_backdrop(inner, &entry, viewport, scene);
        let env = StackEnv::top_layer(entry.scroll, entry.affine);
        emit_stacking_context(inner, entry.node_id, env, true, scene);
    }
}

fn emit_top_layer_backdrop(
    inner: &mut ViewTreeInner,
    entry: &TopLayerEntry,
    viewport: (u32, u32),
    scene: &mut PaintScene,
) {
    let vp = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: viewport.0 as f32,
        height: viewport.1 as f32,
    };
    let custom = backdrop_pseudo_of(inner, entry.node_id).and_then(|bd_id| {
        let bd_node = inner.node(bd_id)?;
        let eff = inner.resolve_transitioned_node_paint(bd_id, bd_node.style.paint);
        let vis = eff.background_color.a > 0
            || eff.background_gradient.is_some()
            || eff.radial_gradient.is_some()
            || eff.conic_gradient.is_some()
            || eff.backdrop_blur_px > 0.5;
        if !vis {
            return None;
        }
        let radial = crate::view_tree::pointer_vars::resolve_radial_gradient_for_node(
            inner, bd_id, vp, &eff,
        );
        let conic =
            crate::view_tree::pointer_vars::resolve_conic_gradient_for_node(inner, bd_id, vp, &eff);
        Some((eff, radial, conic))
    });
    if let Some((eff, radial_gradient, conic_gradient)) = custom {
        push_backdrop_quad(
            BackdropQuadSpec {
                rect: vp,
                opacity: eff.opacity,
                background_color: eff.background_color,
                background_gradient: eff.background_gradient,
                radial_gradient,
                conic_gradient,
                border_color: eff.border_color,
                border_width: eff.border_width,
                backdrop_blur_px: eff.backdrop_blur_px,
            },
            scene,
        );
    }
}

struct BackdropQuadSpec {
    rect: LayoutRect,
    opacity: f32,
    background_color: krui_style::Color,
    background_gradient: Option<krui_style::LinearGradient>,
    radial_gradient: Option<crate::scene::ResolvedRadialGradient>,
    conic_gradient: Option<crate::scene::ResolvedConicGradient>,
    border_color: krui_style::Color,
    border_width: f32,
    backdrop_blur_px: f32,
}

fn push_backdrop_quad(spec: BackdropQuadSpec, scene: &mut PaintScene) {
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: spec.rect,
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: spec.opacity,
        background_color: spec.background_color,
        background_gradient: spec.background_gradient,
        radial_gradient: spec.radial_gradient,
        conic_gradient: spec.conic_gradient,
        border_color: spec.border_color,
        border_width: spec.border_width,
        border_radius: 0.0,
        corner_radii: [0.0; 4],
        box_shadow: None,
        backdrop_blur_px: spec.backdrop_blur_px.max(0.0),
    });
}
