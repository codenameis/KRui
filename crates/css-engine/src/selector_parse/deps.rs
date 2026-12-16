//! Scoped selector dependency extraction (`ancestor_deps`, `sibling_deps`, `:has()` anchors).

use super::{Combinator, ComplexSelector, CompoundSelector, PseudoClass, SelectorList};
use crate::atoms::{AtomId, AtomPool};
use std::collections::HashSet;

const TD_CLASS_ATTR: u8 = 1 << 0;
const TD_EMPTY: u8 = 1 << 1;

/// Targeted mutation triggers for ancestor, sibling, or `:has(...)` argument matching.
#[derive(Clone, Debug, Default)]
pub(crate) struct TriggerDeps {
    pub(crate) classes: HashSet<AtomId>,
    pub(crate) ids: HashSet<AtomId>,
    pub(crate) attrs: HashSet<AtomId>,
    pub(crate) tags: HashSet<AtomId>,
    pub(crate) states: u32,
    flags: u8,
}

impl TriggerDeps {
    #[inline]
    pub(crate) const fn tracks_class_attr(&self) -> bool {
        (self.flags & TD_CLASS_ATTR) != 0
    }

    #[inline]
    pub(crate) const fn tracks_empty(&self) -> bool {
        (self.flags & TD_EMPTY) != 0
    }

    #[inline]
    pub(crate) fn mark_class_attr(&mut self) {
        self.flags |= TD_CLASS_ATTR;
    }

    #[inline]
    pub(crate) fn mark_empty(&mut self) {
        self.flags |= TD_EMPTY;
    }

    #[inline]
    pub(crate) fn matches_class(&self, cls: AtomId) -> bool {
        self.tracks_class_attr() || self.classes.contains(&cls)
    }

    #[inline]
    pub(crate) fn matches_classes(&self, changed: &[AtomId]) -> bool {
        self.tracks_class_attr() || changed.iter().any(|c| self.classes.contains(c))
    }

    #[inline]
    pub(crate) fn matches_id(&self, old_id: Option<AtomId>, new_id: Option<AtomId>) -> bool {
        old_id.is_some_and(|id| self.ids.contains(&id))
            || new_id.is_some_and(|id| self.ids.contains(&id))
    }

    #[inline]
    pub(crate) fn matches_attr(&self, attr: AtomId) -> bool {
        self.attrs.contains(&attr)
    }

    #[inline]
    pub(crate) fn matches_state(&self, toggled_bits: u32) -> bool {
        (self.states & toggled_bits) != 0
    }
}

/// Scoped invalidation data for `:has(...)` selectors: what triggers inside `:has(...)` and which anchors carry `:has(...)`.
#[derive(Clone, Debug, Default)]
pub(crate) struct HasSelectorDeps {
    pub(crate) arg_deps: TriggerDeps,
    pub(crate) anchor_classes: HashSet<AtomId>,
    pub(crate) anchor_ids: HashSet<AtomId>,
    pub(crate) anchor_tags: HashSet<AtomId>,
    flags: u8,
}

impl HasSelectorDeps {
    const HF_ANCHOR_UNIVERSAL: u8 = 1 << 0;
    const HF_ANCHOR_SIBLING_AFTER: u8 = 1 << 1;
    const HF_USES_SIBLING: u8 = 1 << 2;
    const HF_LEADING_SIBLING: u8 = 1 << 3;

    #[inline]
    pub(crate) const fn anchor_has_sibling_after(&self) -> bool {
        (self.flags & Self::HF_ANCHOR_SIBLING_AFTER) != 0
    }

    #[inline]
    pub(crate) const fn uses_sibling_combinator(&self) -> bool {
        (self.flags & Self::HF_USES_SIBLING) != 0
    }

    #[inline]
    pub(crate) const fn uses_leading_sibling_combinator(&self) -> bool {
        (self.flags & Self::HF_LEADING_SIBLING) != 0
    }

    #[inline]
    pub(crate) fn mark_anchor_universal(&mut self) {
        self.flags |= Self::HF_ANCHOR_UNIVERSAL;
    }

    #[inline]
    pub(crate) fn mark_anchor_sibling_after(&mut self) {
        self.flags |= Self::HF_ANCHOR_SIBLING_AFTER;
    }

    #[inline]
    pub(crate) fn mark_uses_sibling(&mut self) {
        self.flags |= Self::HF_USES_SIBLING;
    }

    #[inline]
    pub(crate) fn mark_leading_sibling(&mut self) {
        self.flags |= Self::HF_LEADING_SIBLING;
    }

    pub(crate) fn anchor_might_match(
        &self,
        tag: AtomId,
        id_attr: Option<AtomId>,
        classes: &[AtomId],
    ) -> bool {
        (self.flags & Self::HF_ANCHOR_UNIVERSAL) != 0
            || self.anchor_tags.contains(&tag)
            || id_attr.is_some_and(|id| self.anchor_ids.contains(&id))
            || classes.iter().any(|c| self.anchor_classes.contains(c))
    }
}

/// Summary of selector features referenced across rules for O(1) restyle skipping & scoping.
#[derive(Clone, Debug, Default)]
pub(crate) struct SelectorDeps {
    pub(crate) pseudo_states: u32,
    pub(crate) classes: HashSet<AtomId>,
    pub(crate) ids: HashSet<AtomId>,
    pub(crate) attrs: HashSet<AtomId>,
    pub(crate) ancestor_deps: TriggerDeps,
    pub(crate) sibling_deps: TriggerDeps,
    pub(crate) has_deps: HasSelectorDeps,
    flags: u8,
}

impl SelectorDeps {
    const FLAG_TRACKS_CLASS_ATTR: u8 = 1 << 0;
    const FLAG_USES_HAS: u8 = 1 << 1;
    const FLAG_USES_SIBLINGS: u8 = 1 << 2;
    const FLAG_USES_EMPTY: u8 = 1 << 3;
    const FLAG_USES_DESCENDANTS: u8 = 1 << 4;
    const FLAG_USES_REVERSE_STRUCTURAL: u8 = 1 << 5;

    #[inline]
    pub(crate) const fn tracks_class_attr(&self) -> bool {
        (self.flags & Self::FLAG_TRACKS_CLASS_ATTR) != 0
    }

    #[inline]
    pub(crate) const fn uses_has(&self) -> bool {
        (self.flags & Self::FLAG_USES_HAS) != 0
    }

    #[inline]
    pub(crate) const fn uses_siblings(&self) -> bool {
        (self.flags & Self::FLAG_USES_SIBLINGS) != 0
    }

    #[inline]
    pub(crate) const fn uses_empty(&self) -> bool {
        (self.flags & Self::FLAG_USES_EMPTY) != 0
    }

    #[inline]
    pub(crate) const fn uses_reverse_structural(&self) -> bool {
        (self.flags & Self::FLAG_USES_REVERSE_STRUCTURAL) != 0
    }

    #[inline]
    pub(crate) fn watches_class(&self, cls: AtomId) -> bool {
        self.tracks_class_attr() || self.classes.contains(&cls)
    }

    #[inline]
    pub(crate) fn watches_attr(&self, attr: AtomId) -> bool {
        self.attrs.contains(&attr)
    }

    #[inline]
    pub(crate) fn watches_state(&self, toggled_bits: u32) -> bool {
        (self.pseudo_states & toggled_bits) != 0
    }

    pub(crate) fn mark_class_attr(&mut self) {
        self.flags |= Self::FLAG_TRACKS_CLASS_ATTR;
    }

    pub(crate) fn mark_has(&mut self) {
        self.flags |= Self::FLAG_USES_HAS;
    }

    pub(crate) fn mark_siblings(&mut self) {
        self.flags |= Self::FLAG_USES_SIBLINGS;
    }

    pub(crate) fn mark_empty(&mut self) {
        self.flags |= Self::FLAG_USES_EMPTY;
    }

    pub(crate) fn mark_descendants(&mut self) {
        self.flags |= Self::FLAG_USES_DESCENDANTS;
    }

    pub(crate) fn mark_reverse_structural(&mut self) {
        self.flags |= Self::FLAG_USES_REVERSE_STRUCTURAL;
    }
}

#[derive(Clone, Copy)]
struct CollectMode(u8);

impl CollectMode {
    const IN_HAS: u8 = 1 << 0;
    const TO_ANCESTORS: u8 = 1 << 1;
    const TO_SIBLINGS: u8 = 1 << 2;

    const fn base() -> Self {
        Self(0)
    }

    const fn ancestor_seed() -> Self {
        Self(Self::TO_ANCESTORS)
    }

    const fn has_seed() -> Self {
        Self(Self::IN_HAS)
    }

    #[inline]
    const fn in_has(self) -> bool {
        (self.0 & Self::IN_HAS) != 0
    }

    #[inline]
    const fn to_ancestors(self) -> bool {
        (self.0 & Self::TO_ANCESTORS) != 0
    }

    #[inline]
    const fn to_siblings(self) -> bool {
        (self.0 & Self::TO_SIBLINGS) != 0
    }

    const fn with_combinator(self, comb: Option<Combinator>) -> Self {
        match comb {
            Some(Combinator::Descendant | Combinator::Child) => Self(self.0 | Self::TO_ANCESTORS),
            Some(Combinator::NextSibling | Combinator::SubsequentSibling) => {
                Self(self.0 | Self::TO_SIBLINGS)
            }
            None => self,
        }
    }

    const fn with_siblings(self) -> Self {
        Self(self.0 | Self::TO_SIBLINGS)
    }
}

pub(crate) fn collect_selector_deps(
    list: &SelectorList,
    atoms: &AtomPool,
    deps: &mut SelectorDeps,
) {
    let mode = CollectMode::base();
    for complex in &list.0 {
        collect_complex_with_mode(complex, atoms, deps, mode);
    }
}

pub(crate) fn collect_selector_deps_as_ancestor(
    list: &SelectorList,
    atoms: &AtomPool,
    deps: &mut SelectorDeps,
) {
    let mode = CollectMode::ancestor_seed();
    for complex in &list.0 {
        collect_complex_with_mode(complex, atoms, deps, mode);
    }
}

fn collect_complex_with_mode(
    complex: &ComplexSelector,
    atoms: &AtomPool,
    deps: &mut SelectorDeps,
    base_mode: CollectMode,
) {
    if !base_mode.in_has() {
        if complex
            .combinators
            .iter()
            .any(|c| matches!(c, Combinator::Descendant | Combinator::Child))
        {
            deps.mark_descendants();
        }
        if complex
            .combinators
            .iter()
            .any(|c| matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling))
        {
            deps.mark_siblings();
        }
    }
    for (idx, comp) in complex.components.iter().enumerate() {
        let next_comb = complex.combinators.get(idx).copied();
        let mode = base_mode.with_combinator(next_comb);
        let sibling_after = has_sibling_combinator_from(&complex.combinators, idx);
        collect_compound(comp, atoms, deps, mode, sibling_after);
    }
}

fn has_sibling_combinator_from(combinators: &[Combinator], idx: usize) -> bool {
    combinators.get(idx..).is_some_and(|slice| {
        slice
            .iter()
            .any(|c| matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling))
    })
}

fn collect_compound(
    comp: &CompoundSelector,
    atoms: &AtomPool,
    deps: &mut SelectorDeps,
    mode: CollectMode,
    sibling_after: bool,
) {
    if let Some(tag) = comp.tag {
        record_tag(deps, tag, mode);
    }
    if let Some(id) = comp.id {
        record_id(deps, id, mode);
    }
    for &cls in &comp.classes {
        record_class(deps, cls, mode);
    }
    for attr in &comp.attrs {
        if attr.name == atoms.wk.class {
            record_class_attr(deps, mode);
        }
        record_attr(deps, attr.name, mode);
    }
    for p in &comp.pseudos {
        collect_pseudo(p, comp, atoms, deps, mode, sibling_after);
    }
}

fn collect_pseudo(
    p: &PseudoClass,
    host_comp: &CompoundSelector,
    atoms: &AtomPool,
    deps: &mut SelectorDeps,
    mode: CollectMode,
    sibling_after: bool,
) {
    match p {
        PseudoClass::State(st) => record_state(deps, st.bits(), mode),
        PseudoClass::Empty => record_empty(deps, mode),
        PseudoClass::DirRtl | PseudoClass::DirLtr => record_attr(deps, atoms.wk.dir, mode),
        PseudoClass::LastChild
        | PseudoClass::OnlyChild
        | PseudoClass::LastOfType
        | PseudoClass::OnlyOfType => {
            deps.mark_siblings();
            deps.mark_reverse_structural();
        }
        PseudoClass::FirstChild | PseudoClass::FirstOfType => deps.mark_siblings(),
        PseudoClass::NthOfType { from_end, .. } => {
            deps.mark_siblings();
            if *from_end {
                deps.mark_reverse_structural();
            }
        }
        PseudoClass::NthChild { from_end, of, .. } => {
            deps.mark_siblings();
            if *from_end {
                deps.mark_reverse_structural();
            }
            if let Some(sub) = of {
                let sib_mode = mode.with_siblings();
                for c in &sub.0 {
                    collect_complex_with_mode(c, atoms, deps, sib_mode);
                }
            }
        }
        PseudoClass::Is(sub) | PseudoClass::Where(sub) | PseudoClass::Not(sub) => {
            for c in &sub.0 {
                collect_complex_with_mode(c, atoms, deps, mode);
            }
        }
        PseudoClass::Has(has) => {
            deps.mark_has();
            record_has_anchor(host_comp, &mut deps.has_deps);
            if sibling_after {
                deps.has_deps.mark_anchor_sibling_after();
            }
            let has_mode = CollectMode::has_seed();
            for r in &has.rels {
                let leading_sib = matches!(
                    r.leading,
                    Combinator::NextSibling | Combinator::SubsequentSibling
                );
                if leading_sib
                    || r.complex.combinators.iter().any(|c| {
                        matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling)
                    })
                {
                    deps.has_deps.mark_uses_sibling();
                }
                if leading_sib {
                    deps.has_deps.mark_leading_sibling();
                }
                collect_complex_with_mode(&r.complex, atoms, deps, has_mode);
            }
        }
        _ => {}
    }
}

fn record_has_anchor(comp: &CompoundSelector, has: &mut HasSelectorDeps) {
    if let Some(id) = comp.id {
        has.anchor_ids.insert(id);
        return;
    }
    if let Some(&cls) = comp.classes.first() {
        has.anchor_classes.insert(cls);
        return;
    }
    if let Some(tag) = comp.tag {
        has.anchor_tags.insert(tag);
        return;
    }
    let mut found_specific = false;
    for p in &comp.pseudos {
        if let PseudoClass::Is(list) | PseudoClass::Where(list) = p {
            for complex in &list.0 {
                if let Some(last) = complex.components.last() {
                    record_has_anchor(last, has);
                    found_specific = true;
                }
            }
        }
    }
    if !found_specific {
        has.mark_anchor_universal();
    }
}

fn record_tag(deps: &mut SelectorDeps, tag: AtomId, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.tags.insert(tag);
        return;
    }
    if mode.to_ancestors() {
        deps.ancestor_deps.tags.insert(tag);
    }
    if mode.to_siblings() {
        deps.sibling_deps.tags.insert(tag);
    }
}

fn record_id(deps: &mut SelectorDeps, id: AtomId, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.ids.insert(id);
        return;
    }
    deps.ids.insert(id);
    if mode.to_ancestors() {
        deps.ancestor_deps.ids.insert(id);
    }
    if mode.to_siblings() {
        deps.sibling_deps.ids.insert(id);
    }
}

fn record_class(deps: &mut SelectorDeps, cls: AtomId, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.classes.insert(cls);
        return;
    }
    deps.classes.insert(cls);
    if mode.to_ancestors() {
        deps.ancestor_deps.classes.insert(cls);
    }
    if mode.to_siblings() {
        deps.sibling_deps.classes.insert(cls);
    }
}

fn record_attr(deps: &mut SelectorDeps, attr: AtomId, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.attrs.insert(attr);
        return;
    }
    deps.attrs.insert(attr);
    if mode.to_ancestors() {
        deps.ancestor_deps.attrs.insert(attr);
    }
    if mode.to_siblings() {
        deps.sibling_deps.attrs.insert(attr);
    }
}

fn record_class_attr(deps: &mut SelectorDeps, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.mark_class_attr();
        return;
    }
    deps.mark_class_attr();
    if mode.to_ancestors() {
        deps.ancestor_deps.mark_class_attr();
    }
    if mode.to_siblings() {
        deps.sibling_deps.mark_class_attr();
    }
}

fn record_state(deps: &mut SelectorDeps, bits: u32, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.states |= bits;
        return;
    }
    deps.pseudo_states |= bits;
    if mode.to_ancestors() {
        deps.ancestor_deps.states |= bits;
    }
    if mode.to_siblings() {
        deps.sibling_deps.states |= bits;
    }
}

fn record_empty(deps: &mut SelectorDeps, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.mark_empty();
        return;
    }
    deps.mark_empty();
    if mode.to_ancestors() {
        deps.ancestor_deps.mark_empty();
    }
    if mode.to_siblings() {
        deps.sibling_deps.mark_empty();
    }
}
