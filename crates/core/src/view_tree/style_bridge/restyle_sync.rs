//! Incremental Stylo cascade restyle flushing, DOM/state/attr synchronization, and `@font-face` syncing.

mod apply;
mod restyle_commit;
use apply::{apply_stylo_node_damage, RestylePassFlags};

use crate::view_tree::pointer_vars::is_pseudo_node;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_css_engine::{CssDomMutation, CssNodeId, ElementAttr, ElementNamespace, StyleDamage};
use restyle_commit::sync_keyframes_and_fonts;

pub(crate) use crate::view_tree::pseudo_sync::compute_dom_element_state;

pub(crate) fn sync_stylo_children_for_container(
    inner: &mut ViewTreeInner,
    container: Option<NodeId>,
) {
    let (stylo_parent, stylo_children) = match container {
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
            let mut out = Vec::with_capacity(pnode.children.len() + 1);
            if let Some(tid) = pnode.text_stylo_node {
                out.push(tid);
            }
            collect_stylo_children_flat(inner, &pnode.children, &mut out);
            (ps, out)
        }
        None => {
            let roots = inner.dom.roots();
            let mut out = Vec::with_capacity(roots.len());
            collect_stylo_children_flat(inner, roots, &mut out);
            (inner.style.stylo_body_root(), out)
        }
    };
    inner
        .style
        .stylo_mut()
        .apply_mutation(CssDomMutation::ReplaceChildren {
            parent: stylo_parent,
            children: stylo_children,
        });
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
            collect_stylo_children_flat(inner, &cn.children, out);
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
                .filter(|(k, _)| k != "style")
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
    inner.style.auto_quarantine_mut().mark_needs_rescan();
}

pub(crate) fn notify_single_node_selector_state(
    inner: &mut ViewTreeInner,
    id: NodeId,
) -> Option<NodeId> {
    let (stylo_id, prev_state, parent) = inner
        .node(id)
        .filter(|n| n.alive())
        .map(|n| (n.stylo_node, n.last_stylo_state, n.parent))?;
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
    parent
}

pub(crate) fn notify_selector_state_change(inner: &mut ViewTreeInner, node_id: NodeId) {
    let mut cur = Some(node_id);
    while let Some(id) = cur {
        cur = notify_single_node_selector_state(inner, id);
    }
}

pub(crate) fn notify_children_mutation_inner(inner: &mut ViewTreeInner, parent: Option<NodeId>) {
    sync_stylo_children_for_container(inner, parent);
    inner.style.mark_stylo_dirty();
    inner.style.auto_quarantine_mut().mark_needs_rescan();
    if let Some(pid) = parent {
        inner.mark_node_structure_dirty(pid);
    } else {
        inner.mark_dirty();
    }
}

pub(crate) fn sync_viewport_and_flush_restyle(inner: &mut ViewTreeInner, vw: f32, vh: f32) -> bool {
    let t0 = crate::view_tree::paint_scene::incremental_state::probe_now();
    let mut viewport_changed = false;
    if inner.style.sync_viewport(vw, vh) {
        inner.mark_dirty();
        viewport_changed = true;
    }
    flush_pending_restyle(inner);
    let elapsed = crate::view_tree::paint_scene::incremental_state::probe_elapsed_us(t0);
    inner.dirty.add_restyle_us(elapsed);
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
    let flags = RestylePassFlags {
        is_bulk: damaged.len() > 256,
        has_size_containers: inner.style.stylo().has_size_containers(),
    };
    for (vid, sid, dmg) in damaged {
        apply_stylo_node_damage(inner, vid, sid, dmg, flags);
    }
    if flags.is_bulk {
        inner.mark_dirty();
    }
    if sync_kf_fonts {
        sync_keyframes_and_fonts(inner);
    }
}

pub(crate) fn reapply_node_style_from_stylo(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    relayout: bool,
) {
    let Some(sid) = inner
        .node(vid)
        .filter(|n| n.alive())
        .and_then(|n| n.stylo_node)
    else {
        return;
    };
    let dmg = if relayout {
        StyleDamage::Relayout
    } else {
        StyleDamage::Repaint
    };
    let flags = RestylePassFlags {
        is_bulk: false,
        has_size_containers: inner.style.stylo().has_size_containers(),
    };
    apply_stylo_node_damage(inner, vid, sid, dmg, flags);
    if relayout
        && !inner.dom.sparse().layout_slot_nodes.contains(&vid)
        && !inner
            .dom
            .sparse()
            .active_layout_transitions
            .contains_key(&vid)
        && !inner.style.has_tier2_keyframe_node(vid)
    {
        if let Some((tn, lay)) = inner
            .node(vid)
            .and_then(|n| n.taffy_node.map(|t| (t, n.style.layout)))
        {
            crate::view_tree::semantics::set_effective_taffy_layout(inner, vid, tn, lay);
            inner.layout_engine.mark_dirty(tn);
            inner.mark_node_structure_dirty(vid);
        }
    }
}

pub(super) fn finish_replace_author_stylesheets(inner: &mut ViewTreeInner) {
    let cv_nodes = inner.style.content_visibility().tracked_nodes();
    for vid in cv_nodes {
        if let Some(tn) = inner
            .node(vid)
            .filter(|n| n.alive())
            .and_then(|n| n.taffy_node)
        {
            inner
                .layout_engine
                .set_content_visibility_skip(tn, false, (None, None));
            inner.layout_engine.mark_dirty(tn);
        }
    }
    inner.style.content_visibility_mut().clear();
    inner.dom.clear_transitions();
    inner.dirty.clear_paint_slots();
    let (vw, vh) = inner.style.last_viewport();
    let _ = sync_viewport_and_flush_restyle(inner, vw, vh);
    if inner.style.stylo().has_container_queries()
        || inner.style.stylo().has_size_containers()
        || inner.style.has_content_visibility_auto()
    {
        let taffy_nodes: Vec<_> = inner
            .dom
            .nodes()
            .iter()
            .filter(|n| n.alive())
            .filter_map(|n| n.taffy_node)
            .collect();
        for tn in taffy_nodes {
            inner.layout_engine.mark_dirty(tn);
        }
    }
    inner.mark_dirty();
}
