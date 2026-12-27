//! Attribute, inline-style, state, text-emptiness, and container-size mutations.

use super::{classes_watched, collect_changed_classes, CssEngine};
use crate::atoms::AtomId;
use crate::restyle::MutationKind;
use crate::{CssDomMutation, CssNodeId};
use smallvec::SmallVec;

impl CssEngine {
    pub(super) fn apply_attributes_mutation(
        &mut self,
        node: CssNodeId,
        attrs: &[crate::ElementAttr],
    ) {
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
        if changed_attrs.contains(&self.atoms.wk.style) {
            self.restyle
                .mark_mutation(&mut self.dom, &self.rules, idx, MutationKind::InlineStyle);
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

    pub(super) fn apply_single_attr_mutation(
        &mut self,
        node: CssNodeId,
        name: &str,
        value: Option<&str>,
    ) {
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
            let deps = &self.rules.selector_deps;
            if deps.watches_attr(atom) || deps.has_deps.arg_deps.matches_attr(atom) {
                self.restyle.mark_mutation(
                    &mut self.dom,
                    &self.rules,
                    idx,
                    MutationKind::Attr { changed: &[atom] },
                );
            }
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

    pub(in crate::engine) fn apply_state_mutation(&mut self, mutation: CssDomMutation) {
        match mutation {
            CssDomMutation::SetInlineStyle { node, css } => {
                let _ = self.set_inline_style_if_changed(node, css);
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
        if width_px.is_some_and(|w| !w.is_finite() || w < 0.0)
            || height_px.is_some_and(|h| !h.is_finite() || h < 0.0)
        {
            return false;
        }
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
