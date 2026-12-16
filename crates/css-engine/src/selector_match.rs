//! Right-to-left CSS selector matcher with Bloom ancestor pruning, `:has()`, `:nth-child`, and `@scope`.

use crate::atoms::{AtomId, AtomPool};
use crate::dom::{DomArena, DomSlot};
use crate::selector_parse::{
    AttrOp, AttrSelector, Combinator, ComplexSelector, CompoundSelector, PseudoClass,
    RelativeSelector, SelectorList,
};
use crate::PseudoElementKind;
use smallvec::SmallVec;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct MatchCacheInner {
    has_memo: HashMap<(u32, u128), bool>,
    nth_populated: HashSet<u32>,
    nth_pos: Vec<(u32, u32)>,
    nth_type_populated: HashSet<(u32, AtomId)>,
    nth_type_pos: HashMap<(u32, AtomId), (u32, u32)>,
}

/// Per-restyle-pass memoization for `:has()` subtrees and O(1) `:nth-child` / `:nth-of-type` indices.
#[derive(Default)]
pub(crate) struct MatchCache(RefCell<MatchCacheInner>);

impl MatchCache {
    fn eval_has(&self, key: (u32, u128), compute: impl FnOnce() -> bool) -> bool {
        if let Some(&cached) = self.0.borrow().has_memo.get(&key) {
            return cached;
        }
        let res = compute();
        self.0.borrow_mut().has_memo.insert(key, res);
        res
    }

    fn populate_parent_nth(&self, dom: &DomArena, parent: u32) {
        let mut guard = self.0.borrow_mut();
        if !guard.nth_populated.insert(parent) {
            return;
        }
        if guard.nth_pos.len() < dom.slots.len() {
            guard.nth_pos.resize(dom.slots.len(), (0, 0));
        }
        let mut count = 0_u32;
        let mut cur = dom.slots[parent as usize].first_child;
        while let Some(cid) = cur {
            let cs = &dom.slots[cid as usize];
            if cs.is_element() {
                count += 1;
            }
            cur = cs.next_sibling;
        }
        let mut idx_1 = 0_u32;
        let mut cur = dom.slots[parent as usize].first_child;
        while let Some(cid) = cur {
            let cs = &dom.slots[cid as usize];
            if cs.is_element() {
                idx_1 += 1;
                guard.nth_pos[cid as usize] = (idx_1, count);
            }
            cur = cs.next_sibling;
        }
    }

    fn nth_child_index(&self, dom: &DomArena, parent: u32, node: u32, from_end: bool) -> i32 {
        self.populate_parent_nth(dom, parent);
        let (pos, total) = self
            .0
            .borrow()
            .nth_pos
            .get(node as usize)
            .copied()
            .unwrap_or((1, 1));
        if pos == 0 {
            return 1;
        }
        (if from_end {
            total.saturating_sub(pos) + 1
        } else {
            pos
        }) as i32
    }

    fn populate_parent_nth_type(&self, dom: &DomArena, parent: u32, tag: AtomId) {
        let mut guard = self.0.borrow_mut();
        if !guard.nth_type_populated.insert((parent, tag)) {
            return;
        }
        let mut count = 0_u32;
        let mut cur = dom.slots[parent as usize].first_child;
        while let Some(cid) = cur {
            let cs = &dom.slots[cid as usize];
            if cs.is_element() && cs.tag == tag {
                count += 1;
            }
            cur = cs.next_sibling;
        }
        let mut idx_1 = 0_u32;
        let mut cur = dom.slots[parent as usize].first_child;
        while let Some(cid) = cur {
            let cs = &dom.slots[cid as usize];
            if cs.is_element() && cs.tag == tag {
                idx_1 += 1;
                guard.nth_type_pos.insert((cid, tag), (idx_1, count));
            }
            cur = cs.next_sibling;
        }
    }

    fn nth_type_index(
        &self,
        dom: &DomArena,
        parent: u32,
        node: u32,
        tag: AtomId,
        from_end: bool,
    ) -> i32 {
        self.populate_parent_nth_type(dom, parent, tag);
        let (pos, total) = self
            .0
            .borrow()
            .nth_type_pos
            .get(&(node, tag))
            .copied()
            .unwrap_or((1, 1));
        (if from_end {
            total.saturating_sub(pos) + 1
        } else {
            pos
        }) as i32
    }
}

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
        if slot.id_attr != Some(id) {
            return false;
        }
    }
    for &cls in &comp.classes {
        if !slot.classes.contains(&cls) {
            return false;
        }
    }
    for attr in &comp.attrs {
        if !matches_attr(slot, atoms, attr) {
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

fn matches_attr(slot: &DomSlot, atoms: &AtomPool, attr: &AttrSelector) -> bool {
    let raw_owned;
    let val = if attr.name == atoms.wk.id {
        match slot.id_attr {
            Some(id) => atoms.as_str(id),
            None => return false,
        }
    } else if attr.name == atoms.wk.class {
        raw_owned = slot
            .classes
            .iter()
            .map(|&c| atoms.as_str(c))
            .collect::<Vec<_>>()
            .join(" ");
        if slot.classes.is_empty() && slot.attr_value(attr.name).is_none() {
            return false;
        }
        raw_owned.as_str()
    } else {
        match slot.attr_value(attr.name) {
            Some(v) => v,
            None => return false,
        }
    };
    match_attr_op(val, &attr.value, attr.op, attr.case_insensitive)
}

fn match_attr_op(actual: &str, expected: &str, op: AttrOp, ci: bool) -> bool {
    let eq = |a: &str, b: &str| {
        if ci {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    match op {
        AttrOp::Exists => true,
        AttrOp::Exact => eq(actual, expected),
        AttrOp::Includes => {
            !expected.is_empty() && actual.split_ascii_whitespace().any(|w| eq(w, expected))
        }
        AttrOp::DashMatch => {
            eq(actual, expected)
                || (actual.len() > expected.len()
                    && eq(&actual[..expected.len()], expected)
                    && actual.as_bytes()[expected.len()] == b'-')
        }
        AttrOp::Prefix => {
            !expected.is_empty()
                && actual.len() >= expected.len()
                && eq(&actual[..expected.len()], expected)
        }
        AttrOp::Suffix => {
            !expected.is_empty()
                && actual.len() >= expected.len()
                && eq(&actual[actual.len() - expected.len()..], expected)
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

fn matches_pseudo(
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
        PseudoClass::Empty => is_node_empty(dom, slot),
        PseudoClass::AnyLink => {
            slot.tag == atoms.intern_readonly("a")
                && slot.attrs.iter().any(|(k, _)| atoms.as_str(*k) == "href")
        }
        PseudoClass::DirRtl => resolved_dir_is_rtl(dom, atoms, node_idx),
        PseudoClass::DirLtr => !resolved_dir_is_rtl(dom, atoms, node_idx),
        PseudoClass::FirstChild => {
            prev_element_sibling(dom, node_idx).is_none() && slot.parent.is_some()
        }
        PseudoClass::LastChild => {
            next_element_sibling(dom, node_idx).is_none() && slot.parent.is_some()
        }
        PseudoClass::OnlyChild => {
            slot.parent.is_some()
                && prev_element_sibling(dom, node_idx).is_none()
                && next_element_sibling(dom, node_idx).is_none()
        }
        PseudoClass::FirstOfType => {
            slot.parent.is_some() && count_type_siblings(dom, node_idx, slot.tag, false, cache) == 1
        }
        PseudoClass::LastOfType => {
            slot.parent.is_some() && count_type_siblings(dom, node_idx, slot.tag, true, cache) == 1
        }
        PseudoClass::OnlyOfType => {
            slot.parent.is_some()
                && count_type_siblings(dom, node_idx, slot.tag, false, cache) == 1
                && count_type_siblings(dom, node_idx, slot.tag, true, cache) == 1
        }
        PseudoClass::NthChild { a, b, from_end, of } => matches_nth_child(
            dom,
            atoms,
            node_idx,
            (*a, *b),
            *from_end,
            of.as_ref(),
            cache,
        ),
        PseudoClass::NthOfType { a, b, from_end } => {
            let idx_1 = count_type_siblings(dom, node_idx, slot.tag, *from_end, cache);
            slot.parent.is_some() && matches_an_plus_b(*a, *b, idx_1)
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

fn is_node_empty(dom: &DomArena, slot: &DomSlot) -> bool {
    let mut cur = slot.first_child;
    while let Some(cid) = cur {
        let cs = &dom.slots[cid as usize];
        if cs.is_element() || cs.is_text_non_empty() {
            return false;
        }
        cur = cs.next_sibling;
    }
    true
}

fn resolved_dir_is_rtl(dom: &DomArena, atoms: &AtomPool, node_idx: u32) -> bool {
    let mut cur = Some(node_idx);
    while let Some(idx) = cur {
        if let Some(dir) = dom.slots[idx as usize].attr_value(atoms.wk.dir) {
            if dir.eq_ignore_ascii_case("rtl") {
                return true;
            }
            if dir.eq_ignore_ascii_case("ltr") {
                return false;
            }
        }
        cur = element_parent(dom, idx);
    }
    false
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal `:nth-child` helper threads optional filter and cache directly"
)]
fn matches_nth_child(
    dom: &DomArena,
    atoms: &AtomPool,
    node_idx: u32,
    (a, b): (i32, i32),
    from_end: bool,
    of: Option<&SelectorList>,
    cache: Option<&MatchCache>,
) -> bool {
    let Some(parent) = dom.slots[node_idx as usize].parent else {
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

fn count_type_siblings(
    dom: &DomArena,
    node_idx: u32,
    tag: AtomId,
    from_end: bool,
    cache: Option<&MatchCache>,
) -> i32 {
    if let (Some(parent), Some(mc)) = (dom.slots[node_idx as usize].parent, cache) {
        return mc.nth_type_index(dom, parent, node_idx, tag, from_end);
    }
    let mut count = 1_i32;
    let mut cur = if from_end {
        next_element_sibling(dom, node_idx)
    } else {
        prev_element_sibling(dom, node_idx)
    };
    while let Some(sib) = cur {
        if dom.slots[sib as usize].tag == tag {
            count += 1;
        }
        cur = if from_end {
            next_element_sibling(dom, sib)
        } else {
            prev_element_sibling(dom, sib)
        };
    }
    count
}

#[inline]
fn matches_an_plus_b(a: i32, b: i32, index: i32) -> bool {
    if a == 0 {
        return index == b;
    }
    let diff = index - b;
    (diff % a == 0) && (diff / a >= 0)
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
            has_candidate_matches(dom, atoms, anchor_idx, cid, &rel.complex, cache)
        }),
        Combinator::Descendant => visit_descendants(dom, anchor_idx, |cid| {
            has_candidate_matches(dom, atoms, anchor_idx, cid, &rel.complex, cache)
        }),
        Combinator::NextSibling => next_element_sibling(dom, anchor_idx).is_some_and(|sid| {
            has_candidate_matches(dom, atoms, anchor_idx, sid, &rel.complex, cache)
        }),
        Combinator::SubsequentSibling => visit_following_siblings(dom, anchor_idx, |sid| {
            has_candidate_matches(dom, atoms, anchor_idx, sid, &rel.complex, cache)
        }),
    }
}

fn has_candidate_matches(
    dom: &DomArena,
    atoms: &AtomPool,
    _anchor_idx: u32,
    first_idx: u32,
    complex: &ComplexSelector,
    cache: Option<&MatchCache>,
) -> bool {
    if !matches_compound(dom, atoms, first_idx, &complex.components[0], cache) {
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

fn visit_children(dom: &DomArena, parent: u32, mut f: impl FnMut(u32) -> bool) -> bool {
    let mut cur = dom.slots[parent as usize].first_child;
    while let Some(cid) = cur {
        let cs = &dom.slots[cid as usize];
        if cs.is_element() && f(cid) {
            return true;
        }
        cur = cs.next_sibling;
    }
    false
}

fn visit_descendants(dom: &DomArena, root: u32, mut f: impl FnMut(u32) -> bool) -> bool {
    let mut stack: SmallVec<[u32; 32]> = SmallVec::new();
    let mut c = dom.slots[root as usize].first_child;
    while let Some(cid) = c {
        if dom.slots[cid as usize].is_element() {
            stack.push(cid);
        }
        c = dom.slots[cid as usize].next_sibling;
    }
    while let Some(idx) = stack.pop() {
        if f(idx) {
            return true;
        }
        let mut ch = dom.slots[idx as usize].first_child;
        while let Some(cid) = ch {
            if dom.slots[cid as usize].is_element() {
                stack.push(cid);
            }
            ch = dom.slots[cid as usize].next_sibling;
        }
    }
    false
}

fn visit_following_siblings(dom: &DomArena, node: u32, mut f: impl FnMut(u32) -> bool) -> bool {
    let mut cur = next_element_sibling(dom, node);
    while let Some(sid) = cur {
        if f(sid) {
            return true;
        }
        cur = next_element_sibling(dom, sid);
    }
    false
}

#[inline]
fn element_parent(dom: &DomArena, idx: u32) -> Option<u32> {
    let p = dom.slots[idx as usize].parent?;
    dom.slots[p as usize].is_element().then_some(p)
}

#[inline]
fn prev_element_sibling(dom: &DomArena, mut idx: u32) -> Option<u32> {
    while let Some(prev) = dom.slots[idx as usize].prev_sibling {
        if dom.slots[prev as usize].is_element() {
            return Some(prev);
        }
        idx = prev;
    }
    None
}

#[inline]
fn next_element_sibling(dom: &DomArena, mut idx: u32) -> Option<u32> {
    while let Some(next) = dom.slots[idx as usize].next_sibling {
        if dom.slots[next as usize].is_element() {
            return Some(next);
        }
        idx = next;
    }
    None
}
