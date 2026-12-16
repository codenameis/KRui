//! Incremental Stylo cascade restyle flushing, DOM/state/attr synchronization, and `@font-face` syncing.

use crate::view_tree::content_box::sync_node_text_context;
use crate::view_tree::keyframes_driver::{resync_all_keyframes, sync_node_css_animations};
use crate::view_tree::layout_modes::sync_node_layout_mode_if_changed;
use crate::view_tree::node::default_compiled_style;
use crate::view_tree::pointer_vars::is_pseudo_node;
use crate::view_tree::pseudo_sync::sync_pseudo_elements_for_node;
use crate::view_tree::semantics::sync_semantic_visibility;
use crate::view_tree::transitions::commit_node_paint_transition_from_prev;
use crate::view_tree::transitions_layout::{
    apply_effective_node_layout_to_taffy, commit_node_layout_transition,
};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_css_engine::{CssDomMutation, CssNodeId, ElementAttr, ElementNamespace, StyleDamage};
use krui_style::{CompiledStyle, DisplayMode, LayoutStyle, PaintStyle, PositionMode};
use std::rc::Rc;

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
            .apply_mutation(CssDomMutation::InsertBefore {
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
    out: &mut Vec<CssNodeId>,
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
            .apply_mutation(CssDomMutation::SetTag {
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
        .apply_mutation(CssDomMutation::SetAttributes {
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
                    .apply_mutation(CssDomMutation::SetState {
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
    let mut damaged: Vec<(NodeId, CssNodeId, StyleDamage)> = Vec::with_capacity(report.nodes.len());
    for (sid, dmg) in report.nodes {
        if let Some(vid) = inner.style.view_for_stylo(sid) {
            damaged.push((vid, sid, dmg));
        }
    }
    damaged.sort_by_key(|(vid, _, _)| vid.index);
    let is_bulk = damaged.len() > 256;
    let has_size_containers = inner.style.stylo().has_size_containers();
    for (vid, sid, dmg) in damaged {
        apply_stylo_node_damage(inner, vid, sid, dmg, is_bulk, has_size_containers);
    }
    if is_bulk {
        inner.mark_dirty();
    }
    if sync_kf_fonts {
        sync_keyframes_and_fonts(inner);
    }
}

fn extract_stylo_node_styles(
    inner: &ViewTreeInner,
    vid: NodeId,
    sid: CssNodeId,
    is_synthetic: bool,
) -> (Rc<CompiledStyle>, Option<krui_css_engine::BoxMeta>, bool) {
    let lowered = inner.style.stylo().lowered_compiled_style(sid);
    let has_stylo_paint = lowered.is_some();
    let (mut compiled, meta_opt) = match lowered {
        Some((c, _inh, m)) => (c, Some(m)),
        None => (default_compiled_style(), None),
    };
    if is_synthetic {
        let mut paint = PaintStyle {
            text_color: compiled.paint.text_color,
            ..PaintStyle::default()
        };
        if let Some(reappliers) = inner.dom.sparse().paint_slot_reappliers.get(&vid) {
            for reapply in reappliers {
                reapply(&mut paint);
            }
        }
        let syn = CompiledStyle {
            layout: LayoutStyle {
                display: DisplayMode::Inline,
                ..LayoutStyle::default()
            },
            paint,
            text: compiled.text,
        };
        let reused = inner
            .node(vid)
            .filter(|n| *n.style == syn)
            .map(|n| Rc::clone(&n.style))
            .unwrap_or_else(|| Rc::new(syn));
        return (reused, None, has_stylo_paint);
    }
    if let Some(reappliers) = inner.dom.sparse().paint_slot_reappliers.get(&vid) {
        let mut_c = Rc::make_mut(&mut compiled);
        for reapply in reappliers {
            reapply(&mut mut_c.paint);
        }
    }
    (compiled, meta_opt, has_stylo_paint)
}

fn is_node_offscreen_for_bulk_transition(inner: &ViewTreeInner, vid: NodeId) -> bool {
    let Some(node) = inner.node(vid) else {
        return false;
    };
    if !node.alive()
        || node.is_anchor()
        || node.has_fixed_or_top_layer_descendant()
        || node.has_unbounded_visual()
        || matches!(
            node.style.layout.position,
            PositionMode::Fixed | PositionMode::Sticky
        )
    {
        return false;
    }
    let b = inner.subtree_visual_bounds(vid);
    if b.width <= 0.0 && b.height <= 0.0 {
        return false;
    }
    let (vw, vh) = inner.style.last_viewport();
    if vw <= 0.0 || vh <= 0.0 {
        return false;
    }
    let (mut sx, mut sy) = (0.0_f32, 0.0_f32);
    let mut cur = node.parent;
    while let Some(pid) = cur {
        let Some(p) = inner.node(pid) else { break };
        if p.style.layout.position == PositionMode::Fixed {
            break;
        }
        if p.style.layout.is_scroll_container() {
            if let Some(sc) = inner.scroll(pid) {
                sx += sc.scroll_x;
                sy += sc.scroll_y;
            }
        }
        cur = p.parent;
    }
    let x = b.x - sx;
    let y = b.y - sy;
    x + b.width < -2.0 || x > vw + 2.0 || y + b.height < -2.0 || y > vh + 2.0
}

fn visual_bounds_affecting_paint_changed(a: &PaintStyle, b: &PaintStyle) -> bool {
    a.box_shadow != b.box_shadow
        || a.secondary_shadow != b.secondary_shadow
        || a.shadow_stack != b.shadow_stack
        || (a.outline_width - b.outline_width).abs() > 1e-4
        || (a.outline_offset - b.outline_offset).abs() > 1e-4
        || (a.filter.blur_px - b.filter.blur_px).abs() > 1e-4
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal bulk-restyle handler threads resolved node IDs and bulk flags directly"
)]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "Internal hot helper passes independent bulk/container flags without wrapper allocation"
)]
fn apply_stylo_node_damage(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    sid: CssNodeId,
    dmg: StyleDamage,
    is_bulk: bool,
    has_size_containers: bool,
) {
    if inner.node(vid).is_none_or(|n| !n.alive() || n.is_anchor()) {
        return;
    }
    let is_synthetic = inner.node(vid).is_some_and(|n| n.is_synthetic_text_run());
    let (next_compiled, meta, has_stylo_paint) =
        extract_stylo_node_styles(inner, vid, sid, is_synthetic);

    let prev_node_style = inner.node(vid).map(|n| Rc::clone(&n.style));
    let is_initial = !inner.node(vid).is_some_and(|n| n.is_style_initialized());
    let has_layout_slot = inner.dom.sparse().layout_slot_nodes.contains(&vid);
    let prev_target_style = prev_node_style.map(|prev| {
        inner
            .dom
            .sparse()
            .last_target_styles
            .get(&vid)
            .cloned()
            .unwrap_or(prev)
    });
    let prev_bounds_affect = inner.node(vid).is_some_and(|n| {
        visual_bounds_affecting_paint_changed(&n.style.paint, &next_compiled.paint)
    });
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
        crate::view_tree::paint_scene::incremental_state::paint_needs_unbounded_upward(
            &next_compiled.paint,
        );
    let (next_layout, next_tr, next_fs, next_anims) = (
        next_compiled.layout,
        next_compiled.paint.transition,
        next_compiled.text.font_size,
        next_compiled.paint.animations,
    );
    let (prev_dp, _prev_layout, taffy_opt, text_changed) = write_styled_fields(
        inner,
        vid,
        dmg,
        has_layout_slot,
        next_compiled,
        meta,
        is_synthetic,
    );
    crate::view_tree::style_bridge::content_visibility::sync_node_content_visibility_meta(
        inner, vid, meta,
    );
    let is_size_container = has_size_containers && {
        let (ti, tb) = inner.style.stylo().container_type_axes(sid);
        ti || tb
    };
    inner
        .style
        .sync_size_container_tracking(vid, is_size_container);
    inner.sync_node_stacking_counters(vid);
    if needs_unbounded {
        inner.mark_unbounded_visual_upward(vid);
    }
    if !is_bulk && dmg != StyleDamage::Relayout && prev_bounds_affect {
        crate::view_tree::hit_test_geom::refresh_node_visual_bounds_upward(inner, vid);
    }
    finish_stylo_damage_transitions(
        inner,
        (vid, sid, dmg, taffy_opt),
        (prev_dp, next_layout, next_tr, next_fs, next_anims),
        (
            is_initial,
            is_bulk,
            has_layout_slot,
            has_stylo_paint,
            text_changed,
        ),
        prev_dp_sc,
        prev_target_style.as_deref(),
    );
}

fn finish_stylo_damage_transitions(
    inner: &mut ViewTreeInner,
    (vid, sid, dmg, taffy_opt): (
        NodeId,
        CssNodeId,
        StyleDamage,
        Option<krui_layout::LayoutNodeId>,
    ),
    (prev_dp, next_layout, next_tr, next_fs, next_anims): (
        (DisplayMode, PositionMode),
        LayoutStyle,
        krui_style::TransitionSpec,
        f32,
        krui_style::AnimationListRef,
    ),
    (is_initial, is_bulk, has_layout_slot, has_stylo_paint, text_changed): (
        bool,
        bool,
        bool,
        bool,
        bool,
    ),
    prev_dp_sc: (bool, bool, bool),
    prev_target_style: Option<&CompiledStyle>,
) {
    let snap_transition =
        is_initial || (is_bulk && is_node_offscreen_for_bulk_transition(inner, vid));
    if snap_transition {
        inner.dom.remove_active_paint_transition(vid);
        sync_semantic_visibility(inner, vid);
        if has_stylo_paint {
            sync_node_css_animations(inner, vid, next_anims);
        }
    } else if let Some(prev_target) = prev_target_style {
        commit_node_paint_transition_from_prev(inner, vid, &prev_target.paint);
    }
    if dmg == StyleDamage::Relayout {
        commit_relayout_damage(
            inner,
            vid,
            prev_dp,
            next_layout,
            next_tr,
            next_fs,
            taffy_opt,
            snap_transition,
            has_layout_slot,
            prev_target_style,
        );
    }
    inner.dom.sync_last_target_style(vid);
    if text_changed || dmg == StyleDamage::Relayout {
        sync_node_text_context(inner, vid);
    }
    let pseudo_changed = sync_pseudo_elements_for_node(inner, vid, sid);
    if !is_bulk {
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
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "Internal hot restyle writer splits independent slot and synthetic booleans"
)]
fn write_styled_fields(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    dmg: StyleDamage,
    has_layout_slot: bool,
    next_compiled: Rc<CompiledStyle>,
    meta: Option<krui_css_engine::BoxMeta>,
    is_synthetic: bool,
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
    let t_changed = node.style.text != next_compiled.text;
    if t_changed {
        node.cached_text_layout = None;
        node.last_shaped_key = 0;
    }
    if let Some(m) = meta {
        node.set_visibility_hidden(m.visibility_hidden);
        node.set_pointer_events_none(m.pointer_events_none);
    }
    let border_override = if !(dmg == StyleDamage::Relayout && !has_layout_slot) {
        match (
            node.style.layout.border_edges,
            next_compiled.layout.border_edges,
        ) {
            (Some(prev_edges), Some(next_edges))
                if (next_edges.bottom - prev_edges.bottom).abs() > 1e-4 =>
            {
                Some(next_edges.bottom)
            }
            _ => None,
        }
    } else {
        None
    };
    let can_share_directly = !is_synthetic
        && border_override.is_none()
        && ((dmg == StyleDamage::Relayout && !has_layout_slot)
            || node.style.layout == next_compiled.layout);
    if can_share_directly {
        node.style = next_compiled;
    } else if is_synthetic {
        if *node.style != *next_compiled {
            node.style = next_compiled;
        }
    } else {
        let st = Rc::make_mut(&mut node.style);
        st.paint = next_compiled.paint;
        st.text = next_compiled.text;
        if let Some(ov) = border_override {
            st.paint.border_bottom_override = Some(ov);
        }
        st.layout.z_index = next_compiled.layout.z_index;
        st.layout.has_z_index = next_compiled.layout.has_z_index;
        st.layout.scrollbar_width = next_compiled.layout.scrollbar_width;
    }
    node.set_style_initialized(true);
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
    prev_target_style: Option<&CompiledStyle>,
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
        commit_node_layout_transition(
            inner,
            vid,
            transition_spec,
            next_layout,
            font_size,
            prev_target_style,
        )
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
        let ViewTreeInner {
            dom, layout_engine, ..
        } = inner;
        dom.invalidate_all_text_caches(|tn| layout_engine.mark_dirty(tn));
        inner.mark_dirty();
    }
}
