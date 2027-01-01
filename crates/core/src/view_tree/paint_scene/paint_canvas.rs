//! `<canvas>` 2D command recording, media (`<img>`/`<svg>`) scene emission, and control indicators.

use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::content_box::content_box_rect;
use crate::view_tree::controls::{
    ControlIndicatorCtx, IndicatorLayer, emit_control_indicator_primitives,
};
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color, LayoutStyle, PaintStyle};
use krui_ui_types::{
    CanvasCommand, CanvasContext2D, CanvasDraw, CanvasRedrawMode, Size,
    compute_object_fit_placement,
};
use std::sync::Arc;

/// Evaluates dirty or per-frame `<canvas>` callbacks outside `ViewTreeInner`'s `RefCell` borrow
/// so user draw callbacks can safely read `ViewTree` queries without `BorrowMutError`.
impl ViewTree {
    /// Returns the most recently recorded `<canvas>` 2D commands for `node_id`, if any.
    #[must_use]
    pub fn canvas_commands(&self, node_id: NodeId) -> Option<Vec<CanvasCommand>> {
        self.inner
            .borrow()
            .dom
            .sparse()
            .canvases
            .get(&node_id)
            .map(|cv| cv.canvas_commands.to_vec())
    }
}

struct PendingCanvasRedraw {
    node_id: NodeId,
    callback: CanvasDraw,
    watcher: Option<krui_signals::Effect>,
    size: Size,
    token_gen: Option<u64>,
}

pub(crate) fn refresh_dirty_canvases(tree: &ViewTree) {
    let pending: Vec<PendingCanvasRedraw> = {
        let inner = tree.inner.borrow();
        inner
            .dom
            .sparse()
            .canvases
            .iter()
            .filter_map(|(&nid, cv)| {
                let token_gen = match &cv.canvas_mode {
                    CanvasRedrawMode::Token(tok) => {
                        let g = tok.generation();
                        if g != cv.last_token_gen {
                            Some(g)
                        } else {
                            None
                        }
                    }
                    CanvasRedrawMode::Reactive | CanvasRedrawMode::PerFrame => None,
                };
                let is_per_frame = matches!(cv.canvas_mode, CanvasRedrawMode::PerFrame);
                if !(is_per_frame || cv.canvas_dirty || token_gen.is_some()) {
                    return None;
                }
                if !is_canvas_node_visible_for_redraw(&inner, nid) {
                    return None;
                }
                let node = inner.node(nid)?;
                let vp = inner.dirty.current_paint_viewport();
                let mut scroll_x = 0.0_f32;
                let mut scroll_y = 0.0_f32;
                let mut skip_cull = node.style.paint.has_non_identity_transform()
                    || node.has_unbounded_visual()
                    || node.is_dialog()
                    || inner.dom.open_popovers().contains(&nid)
                    || inner.dirty.has_compositor_anim_for(nid)
                    || matches!(
                        node.style.layout.position,
                        krui_style::PositionMode::Fixed | krui_style::PositionMode::Sticky
                    );
                let mut cur = node.parent;
                while let Some(aid) = cur {
                    let anc = inner.node(aid)?;
                    if !skip_cull
                        && anc.style.layout.is_scroll_container()
                        && let Some(sc) = inner.scroll(aid)
                    {
                        scroll_x += sc.scroll_x;
                        scroll_y += sc.scroll_y;
                    }
                    if anc.style.paint.has_non_identity_transform()
                        || anc.has_unbounded_visual()
                        || anc.is_dialog()
                        || inner.dom.open_popovers().contains(&aid)
                        || inner.dirty.has_compositor_anim_for(aid)
                        || matches!(
                            anc.style.layout.position,
                            krui_style::PositionMode::Fixed | krui_style::PositionMode::Sticky
                        )
                    {
                        skip_cull = true;
                    }
                    cur = anc.parent;
                }
                if vp.width > 0.0 && !cv.canvas_dirty && token_gen.is_none() && !skip_cull {
                    let sx = node.world_rect.x - scroll_x;
                    let sy = node.world_rect.y - scroll_y;
                    if sx + node.world_rect.width < vp.x - 2.0
                        || sx > vp.x + vp.width + 2.0
                        || sy + node.world_rect.height < vp.y - 2.0
                        || sy > vp.y + vp.height + 2.0
                    {
                        return None;
                    }
                }
                let cb = cv.canvas_callback.clone()?;
                Some(PendingCanvasRedraw {
                    node_id: nid,
                    callback: cb,
                    watcher: cv.canvas_watcher,
                    size: Size::new(node.world_rect.width, node.world_rect.height),
                    token_gen,
                })
            })
            .collect()
    };
    for PendingCanvasRedraw {
        node_id: nid,
        callback: cb,
        watcher,
        size,
        token_gen,
    } in pending
    {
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
                if let Some(g) = token_gen {
                    cv.last_token_gen = g;
                }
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
        let clip_arc = scene.intern_clip(clip.rect, clip.radii);
        scene.primitives.push(DrawPrimitive::Image {
            rect: dest_rect,
            clip: clip_arc,
            transform: tf,
            opacity: op,
            payload: Arc::new(krui_scene::ImagePayload {
                source,
                uv_rect,
                border_radius: max_img_radius,
            }),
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
        let clip_arc = scene.intern_clip(clip.rect, clip.radii);
        scene.primitives.push(DrawPrimitive::CanvasBatch {
            viewport: content_box,
            clip: clip_arc,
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

pub(crate) fn is_canvas_node_visible_for_redraw(inner: &ViewTreeInner, nid: NodeId) -> bool {
    let Some(node) = inner.node(nid) else {
        return false;
    };
    if !node.alive()
        || node.is_visibility_hidden()
        || node.style.layout.display == krui_style::DisplayMode::None
        || crate::view_tree::semantics::is_node_semantically_hidden(inner, nid)
        || crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, nid)
    {
        return false;
    }
    let mut cur = node.parent;
    while let Some(aid) = cur {
        let Some(anc) = inner.node(aid) else {
            return false;
        };
        if !anc.alive()
            || anc.style.layout.display == krui_style::DisplayMode::None
            || crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, aid)
        {
            return false;
        }
        cur = anc.parent;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn hidden_token_canvas_does_not_keep_paint_dirty_or_spin() {
        let draws = Arc::new(AtomicUsize::new(0));
        let draws_cb = Arc::clone(&draws);
        let tok = krui_ui_types::RedrawToken::new();
        let mut tree = ViewTree::new();
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(root, "width: 200px; height: 100px;");
        let hidden = tree.create_element_node(
            Some(root),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(hidden, "display: none;");
        let canvas = tree.create_element_node(
            Some(hidden),
            "canvas",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(canvas, "width: 80px; height: 40px;");
        tree.set_canvas_draw_with_mode(
            canvas,
            CanvasRedrawMode::Token(tok.clone()),
            CanvasDraw::new(move |_ctx: &mut CanvasContext2D, _sz: Size| {
                draws_cb.fetch_add(1, Ordering::Relaxed);
            }),
        );
        let mut scene = PaintScene::new(200, 100, Color::BLACK);
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut scene));
        assert_eq!(draws.load(Ordering::Relaxed), 0);
        assert!(!tree.is_paint_dirty());

        let _ = tok.bump();
        assert!(!tree.is_paint_dirty());

        tree.set_inline_style(hidden, "display: block;");
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut scene));
        assert_eq!(draws.load(Ordering::Relaxed), 1);
        assert!(!tree.is_paint_dirty());
    }
}
