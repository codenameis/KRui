//! Direct (non-negative-`z-index`) Stacking Context body emission split out of [`super`].

mod pass;
use super::{
    StackEnv, StackingNodeRole, creates_stacking_context, emit_stacking_context,
    emit_with_hoisted_clip, is_flex_or_grid, is_top_layer_node,
};
use crate::view_tree::paint::{
    NodePaintFrame, emit_node_self_content_primitives, prepare_node_paint_frame,
};
use crate::view_tree::pointer_vars::is_pseudo_before_node;
use crate::view_tree::semantics::is_node_semantically_hidden;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_scene::PaintScene;
use krui_style::{DisplayMode, PositionMode};
use pass::{emit_direct_non_sc_subtree, emit_positioned_non_sc_direct, next_env_for_frame};

#[derive(Default)]
pub(super) struct DirectStepQueues {
    pub(super) zero_pos: Vec<(NodeId, StackEnv, bool)>,
    pub(super) pos: Vec<(NodeId, i32, StackEnv)>,
}

#[derive(Clone, Copy)]
pub(super) enum DirectChildPass<'a> {
    InFlow { sc_self: Option<&'a NodePaintFrame> },
    CollectHoistedOnly,
}

pub(super) fn emit_sc_body_direct(
    inner: &mut ViewTreeInner,
    sc_frame: &NodePaintFrame,
    child_env: StackEnv,
    sc_inflow_clip: Option<super::HoistedClipWrap>,
    scene: &mut PaintScene,
) {
    let mut queues = DirectStepQueues::default();
    let inflow_wrap = sc_inflow_clip.map_or(super::HoistedClipStack::EMPTY, |w| {
        super::HoistedClipStack::EMPTY.with_pushed(w)
    });
    emit_with_hoisted_clip(inflow_wrap, scene, |s| {
        emit_direct_children(
            inner,
            sc_frame.node_id,
            child_env,
            DirectChildPass::InFlow {
                sc_self: Some(sc_frame),
            },
            &mut queues,
            s,
        );
    });
    for (nid, mut env, is_sc) in queues.zero_pos {
        let wrap = std::mem::replace(&mut env.hoisted_clip, super::HoistedClipStack::EMPTY);
        emit_with_hoisted_clip(wrap, scene, |s| {
            if is_sc {
                emit_stacking_context(inner, nid, env, false, s);
            } else {
                let p_start = s.primitives.len();
                emit_positioned_non_sc_direct(inner, nid, env, s);
                inner
                    .dirty
                    .tag_compositor_layer_range(env.compositor_layer, p_start, s);
            }
        });
    }
    if !queues.pos.is_empty() {
        queues.pos.sort_by_key(|c| c.1);
        for (nid, _, mut env) in queues.pos {
            let wrap = std::mem::replace(&mut env.hoisted_clip, super::HoistedClipStack::EMPTY);
            emit_with_hoisted_clip(wrap, scene, |s| {
                emit_stacking_context(inner, nid, env, false, s);
            });
        }
    }
}

pub(super) fn emit_direct_children(
    inner: &mut ViewTreeInner,
    parent_id: NodeId,
    env: StackEnv,
    pass: DirectChildPass<'_>,
    queues: &mut DirectStepQueues,
    scene: &mut PaintScene,
) {
    let sc_self = match pass {
        DirectChildPass::InFlow { sc_self } => sc_self,
        DirectChildPass::CollectHoistedOnly => None,
    };
    let emit_inflow = matches!(pass, DirectChildPass::InFlow { .. });
    let child_len = inner.node(parent_id).map_or(0, |n| n.children.len());
    let mut emitted_self = sc_self.is_none();
    for i in 0..child_len {
        let Some(cid) = inner
            .node(parent_id)
            .and_then(|n| n.children.get(i).copied())
        else {
            break;
        };
        if !emitted_self && !is_pseudo_before_node(inner, cid) {
            if let Some(f) = sc_self.filter(|f| f.self_visible) {
                let c_start = scene.primitives.len();
                emit_node_self_content_primitives(inner, f, scene);
                inner
                    .dirty
                    .tag_compositor_layer_range(env.compositor_layer, c_start, scene);
            }
            emitted_self = true;
        }
        visit_direct_child(inner, cid, env, queues, scene, emit_inflow);
    }
    if !emitted_self && let Some(f) = sc_self.filter(|f| f.self_visible) {
        let c_start = scene.primitives.len();
        emit_node_self_content_primitives(inner, f, scene);
        inner
            .dirty
            .tag_compositor_layer_range(env.compositor_layer, c_start, scene);
    }
}

fn visit_direct_child(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    env: StackEnv,
    queues: &mut DirectStepQueues,
    scene: &mut PaintScene,
    emit_inflow: bool,
) {
    if env.scene_flags.any_top_layer && is_top_layer_node(inner, nid) {
        return;
    }
    if is_node_semantically_hidden(inner, nid) {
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
            let child_pass = if emit_inflow {
                DirectChildPass::InFlow { sc_self: None }
            } else {
                DirectChildPass::CollectHoistedOnly
            };
            emit_direct_children(inner, nid, env, child_pass, queues, scene);
        }
        return;
    }
    if try_transparent_wrapper_passthrough(inner, nid, env, queues, scene, emit_inflow) {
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
        let z_applies =
            n.style.layout.position != PositionMode::Static || env.parent_is_flex_or_grid;
        if z_applies && n.style.layout.has_z_index && n.style.layout.z_index > 0 {
            queues.pos.push((nid, n.style.layout.z_index, node_env));
        } else {
            queues.zero_pos.push((nid, node_env, true));
        }
    } else if n.style.layout.position != PositionMode::Static {
        queues.zero_pos.push((nid, node_env, false));
        let next_env = next_env_for_frame(inner, &frame, node_env).0;
        if frame.child_len > 0 {
            emit_direct_children(
                inner,
                nid,
                next_env,
                DirectChildPass::CollectHoistedOnly,
                queues,
                scene,
            );
        }
    } else {
        emit_direct_non_sc_subtree(inner, &frame, node_env, queues, scene, emit_inflow);
    }
}

fn is_transparent_passthrough_wrapper(
    inner: &ViewTreeInner,
    nid: NodeId,
    env: &StackEnv,
    emit_inflow: bool,
) -> Option<(Option<NodeId>, bool, Option<krui_style::Color>)> {
    let n = inner.node(nid)?;
    let l = &n.style.layout;
    let p = &n.style.paint;
    if n.is_anchor()
        || l.display == DisplayMode::None
        || n.is_visibility_hidden()
        || n.children.len() > 1
        || l.position != PositionMode::Static
        || (env.parent_is_flex_or_grid && l.has_z_index)
        || l.is_scroll_container()
        || l.clips_overflow()
        || n.has_fixed_or_top_layer_descendant()
        || n.role != krui_a11y::SemanticRole::GenericContainer
        || !n.text.is_empty()
        || (emit_inflow && !n.is_subtree_paint_dirty() && inner.dirty.has_cached_subtree(nid))
    {
        return None;
    }
    // Keep the lowest single-child wrapper above a leaf eligible as a `RetainedPaintCache` boundary.
    if let [only_child] = n.children.as_slice()
        && inner
            .node(*only_child)
            .is_some_and(|c| c.children.is_empty())
    {
        return None;
    }
    let sparse = inner.dom.sparse();
    if inner.a11y_engine.focused_id() == Some(crate::view_tree::A11yId::from(nid).0)
        || sparse.active_transitions.contains_key(&nid)
        || inner.style.has_keyframe_node(nid)
        || inner.dirty.has_compositor_anim_for(nid)
        || crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, nid)
        || sparse.media.contains_key(&nid)
        || sparse.canvases.contains_key(&nid)
        || sparse.rich_spans.contains_key(&nid)
        || sparse.text_edits.contains_key(&nid)
        || crate::view_tree::semantics::progress_fill_ratio(inner, nid).is_some()
    {
        return None;
    }
    if p.opacity < 0.999
        || p.has_non_identity_transform()
        || p.standalone_transform.perspective_px.is_some()
        || p.standalone_transform.preserve_3d
        || p.clip_path.is_some()
        || (p.backdrop_blur_px.is_finite() && p.backdrop_blur_px > 0.0)
        || !p.filter.is_identity()
        || crate::view_tree::paint::paint_has_box_visuals(p, l)
    {
        return None;
    }
    let next_inh = crate::view_tree::paint::resolve_inherited_text_color(p, env.inherited_color);
    Some((
        n.children.first().copied(),
        is_flex_or_grid(l.display),
        next_inh,
    ))
}

fn try_transparent_wrapper_passthrough(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    env: StackEnv,
    queues: &mut DirectStepQueues,
    scene: &mut PaintScene,
    emit_inflow: bool,
) -> bool {
    let Some((child_opt, child_fg, next_inh)) =
        is_transparent_passthrough_wrapper(inner, nid, &env, emit_inflow)
    else {
        return false;
    };
    if let Some(cid) = child_opt {
        let child_env = StackEnv {
            inherited_color: next_inh,
            parent_is_flex_or_grid: child_fg,
            ..env
        };
        visit_direct_child(inner, cid, child_env, queues, scene, emit_inflow);
    }
    if emit_inflow {
        inner.dirty.remove_cached_node(nid);
        if let Some(node) = inner.node_mut(nid) {
            node.set_subtree_paint_dirty(false);
        }
    }
    true
}
