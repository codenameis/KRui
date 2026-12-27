//! Attribute, pseudo-class, `:nth-child`, and `:has()` matching helpers.

use super::dom_ops::{
    count_type_siblings, is_node_empty, matches_an_plus_b, next_element_sibling,
    prev_element_sibling, resolved_dir_is_rtl, visit_children, visit_descendants,
    visit_following_siblings,
};
use super::{matches_compound, matches_selector_list_cached, MatchCache};
use crate::atoms::{AtomId, AtomPool};
use crate::dom::{DomArena, DomSlot};
use crate::selector_parse::{
    AttrOp, AttrSelector, Combinator, ComplexSelector, PseudoClass, RelativeSelector, SelectorList,
};

pub(super) fn matches_attr(
    dom: &DomArena,
    node_idx: u32,
    slot: &DomSlot,
    atoms: &AtomPool,
    attr: &AttrSelector,
) -> bool {
    let raw_owned;
    let val = if attr.name == atoms.wk.id {
        match slot.id_attr() {
            Some(id) => atoms.as_str(id),
            None => return false,
        }
    } else if attr.name == atoms.wk.class {
        let slot_cls = dom.slot_classes(node_idx);
        if !slot_cls.is_empty() {
            raw_owned = slot_cls
                .iter()
                .map(|&c| atoms.as_str(c))
                .collect::<Vec<_>>()
                .join(" ");
            raw_owned.as_str()
        } else {
            match dom.slot_attr_value(node_idx, attr.name) {
                Some(v) => v,
                None => return false,
            }
        }
    } else if attr.name == atoms.wk.style {
        if slot.has_inline_css() {
            dom.slot_inline_css(node_idx)
        } else {
            match dom.slot_attr_value(node_idx, attr.name) {
                Some(v) => v,
                None => return false,
            }
        }
    } else {
        match dom.slot_attr_value(node_idx, attr.name) {
            Some(v) => v,
            None => return false,
        }
    };
    match_attr_op(val, &attr.value, attr.op, attr.case_insensitive)
}

fn match_attr_op(actual: &str, expected: &str, op: AttrOp, ci: bool) -> bool {
    let eq_bytes = |a: &[u8], b: &[u8]| {
        if ci {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    let eq = |a: &str, b: &str| eq_bytes(a.as_bytes(), b.as_bytes());
    let (ab, eb) = (actual.as_bytes(), expected.as_bytes());
    match op {
        AttrOp::Exists => true,
        AttrOp::Exact => eq(actual, expected),
        AttrOp::Includes => {
            !expected.is_empty() && actual.split_ascii_whitespace().any(|w| eq(w, expected))
        }
        AttrOp::DashMatch => {
            eq_bytes(ab, eb)
                || (ab.len() > eb.len() && eq_bytes(&ab[..eb.len()], eb) && ab[eb.len()] == b'-')
        }
        AttrOp::Prefix => !eb.is_empty() && ab.len() >= eb.len() && eq_bytes(&ab[..eb.len()], eb),
        AttrOp::Suffix => {
            !eb.is_empty() && ab.len() >= eb.len() && eq_bytes(&ab[ab.len() - eb.len()..], eb)
        }
        AttrOp::Substring => {
            if expected.is_empty() {
                false
            } else if ci {
                let al = actual.to_ascii_lowercase();
                let el = expected.to_ascii_lowercase();
                al.contains(&el)
            } else {
                actual.contains(expected)
            }
        }
    }
}

pub(super) fn matches_pseudo(
    dom: &DomArena,
    atoms: &AtomPool,
    node_idx: u32,
    slot: &DomSlot,
    pseudo: &PseudoClass,
    cache: Option<&MatchCache>,
) -> bool {
    match pseudo {
        PseudoClass::State(req) => slot.state.contains(*req),
        PseudoClass::Root | PseudoClass::Host => dom.root_element == Some(node_idx),
        PseudoClass::HostFn(list) => {
            dom.root_element == Some(node_idx)
                && matches_selector_list_cached(dom, atoms, node_idx, list, cache)
        }
        PseudoClass::Empty => is_node_empty(dom, slot),
        PseudoClass::AnyLink => {
            slot.tag == atoms.intern_readonly("a")
                && dom
                    .slot_attrs(node_idx)
                    .iter()
                    .any(|(k, _)| atoms.as_str(*k) == "href")
        }
        PseudoClass::DirRtl => resolved_dir_is_rtl(dom, atoms, node_idx),
        PseudoClass::DirLtr => !resolved_dir_is_rtl(dom, atoms, node_idx),
        PseudoClass::FirstChild => {
            prev_element_sibling(dom, node_idx).is_none() && slot.parent().is_some()
        }
        PseudoClass::LastChild => {
            next_element_sibling(dom, node_idx).is_none() && slot.parent().is_some()
        }
        PseudoClass::OnlyChild => {
            slot.parent().is_some()
                && prev_element_sibling(dom, node_idx).is_none()
                && next_element_sibling(dom, node_idx).is_none()
        }
        PseudoClass::FirstOfType => {
            slot.parent().is_some()
                && count_type_siblings(dom, node_idx, slot.tag, false, cache) == 1
        }
        PseudoClass::LastOfType => {
            slot.parent().is_some()
                && count_type_siblings(dom, node_idx, slot.tag, true, cache) == 1
        }
        PseudoClass::OnlyOfType => {
            slot.parent().is_some()
                && count_type_siblings(dom, node_idx, slot.tag, false, cache) == 1
                && count_type_siblings(dom, node_idx, slot.tag, true, cache) == 1
        }
        PseudoClass::NthChild { a, b, from_end, of } => matches_nth_child(
            (dom, atoms),
            node_idx,
            (*a, *b, *from_end),
            of.as_ref(),
            cache,
        ),
        PseudoClass::NthOfType { a, b, from_end } => {
            let idx_1 = count_type_siblings(dom, node_idx, slot.tag, *from_end, cache);
            slot.parent().is_some() && matches_an_plus_b(*a, *b, idx_1)
        }
        PseudoClass::Is(list) | PseudoClass::Where(list) => {
            matches_selector_list_cached(dom, atoms, node_idx, list, cache)
        }
        PseudoClass::Not(list) => !matches_selector_list_cached(dom, atoms, node_idx, list, cache),
        PseudoClass::Has(has) => {
            let eval = || {
                has.rels
                    .iter()
                    .any(|rel| matches_relative_has(dom, atoms, node_idx, rel, cache))
            };
            match cache {
                Some(mc) => mc.eval_has((node_idx, has.hash), eval),
                None => eval(),
            }
        }
        PseudoClass::NeverMatches => false,
    }
}

impl AtomPool {
    #[inline]
    fn intern_readonly(&self, s: &str) -> AtomId {
        self.lookup(s).unwrap_or(AtomId::INVALID)
    }
}

fn matches_nth_child(
    (dom, atoms): (&DomArena, &AtomPool),
    node_idx: u32,
    (a, b, from_end): (i32, i32, bool),
    of: Option<&SelectorList>,
    cache: Option<&MatchCache>,
) -> bool {
    let Some(parent) = dom.slots[node_idx as usize].parent() else {
        return false;
    };
    if let (None, Some(mc)) = (of, cache) {
        return matches_an_plus_b(a, b, mc.nth_child_index(dom, parent, node_idx, from_end));
    }
    if let Some(filter) = of {
        if !matches_selector_list_cached(dom, atoms, node_idx, filter, cache) {
            return false;
        }
    }
    let mut count = 1_i32;
    let mut cur = if from_end {
        next_element_sibling(dom, node_idx)
    } else {
        prev_element_sibling(dom, node_idx)
    };
    while let Some(sib) = cur {
        let passes = of.is_none_or(|f| matches_selector_list_cached(dom, atoms, sib, f, cache));
        if passes {
            count += 1;
        }
        cur = if from_end {
            next_element_sibling(dom, sib)
        } else {
            prev_element_sibling(dom, sib)
        };
    }
    matches_an_plus_b(a, b, count)
}

fn matches_relative_has(
    dom: &DomArena,
    atoms: &AtomPool,
    anchor_idx: u32,
    rel: &RelativeSelector,
    cache: Option<&MatchCache>,
) -> bool {
    if rel.complex.components.is_empty() {
        return false;
    }
    match rel.leading {
        Combinator::Child => visit_children(dom, anchor_idx, |cid| {
            has_candidate_matches(dom, atoms, cid, &rel.complex, cache)
        }),
        Combinator::Descendant => visit_descendants(dom, anchor_idx, |cid| {
            has_candidate_matches(dom, atoms, cid, &rel.complex, cache)
        }),
        Combinator::NextSibling => next_element_sibling(dom, anchor_idx)
            .is_some_and(|sid| has_candidate_matches(dom, atoms, sid, &rel.complex, cache)),
        Combinator::SubsequentSibling => visit_following_siblings(dom, anchor_idx, |sid| {
            has_candidate_matches(dom, atoms, sid, &rel.complex, cache)
        }),
    }
}

fn has_candidate_matches(
    dom: &DomArena,
    atoms: &AtomPool,
    first_idx: u32,
    complex: &ComplexSelector,
    cache: Option<&MatchCache>,
) -> bool {
    if complex.pseudo_never_matches
        || !matches_compound(dom, atoms, first_idx, &complex.components[0], cache)
    {
        return false;
    }
    if complex.components.len() == 1 {
        return true;
    }
    match_has_forward(dom, atoms, first_idx, complex, 1, cache)
}

fn match_has_forward(
    dom: &DomArena,
    atoms: &AtomPool,
    cur_idx: u32,
    complex: &ComplexSelector,
    next_pos: usize,
    cache: Option<&MatchCache>,
) -> bool {
    if next_pos >= complex.components.len() {
        return true;
    }
    let comp = &complex.components[next_pos];
    match complex.combinators[next_pos - 1] {
        Combinator::Child => visit_children(dom, cur_idx, |cid| {
            matches_compound(dom, atoms, cid, comp, cache)
                && match_has_forward(dom, atoms, cid, complex, next_pos + 1, cache)
        }),
        Combinator::Descendant => visit_descendants(dom, cur_idx, |cid| {
            matches_compound(dom, atoms, cid, comp, cache)
                && match_has_forward(dom, atoms, cid, complex, next_pos + 1, cache)
        }),
        Combinator::NextSibling => next_element_sibling(dom, cur_idx).is_some_and(|sid| {
            matches_compound(dom, atoms, sid, comp, cache)
                && match_has_forward(dom, atoms, sid, complex, next_pos + 1, cache)
        }),
        Combinator::SubsequentSibling => visit_following_siblings(dom, cur_idx, |sid| {
            matches_compound(dom, atoms, sid, comp, cache)
                && match_has_forward(dom, atoms, sid, complex, next_pos + 1, cache)
        }),
    }
}
