//! Incremental Stylo cascade restyle flushing, DOM/state/attr synchronization, and `@font-face` syncing.

use crate::view_tree::content_box::sync_node_text_context;
use crate::view_tree::keyframes_driver::{resync_all_keyframes, sync_node_css_animations};
use crate::view_tree::layout_modes::sync_node_layout_mode_if_changed;
use crate::view_tree::pointer_vars::is_pseudo_node;
use crate::view_tree::pseudo_sync::{apply_box_meta_fields, sync_pseudo_elements_for_node};
use crate::view_tree::semantics::sync_semantic_visibility;
use crate::view_tree::transitions::commit_node_transitions_from_style;
use crate::view_tree::transitions_layout::{
    apply_effective_node_layout_to_taffy, commit_node_layout_transition,
};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_style::{DisplayMode, LayoutStyle, PaintStyle, PositionMode, TextStyle};
use krui_stylo_bridge::{
    ElementAttr, ElementNamespace, StyloDamage, StyloDomMutation, StyloNodeId,
};

pub(crate) use crate::view_tree::pseudo_sync::compute_dom_element_state;

pub(crate) fn sync_stylo_children_for_container(
    inner: &mut ViewTreeInner,
    container: Option<NodeId>,
) {
    let (stylo_parent, child_ids, text_child) = match container {
        Some(pid) => {
            let Some(pnode) = inner.node(pid) else {
                return;
            };
            if pnode.is_anchor() {
                sync_stylo_children_for_container(inner, pnode.parent);
                return;
            }
            let Some(ps) = pnode.stylo_node else {
                return;
            };
            (ps, pnode.children.clone(), pnode.text_stylo_node)
        }
        None => (
            inner.style.stylo_body_root(),
            inner.dom.roots().to_vec(),
            None,
        ),
    };
    let mut stylo_children = Vec::with_capacity(child_ids.len() + 1);
    if let Some(tid) = text_child {
        stylo_children.push(tid);
    }
    collect_stylo_children_flat(inner, &child_ids, &mut stylo_children);
    let mut next_sibling = None;
    for child in stylo_children.into_iter().rev() {
        inner
            .style
            .stylo_mut()
            .apply_mutation(StyloDomMutation::InsertBefore {
                parent: stylo_parent,
                child,
                before: next_sibling,
            });
        next_sibling = Some(child);
    }
}

fn collect_stylo_children_flat(
    inner: &ViewTreeInner,
    child_ids: &[NodeId],
    out: &mut Vec<StyloNodeId>,
) {
    for &cid in child_ids {
        let Some(cn) = inner.node(cid) else {
            continue;
        };
        if !cn.alive() || is_pseudo_node(inner, cid) {
            continue;
        }
        if cn.is_anchor() {
            let nested = cn.children.clone();
            collect_stylo_children_flat(inner, &nested, out);
        } else if let Some(cs) = cn.stylo_node {
            out.push(cs);
        }
    }
}

pub(crate) fn sync_node_text_to_stylo(inner: &mut ViewTreeInner, node_id: NodeId) -> bool {
    let Some((sid_opt, prev_tid, non_empty, is_syn, is_ed)) = inner.node(node_id).map(|n| {
        (
            n.stylo_node,
            n.text_stylo_node,
            !n.text.trim().is_empty(),
            n.is_synthetic_text_run(),
            n.role.is_text_editable(),
        )
    }) else {
        return false;
    };
    if is_ed {
        return false;
    }
    let Some(sid) = sid_opt else {
        return false;
    };
    if is_syn {
        if inner
            .style
            .stylo_mut()
            .set_text_non_empty_if_changed(sid, non_empty)
        {
            inner.style.mark_stylo_dirty();
            return true;
        }
        return false;
    }
    match prev_tid {
        Some(tid) => {
            if inner
                .style
                .stylo_mut()
                .set_text_non_empty_if_changed(tid, non_empty)
            {
                inner.style.mark_stylo_dirty();
                return true;
            }
            false
        }
        None if non_empty => {
            let tid = inner.style.stylo_mut().alloc_text(true);
            if let Some(n) = inner.node_mut(node_id) {
                n.text_stylo_node = Some(tid);
            }
            sync_stylo_children_for_container(inner, Some(node_id));
            inner.style.mark_stylo_dirty();
            true
        }
        None => false,
    }
}

pub(crate) fn sync_node_attrs_to_stylo(inner: &mut ViewTreeInner, node_id: NodeId) {
    let Some(stylo_id) = inner.node(node_id).and_then(|n| n.stylo_node) else {
        return;
    };
    let entry = inner.dom.sparse().pseudo_pointer.get(&node_id);
    if let Some(tag) = entry.and_then(|e| e.custom_tag.clone()) {
        inner
            .style
            .stylo_mut()
            .apply_mutation(StyloDomMutation::SetTag {
                node: stylo_id,
                tag_name: tag,
                namespace: ElementNamespace::Html,
            });
    }
    let attrs: Vec<ElementAttr> = entry
        .map(|e| {
            e.attrs
                .iter()
                .map(|(k, v)| ElementAttr {
                    name: k.clone(),
                    value: v.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    inner
        .style
        .stylo_mut()
        .apply_mutation(StyloDomMutation::SetAttributes {
            node: stylo_id,
            attrs,
        });
    inner.style.mark_stylo_dirty();
}

pub(crate) fn notify_selector_state_change(inner: &mut ViewTreeInner, node_id: NodeId) {
    let mut cur = Some(node_id);
    while let Some(id) = cur {
        let Some((stylo_id, prev_state, parent)) = inner
            .node(id)
            .filter(|n| n.alive())
            .map(|n| (n.stylo_node, n.last_stylo_state, n.parent))
        else {
            break;
        };
        if let Some(sid) = stylo_id {
            let next_state = compute_dom_element_state(inner, id);
            if next_state != prev_state {
                if let Some(n) = inner.node_mut(id) {
                    n.last_stylo_state = next_state;
                }
                inner
                    .style
                    .stylo_mut()
                    .apply_mutation(StyloDomMutation::SetState {
                        node: sid,
                        state: next_state,
                    });
                inner.style.mark_stylo_dirty();
                inner.mark_restyle_pending();
            }
        }
        cur = parent;
    }
}

pub(crate) fn notify_children_mutation_inner(inner: &mut ViewTreeInner, parent: Option<NodeId>) {
    sync_stylo_children_for_container(inner, parent);
    inner.style.mark_stylo_dirty();
    if let Some(pid) = parent {
        inner.mark_node_structure_dirty(pid);
    } else {
        inner.mark_dirty();
    }
}

pub(crate) fn sync_viewport_and_flush_restyle(inner: &mut ViewTreeInner, vw: f32, vh: f32) -> bool {
    let mut viewport_changed = false;
    if inner.style.sync_viewport(vw, vh) {
        inner.mark_dirty();
        viewport_changed = true;
    }
    flush_pending_restyle(inner);
    viewport_changed
}

pub(crate) fn flush_pending_restyle(inner: &mut ViewTreeInner) {
    if !inner.style.needs_restyle() {
        return;
    }
    let (sync_kf_fonts, report) = inner.style.take_restyle_report();
    let mut damaged: Vec<_> = report.nodes.into_iter().collect();
    damaged.sort_by_key(|(sid, _)| {
        inner
            .style
            .view_for_stylo(*sid)
            .map_or(u32::MAX, |n| n.index)
    });
    for (sid, dmg) in damaged {
        apply_stylo_node_damage(inner, sid, dmg);
    }
    if sync_kf_fonts {
        sync_keyframes_and_fonts(inner);
    }
}

fn extract_stylo_node_styles(
    inner: &ViewTreeInner,
    vid: NodeId,
    sid: StyloNodeId,
    is_synthetic: bool,
) -> (
    PaintStyle,
    TextStyle,
    LayoutStyle,
    Option<krui_stylo_bridge::BoxMeta>,
    bool,
) {
    let stylo_paint_opt = inner.style.stylo().paint_style(sid);
    let mut paint = stylo_paint_opt.unwrap_or_default();
    let (text, _inh) = inner.style.stylo().text_style(sid).unwrap_or_default();
    let mut layout = if is_synthetic {
        LayoutStyle {
            display: DisplayMode::Inline,
            ..LayoutStyle::default()
        }
    } else {
        inner.style.stylo().layout_style(sid).unwrap_or_default()
    };
    let meta = if is_synthetic {
        None
    } else {
        inner.style.stylo().box_meta(sid)
    };
    if is_synthetic {
        paint = PaintStyle {
            text_color: paint.text_color,
            ..PaintStyle::default()
        };
    } else {
        apply_box_meta_fields(&mut layout, &mut paint, meta);
    }
    if let Some(reappliers) = inner.dom.sparse().paint_slot_reappliers.get(&vid) {
        for reapply in reappliers {
            reapply(&mut paint);
        }
    }
    (paint, text, layout, meta, stylo_paint_opt.is_some())
}

fn apply_stylo_node_damage(inner: &mut ViewTreeInner, sid: StyloNodeId, dmg: StyloDamage) {
    let Some(vid) = inner.style.view_for_stylo(sid) else {
        return;
    };
    if inner.node(vid).is_none_or(|n| !n.alive() || n.is_anchor()) {
        return;
    }
    let is_synthetic = inner.node(vid).is_some_and(|n| n.is_synthetic_text_run());
    let (paint, text, layout, meta, has_stylo_paint) =
        extract_stylo_node_styles(inner, vid, sid, is_synthetic);

    let is_initial = !inner.dom.sparse().last_target_paints.contains_key(&vid);
    let has_layout_slot = inner.dom.sparse().layout_slot_nodes.contains(&vid);
    let parent_fg = inner
        .node(vid)
        .and_then(|n| n.parent)
        .and_then(|pid| inner.node(pid))
        .is_some_and(|p| crate::view_tree::stacking::is_flex_or_grid(p.style.layout.display));
    let prev_dp_sc = (
        parent_fg,
        crate::view_tree::paint_scene::retained_cache::node_creates_sc(inner, vid, parent_fg)
            .unwrap_or(false),
        inner
            .node(vid)
            .is_some_and(|n| n.style.paint.opacity < 0.999),
    );
    let needs_unbounded =
        crate::view_tree::paint_scene::incremental_state::paint_needs_unbounded_upward(&paint);
    let (prev_dp, _prev_layout, taffy_opt, text_changed) =
        write_styled_fields(inner, vid, dmg, has_layout_slot, paint, text, layout, meta);
    inner.sync_node_stacking_counters(vid);
    if needs_unbounded {
        inner.mark_unbounded_visual_upward(vid);
    }

    if is_initial {
        inner.dom.sparse_mut().last_target_paints.insert(vid, paint);
        inner
            .dom
            .sparse_mut()
            .last_target_layouts
            .insert(vid, (layout, text.font_size));
        sync_semantic_visibility(inner, vid);
    } else {
        commit_node_transitions_from_style(inner, vid);
    }

    if dmg == StyloDamage::Relayout {
        commit_relayout_damage(
            inner,
            vid,
            prev_dp,
            layout,
            paint.transition,
            text.font_size,
            taffy_opt,
            is_initial,
            has_layout_slot,
        );
    }
    if text_changed || dmg == StyloDamage::Relayout {
        sync_node_text_context(inner, vid);
    }
    if has_stylo_paint {
        sync_node_css_animations(inner, vid, paint.animations);
    }
    let pseudo_changed = sync_pseudo_elements_for_node(inner, vid, sid);
    crate::view_tree::paint_scene::incremental_state::finalize_stylo_node_dirty(
        inner,
        vid,
        is_initial,
        dmg,
        text_changed,
        pseudo_changed,
        prev_dp_sc,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn write_styled_fields(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    dmg: StyloDamage,
    has_layout_slot: bool,
    paint: PaintStyle,
    text: TextStyle,
    layout: LayoutStyle,
    meta: Option<krui_stylo_bridge::BoxMeta>,
) -> (
    (DisplayMode, PositionMode),
    LayoutStyle,
    Option<krui_layout::LayoutNodeId>,
    bool,
) {
    #[expect(
        clippy::expect_used,
        reason = "Caller verifies node liveness before entering apply_node_style_update"
    )]
    let node = inner.node_mut(vid).expect("checked alive above");
    let prev_dp = (node.style.layout.display, node.style.layout.position);
    let prev_l = node.style.layout;
    let t_changed = node.style.text != text;
    if t_changed {
        node.cached_text_layout = None;
        node.last_shaped_key = 0;
    }
    if let Some(m) = meta {
        node.set_visibility_hidden(m.visibility_hidden);
        node.set_pointer_events_none(m.pointer_events_none);
    }
    node.style.paint = paint;
    node.style.text = text;
    if dmg == StyloDamage::Relayout && !has_layout_slot {
        node.style.layout = layout;
    } else {
        if let (Some(prev_edges), Some(next_edges)) =
            (node.style.layout.border_edges, layout.border_edges)
        {
            if (next_edges.bottom - prev_edges.bottom).abs() > 1e-4 {
                node.style.paint.border_bottom_override = Some(next_edges.bottom);
            }
        }
        node.style.layout.z_index = layout.z_index;
        node.style.layout.has_z_index = layout.has_z_index;
        node.style.layout.scrollbar_width = layout.scrollbar_width;
    }
    (prev_dp, prev_l, node.taffy_node, t_changed)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn commit_relayout_damage(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    prev_dp: (DisplayMode, PositionMode),
    next_layout: LayoutStyle,
    transition_spec: krui_style::TransitionSpec,
    font_size: f32,
    taffy_opt: Option<krui_layout::LayoutNodeId>,
    is_initial: bool,
    has_layout_slot: bool,
) {
    if !has_layout_slot {
        inner
            .style
            .keyframes_mut()
            .update_base_layout_if_tracked(vid, next_layout);
    }
    let next_dp = inner
        .node(vid)
        .map_or((DisplayMode::Flex, PositionMode::Relative), |n| {
            (n.style.layout.display, n.style.layout.position)
        });
    sync_node_layout_mode_if_changed(inner, vid, prev_dp, next_dp);
    sync_semantic_visibility(inner, vid);
    let transition_sampled = if !is_initial {
        commit_node_layout_transition(inner, vid, transition_spec, next_layout, font_size)
    } else {
        None
    };
    if let Some((sampled_layout, sampled_fs)) = transition_sampled {
        apply_effective_node_layout_to_taffy(inner, vid, sampled_layout, sampled_fs);
    } else if let Some(tn) = taffy_opt {
        if !has_layout_slot && !inner.style.has_keyframe_node(vid) {
            inner.layout_engine.mark_dirty(tn);
        }
    }
}

fn sync_keyframes_and_fonts(inner: &mut ViewTreeInner) {
    inner.style.sync_keyframe_definitions_from_stylo();
    resync_all_keyframes(inner);

    let ff_rules = inner.style.extract_font_face_rules();
    if inner.text_engine.register_font_faces(&ff_rules) {
        let mut touched_taffy = Vec::new();
        for n in inner.dom.nodes_mut() {
            if n.alive() && !n.is_anchor() {
                n.cached_text_layout = None;
                n.last_shaped_key = 0;
                if let Some(tn) = n.taffy_node {
                    touched_taffy.push(tn);
                }
            }
        }
        for tn in touched_taffy {
            inner.layout_engine.mark_dirty(tn);
        }
        inner.mark_dirty();
    }
}
