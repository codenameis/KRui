//! HTML5 Top-Layer discovery, environment computation, `::backdrop` emission, and painting
//! for active `<dialog open>` and `[popover]` overlays above document Stacking Contexts.

use super::{StackEnv, emit_stacking_context};
use crate::view_tree::ViewTreeInner;
use crate::view_tree::pointer_vars::backdrop_pseudo_of;
use crate::view_tree::style_bridge::stacking_env::{TopLayerEntry, collect_top_layer_entries};
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::Affine2;
use krui_style::LayoutRect;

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
            || (eff.backdrop_blur_px.is_finite() && eff.backdrop_blur_px > 0.5);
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
    radial_gradient: Option<krui_scene::ResolvedRadialGradient>,
    conic_gradient: Option<krui_scene::ResolvedConicGradient>,
    border_color: krui_style::Color,
    border_width: f32,
    backdrop_blur_px: f32,
}

fn push_backdrop_quad(spec: BackdropQuadSpec, scene: &mut PaintScene) {
    let fx = krui_scene::BoxEffects {
        background_gradient: spec.background_gradient,
        radial_gradient: spec.radial_gradient,
        conic_gradient: spec.conic_gradient,
        box_shadow: None,
        backdrop_blur_px: spec.backdrop_blur_px.max(0.0),
    };
    let effects = (!fx.is_empty()).then(|| std::sync::Arc::new(fx));
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: spec.rect,
        clip: None,
        transform: Affine2::IDENTITY,
        opacity: spec.opacity,
        background_color: spec.background_color,
        border_color: spec.border_color,
        border_width: spec.border_width,
        corner_radii: [0.0; 4],
        effects,
    });
}
