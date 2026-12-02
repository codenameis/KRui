//! Subtree unmounting, slot recycling, and full-tree reset lifecycle helpers.

use crate::view_tree::{A11yId, NodeId, ViewTree, ViewTreeInner};
use krui_signals::{Effect, Scope};

impl ViewTreeInner {
    pub(crate) fn reset_for_replace_root(
        &mut self,
        next_scope: Scope,
    ) -> (Scope, Vec<Effect>, Vec<Scope>) {
        let out = self.dom.reset_for_replace_root(next_scope);
        self.style.reset_for_tree_replace(&out.stylo_to_dispose);
        self.layout_engine = krui_layout::LayoutEngine::new();
        self.a11y_engine = krui_a11y::AccessibilityEngine::new();
        self.interaction.reset_for_tree_replace();
        self.dirty.reset();
        (out.old_scope, out.leftover_effects, out.leftover_scopes)
    }
}

pub(crate) fn release_node_slot(
    inner: &mut ViewTreeInner,
    id: NodeId,
) -> (Vec<Effect>, Vec<Scope>) {
    inner.interaction.release_unmounted_node(id);
    inner.a11y_engine.unregister_focusable(A11yId::from(id).0);
    inner.dirty.remove_cached_node(id);
    let idx = id.index as usize;
    crate::view_tree::paint_scene::retained_cache::dec_stacking_counters_before_unmount(inner, idx);
    let released = inner.dom.release_slot(id);
    inner
        .style
        .dispose_node_stylo(id, released.stylo_node, released.text_stylo_node);
    if let Some(tn) = released.taffy_node {
        inner.layout_engine.remove_node(tn);
    }
    (released.effects, released.scopes)
}

pub(crate) fn unmount_node_inner(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
) -> Option<(Vec<Effect>, Vec<Scope>)> {
    inner.node(node_id)?;
    let parent_id = inner.node(node_id).and_then(|n| n.parent);
    let to_remove = collect_unmount_postorder(inner, node_id);
    let mut all_effects = Vec::new();
    let mut all_scopes = Vec::new();
    for id in to_remove {
        detach_node_from_parent(inner, id);
        let (effs, scps) = release_node_slot(inner, id);
        all_effects.extend(effs);
        all_scopes.extend(scps);
    }
    crate::view_tree::sync::notify_children_mutation_inner(inner, parent_id);
    if let Some(pid) = parent_id {
        inner.mark_node_structure_dirty(pid);
    } else {
        inner.mark_dirty();
    }
    Some((all_effects, all_scopes))
}

pub(crate) fn unmount_node_subtree(inner: &mut ViewTreeInner, node_id: NodeId) {
    if let Some((effects, scopes)) = unmount_node_inner(inner, node_id) {
        for eff in effects {
            eff.dispose();
        }
        for scope in scopes {
            scope.dispose();
        }
    }
}

impl ViewTree {
    /// Unmounts `node_id`, any nested `<if>`/`<for>` anchor subtrees, and all sparse component entries.
    pub fn unmount(&mut self, node_id: NodeId) -> bool {
        let Some((effects, scopes)) = unmount_node_inner(&mut self.inner.borrow_mut(), node_id)
        else {
            return false;
        };
        for eff in effects {
            eff.dispose();
        }
        for scope in scopes {
            scope.dispose();
        }
        true
    }
}

pub(crate) fn collect_unmount_postorder(inner: &ViewTreeInner, root_id: NodeId) -> Vec<NodeId> {
    let mut visited = Vec::new();
    collect_unmount_recursive(inner, root_id, &mut visited);
    visited
}

fn collect_unmount_recursive(inner: &ViewTreeInner, cur: NodeId, out: &mut Vec<NodeId>) {
    let Some(n) = inner.node(cur) else {
        return;
    };
    if out.contains(&cur) {
        return;
    }
    if let Some(bd) = crate::view_tree::pointer_vars::backdrop_pseudo_of(inner, cur) {
        collect_unmount_recursive(inner, bd, out);
    }
    if let Some(anchor) = inner.anchor(cur) {
        for &mounted in &anchor.mounted_nodes {
            collect_unmount_recursive(inner, mounted, out);
        }
    }
    for &child in &n.children {
        collect_unmount_recursive(inner, child, out);
    }
    if !out.contains(&cur) {
        out.push(cur);
    }
}

pub(crate) fn detach_node_from_parent(inner: &mut ViewTreeInner, node_id: NodeId) {
    if let Some(host_id) = inner
        .dom
        .sparse()
        .pseudo_pointer
        .get(&node_id)
        .filter(|e| e.is_backdrop)
        .and_then(|e| e.pseudo_host)
    {
        if let Some(host_entry) = inner.dom.sparse_mut().pseudo_pointer.get_mut(&host_id) {
            if host_entry.backdrop_pseudo == Some(node_id) {
                host_entry.backdrop_pseudo = None;
            }
        }
    }
    let Some((target_taffy, parent_id, was_fixed)) = inner.node(node_id).map(|n| {
        (
            n.taffy_node,
            n.parent,
            n.style.layout.position == krui_style::PositionMode::Fixed,
        )
    }) else {
        return;
    };
    inner.dom.unregister_fixed_node(node_id);
    if let Some(tn) = target_taffy {
        let parent_taffy = parent_id.and_then(|pid| inner.node(pid)?.taffy_node);
        if parent_id.is_none() || parent_taffy.is_some() {
            inner.layout_engine.remove_child(parent_taffy, tn);
        }
    }
    if let Some(pid) = parent_id {
        if let Some(pnode) = inner.node_mut(pid) {
            pnode.children.retain(|&c| c != node_id);
        }
    } else {
        inner.dom.remove_root(node_id);
    }
    crate::view_tree::layout_modes::sync_after_dom_detach(inner, parent_id, was_fixed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::CompiledStyle;

    #[test]
    fn reset_for_replace_root_clears_stacking_counters() {
        let mut tree = ViewTree::new();
        tree.create_compiled_node(
            None,
            "dialog",
            None,
            None,
            CompiledStyle::default(),
            false,
            false,
            false,
            false,
        );
        let mut neg = CompiledStyle::default();
        neg.layout.has_z_index = true;
        neg.layout.z_index = -5;
        tree.create_compiled_node(None, "div", None, None, neg, false, false, false, false);
        assert!(tree.inner.borrow().dirty.has_live_dialogs());
        assert!(tree.inner.borrow().dirty.has_live_neg_z());

        let (old_scope, effects, scopes) =
            tree.inner.borrow_mut().reset_for_replace_root(Scope::new());
        old_scope.dispose();
        for eff in effects {
            eff.dispose();
        }
        for scope in scopes {
            scope.dispose();
        }
        assert!(!tree.inner.borrow().dirty.has_live_dialogs());
        assert!(!tree.inner.borrow().dirty.has_live_neg_z());
    }
}
