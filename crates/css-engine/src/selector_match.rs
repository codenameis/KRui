//! Right-to-left CSS selector matcher with Bloom ancestor pruning, `:has()`, `:nth-child`, and `@scope`.

mod cache;
mod dom_ops;
mod pseudos;

pub(crate) use cache::MatchCache;

use crate::atoms::AtomPool;
use crate::dom::DomArena;
use crate::selector_parse::{Combinator, ComplexSelector, CompoundSelector, SelectorList};
use crate::PseudoElementKind;
use dom_ops::{element_parent, prev_element_sibling};
use pseudos::{matches_attr, matches_pseudo};

/// Active `@scope (<start>) [to (<limit>)]` frame protecting a rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScopeFrame {
    pub(crate) start: Option<SelectorList>,
    pub(crate) limit: Option<SelectorList>,
}

/// Evaluates whether `selector` matches `node_idx` for either base element (`None`) or pseudo-element
/// with optional per-pass [`MatchCache`] acceleration.
/// Returns `Some(scope_proximity)` on match (`0` when unscoped), where smaller proximity wins.
pub(crate) fn match_complex_selector_cached(
    dom: &DomArena,
    atoms: &AtomPool,
    node_idx: u32,
    selector: &ComplexSelector,
    (target_pseudo, scopes): (Option<PseudoElementKind>, &[ScopeFrame]),
    cache: Option<&MatchCache>,
) -> Option<u16> {
    if selector.pseudo_never_matches || selector.pseudo_element != target_pseudo {
        return None;
    }
    let last_comp = selector.components.last()?;
    if !matches_compound(dom, atoms, node_idx, last_comp, cache) {
        return None;
    }
    if !bloom_allows_ancestors(dom, atoms, node_idx, selector) {
        return None;
    }
    if selector.components.len() > 1
        && !match_chain_left(
            dom,
            atoms,
            node_idx,
            (
                &selector.components,
                &selector.combinators,
                selector.components.len() - 1,
            ),
            cache,
        )
    {
        return None;
    }
    if scopes.is_empty() {
        return Some(0);
    }
    compute_scope_proximity(dom, atoms, node_idx, scopes, cache)
}

fn bloom_allows_ancestors(
    dom: &DomArena,
    atoms: &AtomPool,
    node_idx: u32,
    selector: &ComplexSelector,
) -> bool {
    if selector.components.len() <= 1 {
        return true;
    }
    let anc_bloom = dom.slots[node_idx as usize].ancestor_bloom;
    for (idx, comb) in selector.combinators.iter().enumerate() {
        if !matches!(comb, Combinator::Descendant | Combinator::Child) {
            continue;
        }
        let comp = &selector.components[idx];
        if let Some(tag) = comp.tag {
            if (anc_bloom & atoms.bloom_mask(tag)) != atoms.bloom_mask(tag) {
                return false;
            }
        }
        if let Some(id) = comp.id {
            if (anc_bloom & atoms.bloom_mask(id)) != atoms.bloom_mask(id) {
                return false;
            }
        }
        for &cls in &comp.classes {
            if (anc_bloom & atoms.bloom_mask(cls)) != atoms.bloom_mask(cls) {
                return false;
            }
        }
    }
    true
}

fn match_chain_left(
    dom: &DomArena,
    atoms: &AtomPool,
    cur_idx: u32,
    (components, combinators, comp_pos): (&[CompoundSelector], &[Combinator], usize),
    cache: Option<&MatchCache>,
) -> bool {
    if comp_pos == 0 {
        return true;
    }
    let target = &components[comp_pos - 1];
    match combinators[comp_pos - 1] {
        Combinator::Child => {
            let Some(p) = element_parent(dom, cur_idx) else {
                return false;
            };
            matches_compound(dom, atoms, p, target, cache)
                && match_chain_left(
                    dom,
                    atoms,
                    p,
                    (components, combinators, comp_pos - 1),
                    cache,
                )
        }
        Combinator::Descendant => {
            let mut p = element_parent(dom, cur_idx);
            while let Some(pid) = p {
                if matches_compound(dom, atoms, pid, target, cache)
                    && match_chain_left(
                        dom,
                        atoms,
                        pid,
                        (components, combinators, comp_pos - 1),
                        cache,
                    )
                {
                    return true;
                }
                p = element_parent(dom, pid);
            }
            false
        }
        Combinator::NextSibling => {
            let Some(prev) = prev_element_sibling(dom, cur_idx) else {
                return false;
            };
            matches_compound(dom, atoms, prev, target, cache)
                && match_chain_left(
                    dom,
                    atoms,
                    prev,
                    (components, combinators, comp_pos - 1),
                    cache,
                )
        }
        Combinator::SubsequentSibling => {
            let mut s = prev_element_sibling(dom, cur_idx);
            while let Some(sid) = s {
                if matches_compound(dom, atoms, sid, target, cache)
                    && match_chain_left(
                        dom,
                        atoms,
                        sid,
                        (components, combinators, comp_pos - 1),
                        cache,
                    )
                {
                    return true;
                }
                s = prev_element_sibling(dom, sid);
            }
            false
        }
    }
}

fn matches_selector_list_cached(
    dom: &DomArena,
    atoms: &AtomPool,
    node_idx: u32,
    list: &SelectorList,
    cache: Option<&MatchCache>,
) -> bool {
    list.0.iter().any(|sel| {
        match_complex_selector_cached(dom, atoms, node_idx, sel, (None, &[]), cache).is_some()
    })
}

fn compute_scope_proximity(
    dom: &DomArena,
    atoms: &AtomPool,
    node_idx: u32,
    scopes: &[ScopeFrame],
    cache: Option<&MatchCache>,
) -> Option<u16> {
    let mut total_prox = 0_u16;
    for frame in scopes {
        let mut cur = Some(node_idx);
        let mut hops = 0_u16;
        let mut matched_root = None;
        while let Some(idx) = cur {
            if let Some(ref limit) = frame.limit {
                if matches_selector_list_cached(dom, atoms, idx, limit, cache) {
                    return None;
                }
            }
            let is_start = match frame.start {
                Some(ref start) => matches_selector_list_cached(dom, atoms, idx, start, cache),
                None => dom.root_element == Some(idx),
            };
            if is_start {
                matched_root = Some(hops);
                break;
            }
            cur = element_parent(dom, idx);
            hops = hops.saturating_add(1);
        }
        total_prox = total_prox.saturating_add(matched_root?);
    }
    Some(total_prox)
}

pub(crate) fn matches_compound(
    dom: &DomArena,
    atoms: &AtomPool,
    node_idx: u32,
    comp: &CompoundSelector,
    cache: Option<&MatchCache>,
) -> bool {
    let Some(slot) = dom.slots.get(node_idx as usize) else {
        return false;
    };
    if !slot.is_alive() || !slot.is_element() {
        return false;
    }
    if let Some(tag) = comp.tag {
        if slot.tag != tag {
            return false;
        }
    }
    if let Some(id) = comp.id {
        if slot.id_attr() != Some(id) {
            return false;
        }
    }
    if !comp.classes.is_empty() {
        let slot_cls = dom.slot_classes(node_idx);
        for &cls in &comp.classes {
            if !slot_cls.contains(&cls) {
                return false;
            }
        }
    }
    for attr in &comp.attrs {
        if !matches_attr(dom, node_idx, slot, atoms, attr) {
            return false;
        }
    }
    for pseudo in &comp.pseudos {
        if !matches_pseudo(dom, atoms, node_idx, slot, pseudo, cache) {
            return false;
        }
    }
    true
}
