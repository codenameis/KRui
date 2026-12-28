//! `<canvas>` 2D command recording, media (`<img>`/`<svg>`) scene emission, and control indicators.

use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::content_box::content_box_rect;
use crate::view_tree::controls::{
    emit_control_indicator_primitives, ControlIndicatorCtx, IndicatorLayer,
};
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color, LayoutStyle, PaintStyle};
use krui_ui_types::{
    compute_object_fit_placement, CanvasCommand, CanvasContext2D, CanvasDraw, CanvasRedrawMode,
    Size,
};
use std::sync::Arc;

/// Evaluates dirty or per-frame `<canvas>` callbacks outside `ViewTreeInner`'s `RefCell` borrow
/// so user draw callbacks can safely read `ViewTree` queries without `BorrowMutError`.
pub(crate) fn refresh_dirty_canvases(tree: &ViewTree) {
    let pending: Vec<(NodeId, CanvasDraw, Option<krui_signals::Effect>, Size)> = {
        let inner = tree.inner.borrow();
        inner
            .dom
            .sparse()
            .canvases
            .iter()
            .filter(|(_, cv)| cv.canvas_mode == CanvasRedrawMode::PerFrame || cv.canvas_dirty)
            .filter_map(|(&nid, cv)| {
                let node = inner.node(nid)?;
                if node.is_visibility_hidden()
                    || node.style.layout.display == krui_style::DisplayMode::None
                    || crate::view_tree::semantics::is_node_semantically_hidden(&inner, nid)
                    || crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(
                        &inner, nid,
                    )
                {
                    return None;
                }
                let mut cur = node.parent;
                while let Some(aid) = cur {
                    let anc = inner.node(aid)?;
                    if !anc.alive()
                        || anc.style.layout.display == krui_style::DisplayMode::None
                        || crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(
                            &inner, aid,
                        )
                    {
                        return None;
                    }
                    cur = anc.parent;
                }
                let cb = cv.canvas_callback.clone()?;
                Some((
                    nid,
                    cb,
                    cv.canvas_watcher,
                    Size::new(node.world_rect.width, node.world_rect.height),
                ))
            })
            .collect()
    };
    for (nid, cb, watcher, size) in pending {
        let mut ctx = CanvasContext2D::with_size(size.width, size.height);
        match watcher {
            Some(w) => w.run_tracked(|| cb.draw(&mut ctx, size)),
            None => cb.draw(&mut ctx, size),
        }
        let cmds: Arc<[CanvasCommand]> = Arc::from(ctx.into_commands());
        let mut inner = tree.inner.borrow_mut();
        if inner.node(nid).is_some() {
            if let Some(cv) = inner.dom.sparse_mut().canvases.get_mut(&nid) {
                cv.canvas_commands = cmds;
                cv.canvas_dirty = false;
            }
            inner.mark_node_paint_only_dirty(nid);
        }
    }
}

pub(crate) fn emit_node_canvas_primitives(
    inner: &mut ViewTreeInner,
    f: &crate::view_tree::paint::NodePaintFrame,
    scene: &mut PaintScene,
) {
    if inner.node(f.node_id).is_none() {
        return;
    }
    crate::view_tree::paint_scene::paint_canvas_rich::emit_canvas_commands_to_scene(
        inner,
        f.node_id,
        crate::view_tree::paint_scene::paint_canvas_rich::CanvasPaintTarget {
            world_rect: f.world_rect,
            clip: f.clip,
            transform: f.effective_transform,
            opacity: f.effective_opacity,
        },
        scene,
    );
}

pub(crate) struct NodeMediaEmitSpec<'a> {
    pub(crate) node_id: NodeId,
    pub(crate) layout: &'a LayoutStyle,
    pub(crate) world_rect: LayoutRect,
    pub(crate) clip: ClipState,
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
    pub(crate) eff_paint: &'a PaintStyle,
}

struct NodeSvgEmitSpec {
    node_id: NodeId,
    content_box: LayoutRect,
    clip: ClipState,
    transform: Affine2,
    opacity: f32,
    fg: Color,
}

/// Emits `DrawPrimitive::Image` and/or `DrawPrimitive::CanvasBatch` for `<img>`, `ExternalTexture`, and `<svg>`.
pub(crate) fn emit_node_media_primitives(
    inner: &mut ViewTreeInner,
    spec: NodeMediaEmitSpec<'_>,
    scene: &mut PaintScene,
) {
    let NodeMediaEmitSpec {
        node_id,
        layout,
        world_rect,
        clip,
        transform: tf,
        opacity: op,
        eff_paint,
    } = spec;
    let content_box = content_box_rect(world_rect, layout);
    if content_box.width <= 0.0 || content_box.height <= 0.0 {
        return;
    }
    let image_source = inner
        .media(node_id)
        .and_then(|m| m.image_source.as_ref().cloned());
    if let Some(source) = image_source {
        let (sw, sh) = source.intrinsic_dimensions();
        let (dest_rect, uv_rect) =
            compute_object_fit_placement(content_box, sw as f32, sh as f32, eff_paint.object_fit);
        let img_radii = eff_paint.resolve_corner_radii(dest_rect.width, dest_rect.height);
        let max_img_radius = img_radii.into_iter().fold(0.0_f32, f32::max);
        scene.primitives.push(DrawPrimitive::Image {
            rect: dest_rect,
            uv_rect,
            clip: clip.rect,
            clip_radius: clip.max_radius(),
            clip_radii: clip.radii,
            transform: tf,
            opacity: op,
            border_radius: max_img_radius,
            source,
        });
    }
    emit_node_svg_commands(
        inner,
        NodeSvgEmitSpec {
            node_id,
            content_box,
            clip,
            transform: tf,
            opacity: op,
            fg: eff_paint.text_color,
        },
        scene,
    );
}

fn emit_node_svg_commands(
    inner: &mut ViewTreeInner,
    spec: NodeSvgEmitSpec,
    scene: &mut PaintScene,
) {
    let NodeSvgEmitSpec {
        node_id,
        content_box,
        clip,
        transform: tf,
        opacity: op,
        fg,
    } = spec;
    let commands = {
        let Some(media) = inner.dom.sparse_mut().media.get_mut(&node_id) else {
            return;
        };
        let Some(svg) = media.svg_template.as_ref() else {
            return;
        };
        let qw = (content_box.width.max(0.0) * 100.0).round() as u32;
        let qh = (content_box.height.max(0.0) * 100.0).round() as u32;
        let cache_hit = media
            .svg_cached
            .as_ref()
            .filter(|(cw, ch, cc, _)| *cw == qw && *ch == qh && *cc == fg)
            .map(|(_, _, _, cmds)| cmds.clone());
        match cache_hit {
            Some(cmds) => cmds,
            None => {
                let cmds: Arc<[CanvasCommand]> = Arc::from(svg.to_canvas_commands(content_box, fg));
                media.svg_cached = Some((qw, qh, fg, cmds.clone()));
                cmds
            }
        }
    };
    if !commands.is_empty() {
        scene.primitives.push(DrawPrimitive::CanvasBatch {
            viewport: content_box,
            clip: clip.rect,
            clip_radius: clip.max_radius(),
            clip_radii: clip.radii,
            transform: tf,
            opacity: op,
            commands,
        });
    }
}

pub(super) fn emit_node_indicator_or_canvas_primitives(
    inner: &mut ViewTreeInner,
    f: &crate::view_tree::paint::NodePaintFrame,
    is_canvas: bool,
    scene: &mut PaintScene,
) {
    emit_control_indicator_primitives(
        inner,
        f.node_id,
        ControlIndicatorCtx {
            world_rect: f.world_rect,
            layout: &f.layout,
            layer: IndicatorLayer {
                clip: f.clip,
                transform: f.effective_transform,
                opacity: f.effective_opacity,
            },
            paint: &f.effective_paint,
        },
        scene,
    );
    emit_node_media_primitives(
        inner,
        NodeMediaEmitSpec {
            node_id: f.node_id,
            layout: &f.layout,
            world_rect: f.world_rect,
            clip: f.clip,
            transform: f.effective_transform,
            opacity: f.effective_opacity,
            eff_paint: &f.effective_paint,
        },
        scene,
    );
    if is_canvas {
        emit_node_canvas_primitives(inner, f, scene);
    }
}
