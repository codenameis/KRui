//! Scoped DOM mutation application and selector pre-filter dispatch for [`CssEngine`].

use super::CssEngine;
use crate::atoms::AtomId;
use crate::restyle::{
    mark_has_anchors, mark_next_siblings_dirty, mark_prev_siblings_dirty, mark_single_node_dirty,
    MutationKind,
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
                    let prev_empty_parent = self.dom.slots[p as usize].first_child().is_none();
                    self.dom.append_child(p, c, &self.atoms);
                    self.restyle.mark_mutation(
                        &mut self.dom,
                        &self.rules,
                        c,
                        MutationKind::Structural,
                    );
                    if prev_empty_parent && self.rules.selector_deps.sibling_deps.tracks_empty() {
                        self.restyle.ensure_capacity(self.dom.slots.len());
                        mark_next_siblings_dirty(
                            &mut self.dom,
                            &mut self.restyle.has_dirty_descendant,
                            p,
                        );
                    }
                    self.restyle.mark_single(&mut self.dom, p);
                }
            }
            CssDomMutation::InsertBefore {
                parent,
                child,
                before,
            } => {
                let p = self.dom.resolve_live(parent);
                let c = self.dom.resolve_live(child);
                let b = before.and_then(|bid| self.dom.resolve_live(bid));
                if let (Some(p_idx), Some(c_idx)) = (p, c) {
                    let prev_empty_parent = self.dom.slots[p_idx as usize].first_child().is_none();
                    self.dom.insert_before(p_idx, c_idx, b, &self.atoms);
                    self.restyle.mark_mutation(
                        &mut self.dom,
                        &self.rules,
                        c_idx,
                        MutationKind::Structural,
                    );
                    if prev_empty_parent && self.rules.selector_deps.sibling_deps.tracks_empty() {
                        self.restyle.ensure_capacity(self.dom.slots.len());
                        mark_next_siblings_dirty(
                            &mut self.dom,
                            &mut self.restyle.has_dirty_descendant,
                            p_idx,
                        );
                    }
                    self.restyle.mark_single(&mut self.dom, p_idx);
                }
            }
            CssDomMutation::DetachNode(node) => {
                if let Some(idx) = self.dom.resolve_live(node) {
                    let parent_opt = self.dom.slots[idx as usize].parent();
                    let prev_sib = self.dom.slots[idx as usize].prev_sibling();
                    let next_sib = self.dom.slots[idx as usize].next_sibling();
                    self.dom.detach_index(idx);
                    self.restyle.clear_slot(idx);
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

    fn apply_replace_children_mutation(&mut self, parent: CssNodeId, children: &[CssNodeId]) {
        let Some(p_idx) = self.dom.resolve_live(parent) else {
            return;
        };
        let (prev_empty, now_empty, linked) =
            self.dom.replace_children(p_idx, children, &self.atoms);
        self.restyle.ensure_capacity(self.dom.slots.len());
        for c_idx in linked {
            crate::restyle::mark_subtree_dirty(
                &mut self.dom,
                &mut self.restyle.has_dirty_descendant,
                c_idx,
            );
        }
        if prev_empty != now_empty {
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
            {
                if let Some(psib) = prev_sib {
                    crate::restyle::mark_subtree_dirty(&mut self.dom, has_dirty, psib);
                    mark_prev_siblings_dirty(&mut self.dom, has_dirty, psib);
                }
            }
        }
        if let Some(p) = parent_opt {
            if deps.uses_empty() && self.dom.slots[p as usize].first_child().is_none() {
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
                if let Some(idx) = self.dom.resolve_live(node) {
                    if self.dom.set_tag(idx, &mut self.atoms, &tag_name, namespace) {
                        self.restyle.mark_mutation(
                            &mut self.dom,
                            &self.rules,
                            idx,
                            MutationKind::Structural,
                        );
                    }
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
    #[must_use]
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

    fn apply_attributes_mutation(&mut self, node: CssNodeId, attrs: &[crate::ElementAttr]) {
        let Some(idx) = self.dom.resolve_live(node) else {
            return;
        };
        let old_id = self.dom.slots[idx as usize].id_attr();
        let old_cls: SmallVec<[AtomId; 4]> = SmallVec::from_slice(self.dom.slot_classes(idx));
        let old_attrs = self.dom.slot_attrs(idx).to_vec();
        if !self.dom.set_attributes(idx, &mut self.atoms, attrs) {
            return;
        }
        let new_id = self.dom.slots[idx as usize].id_attr();
        let changed_cls = collect_changed_classes(&old_cls, self.dom.slot_classes(idx));
        let changed_attrs = collect_changed_attrs(&old_attrs, self.dom.slot_attrs(idx));

        let mut any_marked = false;
        if old_id != new_id {
            self.restyle.mark_mutation(
                &mut self.dom,
                &self.rules,
                idx,
                MutationKind::Id {
                    old: old_id,
                    new: new_id,
                },
            );
            any_marked = true;
        }
        if !changed_cls.is_empty() && classes_watched(&changed_cls, &self.rules) {
            self.restyle.mark_mutation(
                &mut self.dom,
                &self.rules,
                idx,
                MutationKind::Class {
                    changed: &changed_cls,
                },
            );
            any_marked = true;
        }
        let watched_attrs = self.filter_watched_attrs(&changed_attrs);
        if !watched_attrs.is_empty() {
            self.restyle.mark_mutation(
                &mut self.dom,
                &self.rules,
                idx,
                MutationKind::Attr {
                    changed: &watched_attrs,
                },
            );
            any_marked = true;
        }
        if !any_marked {
            self.restyle.record_skip();
        }
    }

    fn apply_single_attr_mutation(&mut self, node: CssNodeId, name: &str, value: Option<&str>) {
        let Some(idx) = self.dom.resolve_live(node) else {
            return;
        };
        let old_id = self.dom.slots[idx as usize].id_attr();
        let old_cls: SmallVec<[AtomId; 4]> = SmallVec::from_slice(self.dom.slot_classes(idx));
        if !self
            .dom
            .set_single_attribute(idx, &mut self.atoms, name, value)
        {
            return;
        }
        let atom = self.atoms.intern_ascii_lower(name);
        if atom == self.atoms.wk.style {
            self.restyle
                .mark_mutation(&mut self.dom, &self.rules, idx, MutationKind::InlineStyle);
            return;
        }
        if atom == self.atoms.wk.id {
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
            return;
        }
        if atom == self.atoms.wk.class {
            let changed = collect_changed_classes(&old_cls, self.dom.slot_classes(idx));
            if classes_watched(&changed, &self.rules) {
                self.restyle.mark_mutation(
                    &mut self.dom,
                    &self.rules,
                    idx,
                    MutationKind::Class { changed: &changed },
                );
            } else {
                self.restyle.record_skip();
            }
            return;
        }
        let deps = &self.rules.selector_deps;
        if deps.watches_attr(atom) || deps.has_deps.arg_deps.matches_attr(atom) {
            self.restyle.mark_mutation(
                &mut self.dom,
                &self.rules,
                idx,
                MutationKind::Attr { changed: &[atom] },
            );
        } else {
            self.restyle.record_skip();
        }
    }

    fn filter_watched_attrs(&self, changed: &[AtomId]) -> SmallVec<[AtomId; 4]> {
        let deps = &self.rules.selector_deps;
        let mut out = SmallVec::new();
        for &k in changed {
            if k == self.atoms.wk.id
                || k == self.atoms.wk.style
                || deps.watches_attr(k)
                || deps.has_deps.arg_deps.matches_attr(k)
            {
                out.push(k);
            }
        }
        out
    }

    pub(super) fn apply_state_mutation(&mut self, mutation: CssDomMutation) {
        match mutation {
            CssDomMutation::SetInlineStyle { node, css } => {
                if let Some(idx) = self.dom.resolve_live(node) {
                    if self.dom.set_inline_css(idx, css) {
                        self.restyle.mark_mutation(
                            &mut self.dom,
                            &self.rules,
                            idx,
                            MutationKind::InlineStyle,
                        );
                    }
                }
            }
            CssDomMutation::SetState { node, state } => {
                if let Some(idx) = self.dom.resolve_live(node) {
                    let prev = self.dom.slots[idx as usize].state;
                    if prev != state {
                        self.dom.slots[idx as usize].state = state;
                        let diff = prev.bits() ^ state.bits();
                        let deps = &self.rules.selector_deps;
                        if deps.watches_state(diff) || deps.has_deps.arg_deps.matches_state(diff) {
                            self.restyle.mark_mutation(
                                &mut self.dom,
                                &self.rules,
                                idx,
                                MutationKind::State { toggled_bits: diff },
                            );
                        } else {
                            self.restyle.record_skip();
                        }
                    }
                }
            }
            CssDomMutation::SetTextNonEmpty { node, non_empty } => {
                let _ = self.set_text_non_empty_if_changed(node, non_empty);
            }
            _ => {}
        }
    }

    pub fn set_text_non_empty_if_changed(&mut self, node: CssNodeId, non_empty: bool) -> bool {
        let Some(idx) = self.dom.resolve_live(node) else {
            return false;
        };
        if self.dom.slots[idx as usize].is_text_non_empty() == non_empty {
            return false;
        }
        self.dom.slots[idx as usize].set_text_non_empty(non_empty);
        if let Some(p_idx) = self.dom.slots[idx as usize].parent() {
            let deps = &self.rules.selector_deps;
            if deps.uses_empty() || deps.has_deps.arg_deps.tracks_empty() {
                self.restyle.mark_mutation(
                    &mut self.dom,
                    &self.rules,
                    p_idx,
                    MutationKind::TextEmpty,
                );
            }
        }
        true
    }

    #[must_use]
    pub fn has_container_queries(&self) -> bool {
        self.rules.flags.has_container_queries()
    }

    #[must_use]
    pub fn has_size_containers(&self) -> bool {
        self.rules.flags.has_size_containers()
    }

    #[must_use]
    #[inline]
    pub fn has_container_size(&self, node: CssNodeId) -> bool {
        self.dom
            .resolve_live(node)
            .is_some_and(|idx| self.dom.slots[idx as usize].has_container_size())
    }

    pub fn set_container_size(
        &mut self,
        node: CssNodeId,
        width_px: Option<f32>,
        height_px: Option<f32>,
    ) -> bool {
        let Some(idx) = self.dom.resolve_live(node) else {
            return false;
        };
        let next = (width_px, height_px);
        let Some(prev) = self.dom.set_container_size(idx, next) else {
            return false;
        };
        let needs_restyle = self.rules.flags.uses_container_units()
            || self.dom.cq_dep_count > 0
            || self
                .rules
                .any_container_query_flipped(self.config.unstyled, prev, next);
        if needs_restyle {
            self.restyle.mark_subtree(&mut self.dom, idx);
        } else {
            self.restyle.record_skip();
        }
        needs_restyle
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

fn collect_changed_attrs(
    old: &[(AtomId, String)],
    new: &[(AtomId, String)],
) -> SmallVec<[AtomId; 4]> {
    let mut out = SmallVec::new();
    for (k, v) in old {
        if !new.iter().any(|(nk, nv)| nk == k && nv == v) && !out.contains(k) {
            out.push(*k);
        }
    }
    for (k, v) in new {
        if !old.iter().any(|(ok, ov)| ok == k && ov == v) && !out.contains(k) {
            out.push(*k);
        }
    }
    out
}
