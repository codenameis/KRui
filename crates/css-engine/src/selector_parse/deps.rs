//! Scoped selector dependency extraction (`ancestor_deps`, `sibling_deps`, `:has()` anchors).

use super::Combinator;
use crate::atoms::AtomId;
use std::collections::HashSet;

const TD_CLASS_ATTR: u8 = 1 << 0;
const TD_EMPTY: u8 = 1 << 1;
const TD_ID_ATTR: u8 = 1 << 2;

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
    pub(crate) const fn tracks_id_attr(&self) -> bool {
        (self.flags & TD_ID_ATTR) != 0
    }

    #[inline]
    pub(crate) fn mark_class_attr(&mut self) {
        self.flags |= TD_CLASS_ATTR;
    }

    #[inline]
    pub(crate) fn mark_id_attr(&mut self) {
        self.flags |= TD_ID_ATTR;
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
        self.tracks_id_attr()
            || old_id.is_some_and(|id| self.ids.contains(&id))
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
    const FLAG_USES_ANY_ATTR: u8 = 1 << 6;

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
        (self.flags & Self::FLAG_USES_ANY_ATTR) != 0 || self.attrs.contains(&attr)
    }

    pub(crate) fn mark_any_attr(&mut self) {
        self.flags |= Self::FLAG_USES_ANY_ATTR;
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

mod collect;
pub(crate) use self::collect::{collect_selector_deps, collect_selector_deps_as_ancestor};
