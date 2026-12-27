//! Scoped DOM mutation invalidation (direct, descendant, following-sibling, and `:has()` anchor propagation).

use crate::atoms::AtomId;
use crate::dom::{DomArena, DomSlot};
use crate::rule_index::RuleIndex;
use crate::selector_parse::deps::TriggerDeps;

/// Semantic category of a DOM mutation driving exact selector invalidation scope.
#[derive(Clone, Copy)]
pub(crate) enum MutationKind<'a> {
    Class {
        changed: &'a [AtomId],
    },
    Id {
        old: Option<AtomId>,
        new: Option<AtomId>,
    },
    Attr {
        changed: &'a [AtomId],
    },
    State {
        toggled_bits: u32,
    },
    InlineStyle,
    TextEmpty,
    Structural,
}

fn triggers(deps: &TriggerDeps, kind: MutationKind<'_>) -> bool {
    match kind {
        MutationKind::Class { changed } => deps.matches_classes(changed),
        MutationKind::Id { old, new } => deps.matches_id(old, new),
        MutationKind::Attr { changed } => changed.iter().any(|&a| deps.matches_attr(a)),
        MutationKind::State { toggled_bits } => deps.matches_state(toggled_bits),
        MutationKind::TextEmpty => deps.tracks_empty(),
        MutationKind::InlineStyle | MutationKind::Structural => false,
    }
}

pub(crate) fn mark_node_and_ancestors_dirty(
    dom: &DomArena,
    has_dirty_descendant: &mut [bool],
    idx: u32,
) {
    let Some(slot) = dom.slots.get(idx as usize) else {
        return;
    };
    if !slot.is_alive() {
        return;
    }
    let mut cur = slot.parent();
    let mut hops = 0usize;
    while let Some(p) = cur {
        if let Some(flag) = has_dirty_descendant.get_mut(p as usize) {
            if *flag {
                break;
            }
            *flag = true;
        }
        cur = dom.slots.get(p as usize).and_then(DomSlot::parent);
        hops += 1;
        if hops > dom.slots.len() {
            break;
        }
    }
}

pub(crate) fn mark_single_node_dirty(
    dom: &mut DomArena,
    has_dirty_descendant: &mut [bool],
    idx: u32,
) {
    if let Some(s) = dom.slots.get_mut(idx as usize) {
        if s.is_alive() {
            s.set_dirty(true);
        }
    }
    mark_node_and_ancestors_dirty(dom, has_dirty_descendant, idx);
}

pub(crate) fn mark_subtree_dirty(
    dom: &mut DomArena,
    has_dirty_descendant: &mut [bool],
    root_idx: u32,
) {
    let mut stack = vec![root_idx];
    while let Some(cur) = stack.pop() {
        let Some(slot) = dom.slots.get_mut(cur as usize) else {
            continue;
        };
        if !slot.is_alive() {
            continue;
        }
        slot.set_dirty(true);
        if slot.first_child().is_some() {
            if let Some(flag) = has_dirty_descendant.get_mut(cur as usize) {
                *flag = true;
            }
        }
        let mut ch = slot.first_child();
        while let Some(c_idx) = ch {
            stack.push(c_idx);
            ch = dom
                .slots
                .get(c_idx as usize)
                .and_then(DomSlot::next_sibling);
        }
    }
    mark_node_and_ancestors_dirty(dom, has_dirty_descendant, root_idx);
}

pub(crate) fn mark_next_siblings_dirty(
    dom: &mut DomArena,
    has_dirty_descendant: &mut [bool],
    idx: u32,
) {
    let mut sib = dom.slots.get(idx as usize).and_then(DomSlot::next_sibling);
    while let Some(s_idx) = sib {
        let next = dom
            .slots
            .get(s_idx as usize)
            .and_then(DomSlot::next_sibling);
        if dom.slots.get(s_idx as usize).is_some_and(|s| s.is_alive()) {
            mark_subtree_dirty(dom, has_dirty_descendant, s_idx);
        }
        sib = next;
    }
}

pub(crate) fn mark_prev_siblings_dirty(
    dom: &mut DomArena,
    has_dirty_descendant: &mut [bool],
    idx: u32,
) {
    let mut prev = dom.slots.get(idx as usize).and_then(DomSlot::prev_sibling);
    while let Some(p_idx) = prev {
        let prev_next = dom
            .slots
            .get(p_idx as usize)
            .and_then(DomSlot::prev_sibling);
        if dom.slots.get(p_idx as usize).is_some_and(|s| s.is_alive()) {
            mark_subtree_dirty(dom, has_dirty_descendant, p_idx);
        }
        prev = prev_next;
    }
}

pub(crate) fn mark_mutation_dirty(
    dom: &mut DomArena,
    has_dirty_descendant: &mut [bool],
    rules: &RuleIndex,
    idx: u32,
    kind: MutationKind<'_>,
) {
    match kind {
        MutationKind::InlineStyle => mark_single_node_dirty(dom, has_dirty_descendant, idx),
        MutationKind::Structural => {
            mark_subtree_dirty(dom, has_dirty_descendant, idx);
            mark_next_siblings_dirty(dom, has_dirty_descendant, idx);
            let deps = &rules.selector_deps;
            if deps.uses_reverse_structural() || deps.has_deps.uses_sibling_combinator() {
                mark_prev_siblings_dirty(dom, has_dirty_descendant, idx);
            }
            if deps.uses_has() {
                mark_has_anchors(dom, has_dirty_descendant, rules, idx);
            }
        }
        _ => {
            let deps = &rules.selector_deps;
            if triggers(&deps.ancestor_deps, kind) {
                mark_subtree_dirty(dom, has_dirty_descendant, idx);
            } else {
                mark_single_node_dirty(dom, has_dirty_descendant, idx);
            }
            if triggers(&deps.sibling_deps, kind) {
                mark_next_siblings_dirty(dom, has_dirty_descendant, idx);
                if deps.uses_reverse_structural() {
                    mark_prev_siblings_dirty(dom, has_dirty_descendant, idx);
                }
            }
            if deps.uses_has() && triggers(&deps.has_deps.arg_deps, kind) {
                mark_has_anchors(dom, has_dirty_descendant, rules, idx);
            }
        }
    }
}

pub(crate) fn mark_has_anchors(
    dom: &mut DomArena,
    has_dirty_descendant: &mut [bool],
    rules: &RuleIndex,
    mut start_idx: u32,
) {
    let has = &rules.selector_deps.has_deps;
    if has.uses_leading_sibling_combinator() {
        mark_matching_prev_sibling_anchors(dom, has_dirty_descendant, rules, start_idx);
    }
    let mut cur = dom.slots.get(start_idx as usize).and_then(DomSlot::parent);
    let mut hops = 0usize;
    while let Some(anc) = cur {
        let (next_parent, should_mark) = {
            let Some(slot) = dom.slots.get(anc as usize) else {
                break;
            };
            if !slot.is_alive() {
                break;
            }
            let m = slot.is_element()
                && has.anchor_might_match(slot.tag, slot.id_attr(), dom.slot_classes(anc));
            (slot.parent(), m)
        };
        if should_mark {
            mark_subtree_dirty(dom, has_dirty_descendant, anc);
            if has.anchor_has_sibling_after() {
                mark_next_siblings_dirty(dom, has_dirty_descendant, anc);
            }
        }
        if has.uses_leading_sibling_combinator() {
            mark_matching_prev_sibling_anchors(dom, has_dirty_descendant, rules, anc);
        }
        start_idx = anc;
        cur = next_parent;
        hops += 1;
        if hops > dom.slots.len() || start_idx == u32::MAX {
            break;
        }
    }
}

fn mark_matching_prev_sibling_anchors(
    dom: &mut DomArena,
    has_dirty_descendant: &mut [bool],
    rules: &RuleIndex,
    idx: u32,
) {
    let has = &rules.selector_deps.has_deps;
    let mut prev = dom.slots.get(idx as usize).and_then(DomSlot::prev_sibling);
    while let Some(p_idx) = prev {
        let (next_prev, should_mark) = {
            let Some(slot) = dom.slots.get(p_idx as usize) else {
                break;
            };
            let m = slot.is_alive()
                && slot.is_element()
                && has.anchor_might_match(slot.tag, slot.id_attr(), dom.slot_classes(p_idx));
            (slot.prev_sibling(), m)
        };
        if should_mark {
            mark_subtree_dirty(dom, has_dirty_descendant, p_idx);
            if has.anchor_has_sibling_after() {
                mark_next_siblings_dirty(dom, has_dirty_descendant, p_idx);
            }
        }
        prev = next_prev;
    }
}
