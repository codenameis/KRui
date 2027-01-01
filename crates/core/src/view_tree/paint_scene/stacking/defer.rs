//! Deferred 7-step Stacking Context emission used when a subtree contains negative `z-index`.

use super::{
    HoistedClipStack, HoistedClipWrap, StackEnv, StackingNodeRole, creates_stacking_context,
    emit_stacking_context, emit_with_hoisted_clip, is_flex_or_grid, is_top_layer_node,
    node_is_scroll_and_clip,
};
use crate::view_tree::clip_shape::{
    ClipLayerMode, ClipState, LocalClipLayer, compute_child_clip_layer,
};
use crate::view_tree::paint::{
    NodePaintFrame, ScrollbarThumbSpec, emit_node_self_box_primitives,
    emit_node_self_content_primitives, emit_scrollbar_thumb, prepare_node_paint_frame,
};
use crate::view_tree::pointer_vars::is_pseudo_before_node;
use crate::view_tree::semantics::is_node_semantically_hidden;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color, DisplayMode, PositionMode};

struct HoistedSc {
    node_id: NodeId,
    z_index: i32,
    env: StackEnv,
}

enum Step5Item {
    Sc(Box<HoistedSc>),
    PositionedNonSc(usize, Option<krui_scene::LayerId>, Box<HoistedClipStack>),
}

enum InFlowOp {
    ScSelfContent,
    NodeBoxAndContent(usize),
    NodeBoxOnly(usize),
    NodeContentOnly(usize),
    PushClipLayer {
        bounds: LayoutRect,
        outer_clip: ClipState,
        local_clip: LocalClipLayer,
    },
    PopClipLayer,
    BeginCompositorTag(krui_scene::LayerId),
    EndCompositorTag(krui_scene::LayerId),
    Scrollbar {
        world_rect: LayoutRect,
        scroll_y: f32,
        max_scroll_y: f32,
        clip: ClipState,
        transform: Affine2,
        opacity: f32,
        scrollbar_width: krui_style::ScrollbarWidth,
        scrollbar_color: Option<(Color, Color)>,
    },
}

#[derive(Default)]
struct ScParticipants {
    frames: Vec<NodePaintFrame>,
    neg_contexts: Vec<HoistedSc>,
    inflow: Vec<InFlowOp>,
    pos_non_sc_ops: Vec<Vec<InFlowOp>>,
    zero_or_positioned: Vec<Step5Item>,
    pos_contexts: Vec<HoistedSc>,
}

/// Collects and emits children of `frame.node_id` in strict W3C 7-step order (supporting `z < 0`).
pub(super) fn emit_sc_body_deferred(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    child_env: StackEnv,
    sc_inflow_clip: Option<HoistedClipWrap>,
    scene: &mut PaintScene,
) {
    let mut parts = ScParticipants::default();
    collect_sc_children(inner, frame.node_id, child_env, true, &mut parts, None);
    emit_sc_participants(
        inner,
        frame,
        &mut parts,
        child_env.compositor_layer,
        sc_inflow_clip,
        scene,
    );
}

fn emit_sc_participants(
    inner: &mut ViewTreeInner,
    sc_frame: &NodePaintFrame,
    parts: &mut ScParticipants,
    inflow_layer: Option<krui_scene::LayerId>,
    sc_inflow_clip: Option<HoistedClipWrap>,
    scene: &mut PaintScene,
) {
    parts.neg_contexts.sort_by_key(|c| c.z_index);
    for child in &parts.neg_contexts {
        let env = StackEnv {
            hoisted_clip: HoistedClipStack::EMPTY,
            ..child.env
        };
        emit_with_hoisted_clip(child.env.hoisted_clip, scene, |s| {
            emit_stacking_context(inner, child.node_id, env, false, s);
        });
    }
    let inflow_wrap = sc_inflow_clip.map_or(HoistedClipStack::EMPTY, |w| {
        HoistedClipStack::EMPTY.with_pushed(w)
    });
    emit_with_hoisted_clip(inflow_wrap, scene, |s| {
        let in_start = s.primitives.len();
        emit_inflow_ops(inner, Some(sc_frame), &parts.frames, &parts.inflow, s);
        inner
            .dirty
            .tag_compositor_layer_range(inflow_layer, in_start, s);
    });
    for item in &parts.zero_or_positioned {
        match item {
            Step5Item::Sc(child) => {
                let env = StackEnv {
                    hoisted_clip: HoistedClipStack::EMPTY,
                    ..child.env
                };
                emit_with_hoisted_clip(child.env.hoisted_clip, scene, |s| {
                    emit_stacking_context(inner, child.node_id, env, false, s);
                });
            }
            Step5Item::PositionedNonSc(ops_idx, comp_layer, hoisted_clip) => {
                emit_with_hoisted_clip(**hoisted_clip, scene, |s| {
                    let p_start = s.primitives.len();
                    emit_inflow_ops(
                        inner,
                        None,
                        &parts.frames,
                        &parts.pos_non_sc_ops[*ops_idx],
                        s,
                    );
                    inner
                        .dirty
                        .tag_compositor_layer_range(*comp_layer, p_start, s);
                });
            }
        }
    }
    parts.pos_contexts.sort_by_key(|c| c.z_index);
    for child in &parts.pos_contexts {
        let env = StackEnv {
            hoisted_clip: HoistedClipStack::EMPTY,
            ..child.env
        };
        emit_with_hoisted_clip(child.env.hoisted_clip, scene, |s| {
            emit_stacking_context(inner, child.node_id, env, false, s);
        });
    }
}

fn emit_inflow_ops(
    inner: &mut ViewTreeInner,
    sc_frame: Option<&NodePaintFrame>,
    frames: &[NodePaintFrame],
    ops: &[InFlowOp],
    scene: &mut PaintScene,
) {
    let mut tag_stack: Vec<(krui_scene::LayerId, usize)> = Vec::new();
    for op in ops {
        match *op {
            InFlowOp::BeginCompositorTag(lid) => {
                tag_stack.push((lid, scene.primitives.len()));
            }
            InFlowOp::EndCompositorTag(lid) => {
                if let Some((tid, start)) = tag_stack.pop()
                    && tid == lid
                {
                    inner
                        .dirty
                        .tag_compositor_layer_range(Some(tid), start, scene);
                }
            }
            InFlowOp::ScSelfContent => {
                if let Some(f) = sc_frame.filter(|f| f.self_visible) {
                    emit_node_self_content_primitives(inner, f, scene);
                }
            }
            InFlowOp::NodeBoxAndContent(idx) => {
                let f = &frames[idx];
                if f.self_visible {
                    emit_node_self_box_primitives(f, scene);
                    emit_node_self_content_primitives(inner, f, scene);
                }
            }
            InFlowOp::NodeBoxOnly(idx) => {
                let f = &frames[idx];
                if f.self_visible {
                    emit_node_self_box_primitives(f, scene);
                }
            }
            InFlowOp::NodeContentOnly(idx) => {
                let f = &frames[idx];
                if f.self_visible {
                    emit_node_self_content_primitives(inner, f, scene);
                }
            }
            InFlowOp::PushClipLayer {
                bounds,
                outer_clip,
                local_clip,
            } => {
                let clip_arc = scene.intern_clip(outer_clip.rect, outer_clip.radii);
                scene.primitives.push(DrawPrimitive::PushLayer {
                    bounds,
                    clip: clip_arc,
                    opacity: 1.0,
                    extras: Some(std::sync::Arc::new(krui_scene::LayerExtras {
                        local_clip: Some(local_clip),
                        ..krui_scene::LayerExtras::default()
                    })),
                });
            }
            InFlowOp::PopClipLayer => scene.primitives.push(DrawPrimitive::PopLayer),
            InFlowOp::Scrollbar {
                world_rect,
                scroll_y,
                max_scroll_y,
                clip,
                transform,
                opacity,
                scrollbar_width,
                scrollbar_color,
            } => emit_scrollbar_thumb(
                scene,
                ScrollbarThumbSpec {
                    world_rect,
                    scroll_y,
                    max_scroll_y,
                    clip,
                    effective_transform: transform,
                    effective_opacity: opacity,
                    scrollbar_width,
                    scrollbar_color,
                },
            ),
        }
    }
}

fn push_op_to_target(parts: &mut ScParticipants, pos_idx: Option<usize>, op: InFlowOp) {
    match pos_idx {
        Some(idx) => parts.pos_non_sc_ops[idx].push(op),
        None => parts.inflow.push(op),
    }
}

fn collect_sc_children(
    inner: &mut ViewTreeInner,
    parent_id: NodeId,
    env: StackEnv,
    emit_sc_self: bool,
    parts: &mut ScParticipants,
    pos_idx: Option<usize>,
) {
    let child_len = inner.node(parent_id).map_or(0, |n| n.children.len());
    let mut emitted_self = !emit_sc_self;
    for i in 0..child_len {
        let Some(cid) = inner
            .node(parent_id)
            .and_then(|n| n.children.get(i).copied())
        else {
            break;
        };
        if !emitted_self && !is_pseudo_before_node(inner, cid) {
            parts.inflow.push(InFlowOp::ScSelfContent);
            emitted_self = true;
        }
        visit_child_paint_node(inner, cid, env, parts, pos_idx);
    }
    if !emitted_self {
        parts.inflow.push(InFlowOp::ScSelfContent);
    }
}

fn visit_child_paint_node(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    env: StackEnv,
    parts: &mut ScParticipants,
    pos_idx: Option<usize>,
) {
    if is_top_layer_node(inner, nid) || is_node_semantically_hidden(inner, nid) {
        return;
    }
    if crate::view_tree::paint_scene::retained_cache::subtree_culled_by_viewport(inner, nid, &env) {
        inner.dirty.record_culled_subtree();
        return;
    }
    let Some((is_contents, has_kids)) = inner.node(nid).map(|n| {
        (
            !n.is_anchor() && n.style.layout.display == DisplayMode::Contents,
            !n.children.is_empty(),
        )
    }) else {
        return;
    };
    if is_contents {
        if has_kids {
            collect_sc_children(inner, nid, env, false, parts, pos_idx);
        }
        return;
    }
    let Some(frame) = prepare_node_paint_frame(inner, nid, &env, false) else {
        return;
    };
    let Some(n) = inner.node(nid) else { return };
    let mut node_env = env;
    if n.style.layout.position == PositionMode::Fixed {
        super::apply_fixed_compositor_env(&mut node_env);
    }
    if inner.dirty.has_compositor_opacity_for(nid)
        || creates_stacking_context(
            n,
            &frame.effective_paint,
            StackingNodeRole::for_child(env.parent_is_flex_or_grid),
        )
    {
        let entry = HoistedSc {
            node_id: nid,
            z_index: n.style.layout.z_index,
            env: node_env,
        };
        let z_applies =
            n.style.layout.position != PositionMode::Static || env.parent_is_flex_or_grid;
        if z_applies && n.style.layout.has_z_index && entry.z_index < 0 {
            parts.neg_contexts.push(entry);
        } else if z_applies && n.style.layout.has_z_index && entry.z_index > 0 {
            parts.pos_contexts.push(entry);
        } else {
            parts
                .zero_or_positioned
                .push(Step5Item::Sc(Box::new(entry)));
        }
    } else if n.style.layout.position != PositionMode::Static {
        let new_idx = parts.pos_non_sc_ops.len();
        parts.pos_non_sc_ops.push(Vec::new());
        parts.zero_or_positioned.push(Step5Item::PositionedNonSc(
            new_idx,
            node_env.compositor_layer,
            Box::new(node_env.hoisted_clip),
        ));
        collect_non_sc_subtree(inner, frame, node_env, parts, Some(new_idx));
    } else {
        collect_non_sc_subtree(inner, frame, node_env, parts, pos_idx);
    }
}

type DeferredChildEnv = (StackEnv, Option<LocalClipLayer>, Option<LayoutRect>, bool);

fn build_non_sc_child_env(
    inner: &ViewTreeInner,
    frame: &NodePaintFrame,
    parent_env: StackEnv,
) -> DeferredChildEnv {
    let inherited_hoisted = parent_env.hoisted_clip;
    let (is_scroll, clips_self) = node_is_scroll_and_clip(&frame.layout);
    let next_scroll = if is_scroll {
        (
            frame.scroll.inherited.0 + frame.scroll.self_offset.0,
            frame.scroll.inherited.1 + frame.scroll.self_offset.1,
        )
    } else {
        frame.scroll.inherited
    };
    let next_non_scroll = if inner.dirty.has_compositor_non_scroll_for(frame.node_id) {
        Some(krui_scene::LayerId(frame.node_id.index))
    } else {
        parent_env.non_scroll_compositor_layer
    };
    let compositor_layer = if inner.dirty.has_compositor_scroll_for(frame.node_id) {
        Some(krui_scene::LayerId::scroll_content(frame.node_id.index))
    } else if inner.dirty.has_compositor_non_scroll_for(frame.node_id) {
        Some(krui_scene::LayerId(frame.node_id.index))
    } else {
        parent_env.compositor_layer
    };
    let promote_for_compositor = next_non_scroll.is_some() || parent_env.compositor_layer.is_some();
    let clip_mode = if !clips_self {
        ClipLayerMode::PassThrough
    } else if promote_for_compositor {
        ClipLayerMode::ForcePromote
    } else {
        ClipLayerMode::FlatOrPromote
    };
    let (next_clip, local_clip, clip_bounds) = compute_child_clip_layer(
        clip_mode,
        frame.world_rect,
        &frame.effective_paint,
        &frame.layout,
        frame.effective_transform,
        frame.clip,
    );
    let owner_layer = if inner.dirty.has_compositor_non_scroll_for(frame.node_id) {
        Some(krui_scene::LayerId(frame.node_id.index))
    } else {
        parent_env.compositor_layer
    };
    let hoisted_clip = local_clip.map_or(inherited_hoisted, |lc| {
        inherited_hoisted.with_pushed(HoistedClipWrap {
            bounds: clip_bounds.unwrap_or(frame.draw_rect),
            outer_clip: frame.clip,
            local_clip: lc,
            owner_layer,
        })
    });
    let child_env = StackEnv {
        scroll: next_scroll,
        clip: next_clip,
        hoisted_clip,
        affine: frame.effective_transform,
        hit_non_scroll_affine: Affine2::IDENTITY,
        hit_non_scroll_parent_3d: None,
        opacity: frame.effective_opacity,
        inherited_color: frame.next_inherited_text_color,
        parent_is_flex_or_grid: is_flex_or_grid(frame.layout.display),
        scene_flags: parent_env.scene_flags,
        parent_3d: parent_env.parent_3d,
        in_layer_or_perspective: parent_env.in_layer_or_perspective || local_clip.is_some(),
        compositor_layer,
        non_scroll_compositor_layer: next_non_scroll,
    };
    (child_env, local_clip, clip_bounds, is_scroll)
}

fn collect_non_sc_subtree(
    inner: &mut ViewTreeInner,
    frame: NodePaintFrame,
    parent_env: StackEnv,
    parts: &mut ScParticipants,
    pos_idx: Option<usize>,
) {
    inner.dirty.record_compositor_base_affine(
        frame.node_id,
        frame.effective_transform,
        frame.scroll.inherited,
    );
    let (child_env, local_clip, clip_bounds, is_scroll) =
        build_non_sc_child_env(inner, &frame, parent_env);
    let node_id = frame.node_id;
    let tag_self = inner.dirty.has_compositor_non_scroll_for(node_id);
    let tag_scroll = inner.dirty.has_compositor_scroll_for(node_id);
    if tag_self {
        push_op_to_target(
            parts,
            pos_idx,
            InFlowOp::BeginCompositorTag(krui_scene::LayerId(node_id.index)),
        );
    }
    let frame_idx = parts.frames.len();
    parts.frames.push(frame);
    let child_len = frame.child_len;
    let leading_before = inner
        .node(node_id)
        .and_then(|n| n.children.first().copied())
        .is_some_and(|c| is_pseudo_before_node(inner, c));
    let defer_content = leading_before || local_clip.is_some() || tag_scroll;
    push_op_to_target(
        parts,
        pos_idx,
        if defer_content {
            InFlowOp::NodeBoxOnly(frame_idx)
        } else {
            InFlowOp::NodeBoxAndContent(frame_idx)
        },
    );
    if let Some(lc) = local_clip {
        push_op_to_target(
            parts,
            pos_idx,
            InFlowOp::PushClipLayer {
                bounds: clip_bounds.unwrap_or(frame.draw_rect),
                outer_clip: frame.clip,
                local_clip: lc,
            },
        );
        if !leading_before && !tag_scroll {
            push_op_to_target(parts, pos_idx, InFlowOp::NodeContentOnly(frame_idx));
        }
    }
    if tag_scroll {
        push_op_to_target(
            parts,
            pos_idx,
            InFlowOp::BeginCompositorTag(krui_scene::LayerId::scroll_content(node_id.index)),
        );
        if !leading_before {
            push_op_to_target(parts, pos_idx, InFlowOp::NodeContentOnly(frame_idx));
        }
    }
    for i in 0..child_len {
        let Some(cid) = inner.node(node_id).and_then(|n| n.children.get(i).copied()) else {
            break;
        };
        visit_child_paint_node(inner, cid, child_env, parts, pos_idx);
        if leading_before && i == 0 {
            push_op_to_target(parts, pos_idx, InFlowOp::NodeContentOnly(frame_idx));
        }
    }
    if tag_scroll {
        push_op_to_target(
            parts,
            pos_idx,
            InFlowOp::EndCompositorTag(krui_scene::LayerId::scroll_content(node_id.index)),
        );
    }
    if local_clip.is_some() {
        push_op_to_target(parts, pos_idx, InFlowOp::PopClipLayer);
    }
    if is_scroll {
        push_op_to_target(
            parts,
            pos_idx,
            InFlowOp::Scrollbar {
                world_rect: frame.world_rect,
                scroll_y: frame.scroll.self_offset.1,
                max_scroll_y: frame.scroll.max_scroll_y,
                clip: frame.clip,
                transform: frame.effective_transform,
                opacity: frame.effective_opacity,
                scrollbar_width: frame.layout.scrollbar_width,
                scrollbar_color: frame.effective_paint.scrollbar_color,
            },
        );
    }
    if tag_self {
        push_op_to_target(
            parts,
            pos_idx,
            InFlowOp::EndCompositorTag(krui_scene::LayerId(node_id.index)),
        );
    }
}
