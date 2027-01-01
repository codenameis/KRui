//! Scoped DOM mutation application and selector pre-filter dispatch for [`CssEngine`].

mod attr_sync;

use super::CssEngine;
use crate::atoms::AtomId;
use crate::restyle::{
    MutationKind, mark_has_anchors, mark_next_siblings_dirty, mark_prev_siblings_dirty,
    mark_single_node_dirty,
};
use crate::{CssDomMutation, CssNodeId};
use smallvec::SmallVec;

impl CssEngine {
    pub(super) fn apply_tree_mutation(&mut self, mutation: CssDomMutation) {
        match mutation {
            CssDomMutation::AppendChild { parent, child } => {
                if let (Some(p), Some(c)) =
                    (self.dom.resolve_live(parent), self.dom.resolve_live(child))
                {
                    self.attach_and_mark(p, c, None, false);
                }
            }
            CssDomMutation::InsertBefore {
                parent,
                child,
                before,
            } => {
                let b = before.and_then(|bid| self.dom.resolve_live(bid));
                if let (Some(p_idx), Some(c_idx)) =
                    (self.dom.resolve_live(parent), self.dom.resolve_live(child))
                {
                    self.attach_and_mark(p_idx, c_idx, b, true);
                }
            }
            CssDomMutation::DetachNode(node) => {
                if let Some(idx) = self.dom.resolve_live(node) {
                    let parent_opt = self.dom.slots[idx as usize].parent();
                    let prev_sib = self.dom.slots[idx as usize].prev_sibling();
                    let next_sib = self.dom.slots[idx as usize].next_sibling();
                    self.dom.detach_index(idx);
                    self.restyle.clear_slot(idx);
                    self.restyle.ensure_capacity(self.dom.slots.len());
                    crate::restyle::mark_subtree_dirty(
                        &mut self.dom,
                        &mut self.restyle.has_dirty_descendant,
                        idx,
                    );
                    self.mark_detached_neighbors(parent_opt, prev_sib, next_sib);
                }
            }
            CssDomMutation::DisposeSubtree(node) => {
                if let Some(idx) = self.dom.resolve_live(node) {
                    let parent_opt = self.dom.slots[idx as usize].parent();
                    let prev_sib = self.dom.slots[idx as usize].prev_sibling();
                    let next_sib = self.dom.slots[idx as usize].next_sibling();
                    for d_idx in self.dom.dispose_subtree(idx) {
                        self.restyle.clear_slot(d_idx);
                    }
                    self.mark_detached_neighbors(parent_opt, prev_sib, next_sib);
                }
            }
            CssDomMutation::ReplaceChildren { parent, children } => {
                self.apply_replace_children_mutation(parent, &children);
            }
            _ => {}
        }
    }

    fn attach_and_mark(&mut self, p_idx: u32, c_idx: u32, before: Option<u32>, is_insert: bool) {
        let old_parent = self.dom.slots[c_idx as usize].parent();
        let old_prev = self.dom.slots[c_idx as usize].prev_sibling();
        let old_next = self.dom.slots[c_idx as usize].next_sibling();
        let prev_empty_parent = self.dom.is_slot_empty(p_idx);
        if is_insert {
            self.dom.insert_before(p_idx, c_idx, before, &self.atoms);
        } else {
            self.dom.append_child(p_idx, c_idx, &self.atoms);
        }
        if old_parent.is_some() {
            self.mark_detached_neighbors(old_parent, old_prev, old_next);
        }
        self.restyle
            .mark_mutation(&mut self.dom, &self.rules, c_idx, MutationKind::Structural);
        if prev_empty_parent && self.rules.selector_deps.sibling_deps.tracks_empty() {
            self.restyle.ensure_capacity(self.dom.slots.len());
            mark_next_siblings_dirty(&mut self.dom, &mut self.restyle.has_dirty_descendant, p_idx);
        }
        self.restyle.mark_single(&mut self.dom, p_idx);
    }

    fn apply_replace_children_mutation(&mut self, parent: CssNodeId, children: &[CssNodeId]) {
        let Some(p_idx) = self.dom.resolve_live(parent) else {
            return;
        };
        let report = self.dom.replace_children(p_idx, children, &self.atoms);
        self.restyle.ensure_capacity(self.dom.slots.len());
        for (old_p, old_prev, old_next) in report.detached_from {
            self.mark_detached_neighbors(old_p, old_prev, old_next);
        }
        for ex_idx in report.detached_old {
            self.restyle.clear_slot(ex_idx);
            crate::restyle::mark_subtree_dirty(
                &mut self.dom,
                &mut self.restyle.has_dirty_descendant,
                ex_idx,
            );
        }
        for c_idx in report.linked {
            crate::restyle::mark_subtree_dirty(
                &mut self.dom,
                &mut self.restyle.has_dirty_descendant,
                c_idx,
            );
        }
        if report.prev_empty != report.now_empty {
            if self.rules.selector_deps.uses_empty() {
                mark_single_node_dirty(
                    &mut self.dom,
                    &mut self.restyle.has_dirty_descendant,
                    p_idx,
                );
            }
            if self.rules.selector_deps.sibling_deps.tracks_empty() {
                mark_next_siblings_dirty(
                    &mut self.dom,
                    &mut self.restyle.has_dirty_descendant,
                    p_idx,
                );
            }
        }
        self.invalidate_parent_has_scope(p_idx);
        self.restyle.mark_single(&mut self.dom, p_idx);
    }

    fn mark_detached_neighbors(
        &mut self,
        parent_opt: Option<u32>,
        prev_sib: Option<u32>,
        next_sib: Option<u32>,
    ) {
        self.restyle.ensure_capacity(self.dom.slots.len());
        let deps = &self.rules.selector_deps;
        let has_dirty = &mut self.restyle.has_dirty_descendant;

        if deps.uses_siblings() || deps.has_deps.uses_sibling_combinator() {
            if let Some(sib) = next_sib {
                crate::restyle::mark_subtree_dirty(&mut self.dom, has_dirty, sib);
                mark_next_siblings_dirty(&mut self.dom, has_dirty, sib);
            }
            if (deps.uses_reverse_structural() || deps.has_deps.uses_sibling_combinator())
                && prev_sib.is_some()
                && let Some(psib) = prev_sib
            {
                crate::restyle::mark_subtree_dirty(&mut self.dom, has_dirty, psib);
                mark_prev_siblings_dirty(&mut self.dom, has_dirty, psib);
            }
        }
        if let Some(p) = parent_opt {
            let neighbor_moved = prev_sib
                .is_some_and(|s| self.dom.slots[s as usize].parent() != Some(p))
                || next_sib.is_some_and(|s| self.dom.slots[s as usize].parent() != Some(p));
            if neighbor_moved && (deps.uses_siblings() || deps.has_deps.uses_sibling_combinator()) {
                let mut ch = self.dom.slots[p as usize].first_child();
                while let Some(c_idx) = ch {
                    let next = self.dom.slots[c_idx as usize].next_sibling();
                    crate::restyle::mark_subtree_dirty(&mut self.dom, has_dirty, c_idx);
                    ch = next;
                }
            }
            if deps.uses_empty() && self.dom.is_slot_empty(p) {
                mark_single_node_dirty(&mut self.dom, has_dirty, p);
                if deps.sibling_deps.tracks_empty() {
                    mark_next_siblings_dirty(&mut self.dom, has_dirty, p);
                }
            }
            if deps.uses_has() {
                self.invalidate_parent_has_scope(p);
            }
        }
    }

    fn invalidate_parent_has_scope(&mut self, p_idx: u32) {
        if !self.rules.selector_deps.uses_has() {
            return;
        }
        let has_deps = &self.rules.selector_deps.has_deps;
        let has_dirty = &mut self.restyle.has_dirty_descendant;
        if self.dom.slots.get(p_idx as usize).is_some_and(|s| {
            s.is_alive()
                && s.is_element()
                && has_deps.anchor_might_match(s.tag, s.id_attr(), self.dom.slot_classes(p_idx))
        }) {
            crate::restyle::mark_subtree_dirty(&mut self.dom, has_dirty, p_idx);
            if has_deps.anchor_has_sibling_after() {
                mark_next_siblings_dirty(&mut self.dom, has_dirty, p_idx);
            }
        }
        mark_has_anchors(&mut self.dom, has_dirty, &self.rules, p_idx);
    }

    pub(super) fn apply_attr_mutation(&mut self, mutation: CssDomMutation) {
        match mutation {
            CssDomMutation::SetTag {
                node,
                tag_name,
                namespace,
            } => {
                if let Some(idx) = self.dom.resolve_live(node)
                    && self.dom.set_tag(idx, &mut self.atoms, &tag_name, namespace)
                {
                    self.restyle.mark_mutation(
                        &mut self.dom,
                        &self.rules,
                        idx,
                        MutationKind::Structural,
                    );
                }
            }
            CssDomMutation::SetClasses { node, classes } => {
                self.apply_classes_mutation(node, &classes);
            }
            CssDomMutation::SetId { node, id } => {
                if let Some(idx) = self.dom.resolve_live(node) {
                    let old_id = self.dom.slots[idx as usize].id_attr();
                    if self.dom.set_id(idx, &mut self.atoms, id.as_deref()) {
                        let new_id = self.dom.slots[idx as usize].id_attr();
                        self.restyle.mark_mutation(
                            &mut self.dom,
                            &self.rules,
                            idx,
                            MutationKind::Id {
                                old: old_id,
                                new: new_id,
                            },
                        );
                    }
                }
            }
            CssDomMutation::SetAttributes { node, attrs } => {
                self.apply_attributes_mutation(node, &attrs);
            }
            CssDomMutation::SetSingleAttribute { node, name, value } => {
                self.apply_single_attr_mutation(node, &name, value.as_deref());
            }
            _ => {}
        }
    }

    fn apply_classes_mutation(&mut self, node: CssNodeId, classes: &[String]) {
        let Some(idx) = self.dom.resolve_live(node) else {
            return;
        };
        let old_cls: SmallVec<[AtomId; 4]> = SmallVec::from_slice(self.dom.slot_classes(idx));
        if !self.dom.set_classes(idx, &mut self.atoms, classes) {
            return;
        }
        let _ = self.mark_class_diff_dirty(idx, &old_cls);
    }

    fn mark_class_diff_dirty(&mut self, idx: u32, old_cls: &[AtomId]) -> bool {
        let changed = collect_changed_classes(old_cls, self.dom.slot_classes(idx));
        if classes_watched(&changed, &self.rules) {
            self.restyle.mark_mutation(
                &mut self.dom,
                &self.rules,
                idx,
                MutationKind::Class { changed: &changed },
            );
            true
        } else {
            self.restyle.record_skip();
            false
        }
    }

    /// Replaces `node`'s CSS class tokens without allocating `Vec<String>`, returning `true` when restyle work was queued.
    pub fn set_element_classes_if_changed(&mut self, node: CssNodeId, classes: &[&str]) -> bool {
        let Some(idx) = self.dom.resolve_live(node) else {
            return false;
        };
        let old_cls: SmallVec<[AtomId; 4]> = SmallVec::from_slice(self.dom.slot_classes(idx));
        if !self
            .dom
            .set_classes_iter(idx, &mut self.atoms, classes.iter().copied())
        {
            return false;
        }
        self.mark_class_diff_dirty(idx, &old_cls)
    }

    /// Toggles a single CSS class token on `node`, returning `true` when restyle work was queued.
    pub fn toggle_element_class(
        &mut self,
        node: CssNodeId,
        class_name: &str,
        enabled: bool,
    ) -> bool {
        let Some(idx) = self.dom.resolve_live(node) else {
            return false;
        };
        let Some(atom) = self
            .dom
            .toggle_class(idx, &mut self.atoms, class_name, enabled)
        else {
            return false;
        };
        let changed = [atom];
        if classes_watched(&changed, &self.rules) {
            self.restyle.mark_mutation(
                &mut self.dom,
                &self.rules,
                idx,
                MutationKind::Class { changed: &changed },
            );
            true
        } else {
            self.restyle.record_skip();
            false
        }
    }

    /// Returns the resolved CSS class token strings currently stored on `node`.
    pub fn element_classes(&self, node: CssNodeId) -> Vec<String> {
        let Some(idx) = self.dom.resolve_live(node) else {
            return Vec::new();
        };
        self.dom
            .slot_classes(idx)
            .iter()
            .map(|&atom| self.atoms.as_str(atom).to_string())
            .collect()
    }
}

fn collect_changed_classes(old_cls: &[AtomId], new_cls: &[AtomId]) -> SmallVec<[AtomId; 4]> {
    let mut out = SmallVec::new();
    for &c in old_cls {
        if !new_cls.contains(&c) && !out.contains(&c) {
            out.push(c);
        }
    }
    for &c in new_cls {
        if !old_cls.contains(&c) && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

fn classes_watched(changed: &[AtomId], rules: &crate::rule_index::RuleIndex) -> bool {
    let deps = &rules.selector_deps;
    deps.tracks_class_attr()
        || deps.has_deps.arg_deps.tracks_class_attr()
        || changed
            .iter()
            .any(|&c| deps.watches_class(c) || deps.has_deps.arg_deps.matches_class(c))
}
