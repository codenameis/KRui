//! Subtree unmounting, slot recycling, and full-tree reset lifecycle helpers.

use crate::view_tree::{A11yId, NodeId, ViewTree, ViewTreeInner};
use krui_signals::{Effect, Scope};
use std::collections::HashSet;

impl ViewTreeInner {
    pub(crate) fn reset_for_replace_root(
        &mut self,
        next_scope: Scope,
    ) -> (Scope, Vec<Effect>, Vec<Scope>) {
        let out = self.dom.reset_for_replace_root(next_scope);
        self.style.reset_for_tree_replace(&out.stylo_to_dispose);
        self.layout_engine = krui_css_engine::layout::LayoutEngine::new();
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
    inner.dirty.clear_compositor_layer(id);
    inner.dirty.clear_subtree_visual_bounds(id);
    let idx = id.index as usize;
    inner.dec_stacking_counters_before_unmount(idx);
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
    let (effects, scopes) = unmount_nodes_batch_inner(inner, &[node_id]);
    Some((effects, scopes))
}

pub(crate) fn unmount_nodes_batch_inner(
    inner: &mut ViewTreeInner,
    root_ids: &[NodeId],
) -> (Vec<Effect>, Vec<Scope>) {
    let mut seen = HashSet::with_capacity(root_ids.len());
    let mut to_remove = Vec::with_capacity(root_ids.len());
    for &rid in root_ids {
        collect_unmount_recursive(inner, rid, &mut seen, &mut to_remove);
    }
    if to_remove.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let surviving_parents = detach_top_roots_from_surviving_parents(inner, &seen, root_ids);
    let mut all_effects = Vec::new();
    let mut all_scopes = Vec::new();
    let mut any_fixed = false;
    let removed_count = to_remove.len();
    for id in to_remove {
        any_fixed |= cleanup_unmounted_descendant_links(inner, id, &seen);
        let (effs, scps) = release_node_slot(inner, id);
        all_effects.extend(effs);
        all_scopes.extend(scps);
    }
    finalize_batch_unmount_parents(inner, &surviving_parents, any_fixed);
    if inner.dom.maybe_compact_after_unmount() {
        inner.style.compact_after_unmount();
    } else if removed_count >= 32 {
        inner.style.prune_dead_caches_after_unmount();
    }
    (all_effects, all_scopes)
}

fn detach_top_roots_from_surviving_parents(
    inner: &mut ViewTreeInner,
    seen: &HashSet<NodeId>,
    root_ids: &[NodeId],
) -> Vec<Option<NodeId>> {
    let mut top_remove = HashSet::with_capacity(root_ids.len());
    let mut parents = Vec::new();
    let mut seen_parents = HashSet::new();
    let mut root_level = false;
    for &rid in root_ids {
        let Some(n) = inner.node(rid) else { continue };
        let parent_id = n.parent;
        if parent_id.is_some_and(|pid| seen.contains(&pid)) {
            continue;
        }
        top_remove.insert(rid);
        if parent_id.is_none() {
            root_level = true;
        }
        if seen_parents.insert(parent_id) {
            parents.push(parent_id);
        }
    }
    if root_level {
        inner.dom.remove_roots_batch(&top_remove);
    }
    for &pid_opt in &parents {
        if let Some(pid) = pid_opt
            && let Some(pnode) = inner.node_mut(pid)
        {
            pnode.children.retain(|c| !top_remove.contains(c));
        }
    }
    parents
}

fn cleanup_unmounted_descendant_links(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    seen: &HashSet<NodeId>,
) -> bool {
    if let Some(host_id) = inner
        .dom
        .sparse()
        .pseudo_pointer
        .get(&node_id)
        .filter(|e| e.pseudo_kind == Some(crate::view_tree::dom::dom_store::PseudoKind::Backdrop))
        .and_then(|e| e.pseudo_host)
        && !seen.contains(&host_id)
        && let Some(host_entry) = inner.dom.sparse_mut().pseudo_pointer.get_mut(&host_id)
        && host_entry.backdrop_pseudo == Some(node_id)
    {
        host_entry.backdrop_pseudo = None;
    }
    inner.dom.unregister_fixed_node(node_id);
    inner
        .node(node_id)
        .is_some_and(|n| n.style.layout.position == krui_style::PositionMode::Fixed)
}

fn finalize_batch_unmount_parents(
    inner: &mut ViewTreeInner,
    parents: &[Option<NodeId>],
    any_fixed: bool,
) {
    let mut root_synced = false;
    for &parent_id in parents {
        if parent_id.is_none() {
            root_synced = true;
        }
        crate::view_tree::layout_modes::sync_after_dom_detach(
            inner,
            parent_id,
            any_fixed && !root_synced,
        );
        if any_fixed {
            root_synced = true;
        }
        crate::view_tree::sync::notify_children_mutation_inner(inner, parent_id);
        if let Some(pid) = parent_id {
            inner.mark_node_structure_dirty(pid);
        } else {
            inner.mark_dirty();
        }
    }
    if any_fixed && !root_synced {
        crate::view_tree::layout_modes::sync_root_and_fixed_taffy(inner);
    }
}

pub(crate) fn dispose_deferred_handles(effects: Vec<Effect>, scopes: Vec<Scope>) {
    for eff in effects {
        eff.dispose();
    }
    for scope in scopes {
        scope.dispose();
    }
}

pub(crate) fn unmount_node_subtree(inner: &mut ViewTreeInner, node_id: NodeId) {
    if let Some((effects, scopes)) = unmount_node_inner(inner, node_id) {
        inner.dom.defer_disposals(effects, scopes);
    }
}

impl ViewTree {
    pub(crate) fn attach_effect(&self, id: NodeId, effect: Effect) {
        let attached = {
            let mut inner = self.inner.borrow_mut();
            if inner.node(id).is_some() {
                inner.push_effect(id, effect);
                true
            } else {
                false
            }
        };
        if !attached {
            effect.dispose();
        }
        self.drain_deferred_disposals();
    }

    pub(crate) fn drain_deferred_disposals(&self) {
        let (effects, scopes) = self.inner.borrow_mut().dom.take_deferred_disposals();
        if !effects.is_empty() || !scopes.is_empty() {
            dispose_deferred_handles(effects, scopes);
        }
    }

    /// Unmounts `node_id`, any nested `<if>`/`<for>` anchor subtrees, and all sparse component entries.
    pub fn unmount(&mut self, node_id: NodeId) -> bool {
        let Some((effects, scopes)) = unmount_node_inner(&mut self.inner.borrow_mut(), node_id)
        else {
            self.drain_deferred_disposals();
            return false;
        };
        dispose_deferred_handles(effects, scopes);
        self.drain_deferred_disposals();
        true
    }

    /// Batch-unmounts multiple sibling or independent subtrees in one O(total subtree nodes) pass.
    pub fn unmount_batch(&mut self, node_ids: &[NodeId]) {
        if node_ids.is_empty() {
            return;
        }
        let (effects, scopes) = unmount_nodes_batch_inner(&mut self.inner.borrow_mut(), node_ids);
        dispose_deferred_handles(effects, scopes);
        self.drain_deferred_disposals();
    }
}

fn collect_unmount_recursive(
    inner: &ViewTreeInner,
    cur: NodeId,
    seen: &mut HashSet<NodeId>,
    out: &mut Vec<NodeId>,
) {
    let Some(n) = inner.node(cur) else {
        return;
    };
    if !seen.insert(cur) {
        return;
    }
    if let Some(bd) = inner
        .dom
        .sparse()
        .pseudo_pointer
        .get(&cur)
        .and_then(|e| e.backdrop_pseudo)
    {
        collect_unmount_recursive(inner, bd, seen, out);
    }
    if let Some(anchor) = inner.anchor(cur) {
        for &mounted in &anchor.mounted_nodes {
            collect_unmount_recursive(inner, mounted, seen, out);
        }
    }
    for &child in &n.children {
        collect_unmount_recursive(inner, child, seen, out);
    }
    out.push(cur);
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
            crate::view_tree::ElementAttrs::default(),
            CompiledStyle::default(),
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let mut neg = CompiledStyle::default();
        neg.layout.has_z_index = true;
        neg.layout.z_index = -5;
        tree.create_compiled_node(
            None,
            "div",
            crate::view_tree::ElementAttrs::default(),
            neg,
            crate::view_tree::ElementRoleFlags::NONE,
        );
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

    #[test]
    fn mass_unmount_compacts_dom_and_css_arenas() {
        let mut tree = ViewTree::new();
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let mut children = Vec::with_capacity(4_000);
        for i in 0..4_000 {
            let child = tree.create_element_node(
                Some(root),
                "div",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            tree.set_static_text(child, &format!("row-{i}"));
            children.push(child);
        }
        let before_dom_cap = tree.retained_node_arena_capacity();
        let before_css_cap = tree.inner.borrow().style.stylo().arena_capacity();
        assert!(before_dom_cap >= 4_000);
        assert!(before_css_cap >= 4_000);

        tree.unmount_batch(&children);

        let after_dom_cap = tree.retained_node_arena_capacity();
        let after_css_cap = tree.inner.borrow().style.stylo().arena_capacity();
        assert!(
            after_dom_cap < before_dom_cap / 2,
            "expected DOM arena compaction: {before_dom_cap} -> {after_dom_cap}"
        );
        assert!(
            after_css_cap < before_css_cap / 2,
            "expected CSS arena compaction: {before_css_cap} -> {after_css_cap}"
        );
        assert!(tree.node_text(children[0]).is_none());
        assert!(tree.node_text(children[3_999]).is_none());

        for _ in 0..50 {
            tree.create_element_node(
                Some(root),
                "div",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
        }
        assert_eq!(tree.node_count(), 51);
    }

    #[test]
    fn bounded_cached_text_layouts_evicts_under_low_memory_profile() {
        let mut tree = ViewTree::new();
        tree.set_memory_budget_profile(krui_scene::MemoryBudgetProfile::LowMemory);
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        for i in 0..700 {
            let item = tree.create_element_node(
                Some(root),
                "div",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            tree.set_static_text(item, &format!("unique item #{i} text payload"));
        }
        let mut scene = krui_scene::PaintScene::new(800, 600, krui_style::Color::WHITE);
        drop(tree.build_paint_scene_with_damage_into(800, 600, &mut scene));
        assert!(
            tree.node_cached_text_layout_count()
                <= krui_scene::ResolvedMemoryBudget::LOW_MEMORY.max_cached_text_layouts
        );
    }

    #[test]
    fn unmount_node_subtree_defers_scope_cleanup_outside_refmut() {
        krui_signals::ReactiveSession::new().enter(|| {
            let mut tree = ViewTree::new();
            let node = tree.create_element_node(
                None,
                "button",
                None,
                None,
                crate::view_tree::ElementRoleFlags::BUTTON,
            );
            assert!(tree.set_node_pointer_capture(node));
            let ran = std::rc::Rc::new(std::cell::Cell::new(false));
            let ran_c = std::rc::Rc::clone(&ran);
            let scope = Scope::new();
            let weak = std::rc::Rc::downgrade(&tree.inner);
            scope.on_cleanup(move || {
                ran_c.set(true);
                if let Some(rc) = weak.upgrade() {
                    let mut t = ViewTree { inner: rc };
                    assert!(!t.release_node_pointer_capture(node));
                }
            });
            tree.inner
                .borrow_mut()
                .dom
                .sparse_mut()
                .directive_scopes
                .entry(node)
                .or_default()
                .push(scope);
            {
                let mut inner = tree.inner.borrow_mut();
                unmount_node_subtree(&mut inner, node);
            }
            tree.drain_deferred_disposals();
            assert!(ran.get());
            assert!(!tree.release_node_pointer_capture(node));
        });
    }
}
