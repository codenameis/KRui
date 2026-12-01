//! Selector dependency index for safely bypassing unreferenced Stylo DOM mutations.

use std::collections::HashSet;

use selectors::parser::Component;
use style::selector_parser::{NonTSPseudoClass, SelectorImpl};
use style::servo::attr::AttrValue;
use style::shared_lock::SharedRwLockReadGuard;
use style::stylesheets::{CssRule, CssRules, DocumentStyleSheet, StylesheetInDocument};
use style::values::AtomIdent;
use style::LocalName;
use stylo_dom::ElementState;

use crate::dom_mutations::map_dom_state;
use crate::engine::StyloStyleEngine;
use crate::{ElementAttr, StyloDomMutation, StyloNodeId};

/// Compact index of classes, IDs, attribute names, and pseudo-states referenced across all active sheets.
pub(crate) struct SelectorDepIndex {
    classes: HashSet<AtomIdent>,
    ids: HashSet<AtomIdent>,
    attrs: HashSet<LocalName>,
    states: ElementState,
    conservative_attrs: bool,
}

impl Default for SelectorDepIndex {
    fn default() -> Self {
        Self {
            classes: HashSet::new(),
            ids: HashSet::new(),
            attrs: HashSet::new(),
            states: ElementState::empty(),
            conservative_attrs: false,
        }
    }
}

impl SelectorDepIndex {
    pub(crate) fn rebuild<'a>(
        &mut self,
        sheets: impl Iterator<Item = &'a DocumentStyleSheet>,
        guard: &SharedRwLockReadGuard<'_>,
    ) {
        self.classes.clear();
        self.ids.clear();
        self.attrs.clear();
        self.states = ElementState::empty();
        self.conservative_attrs = false;
        for sheet in sheets {
            let contents = sheet.0.contents(guard);
            let rules = contents.rules.read_with(guard);
            self.index_rules(rules, guard);
        }
    }

    fn index_rules(&mut self, rules: &CssRules, guard: &SharedRwLockReadGuard<'_>) {
        for rule in &rules.0 {
            self.index_rule(rule, guard);
        }
    }

    fn index_rule(&mut self, rule: &CssRule, guard: &SharedRwLockReadGuard<'_>) {
        match rule {
            CssRule::Style(lock) => {
                let style_rule = lock.read_with(guard);
                for sel in style_rule.selectors.slice() {
                    self.index_selector_components(sel.iter_raw_match_order());
                }
                if let Some(sub) = style_rule.rules.as_ref() {
                    self.index_rules(sub.read_with(guard), guard);
                }
            }
            CssRule::Media(m) => self.index_rules(m.rules.read_with(guard), guard),
            CssRule::Supports(s) => self.index_rules(s.rules.read_with(guard), guard),
            CssRule::LayerBlock(l) => self.index_rules(l.rules.read_with(guard), guard),
            CssRule::Scope(sc) => {
                if let Some(ref start) = sc.bounds.start {
                    for sel in start.slice() {
                        self.index_selector_components(sel.iter_raw_match_order());
                    }
                }
                if let Some(ref end) = sc.bounds.end {
                    for sel in end.slice() {
                        self.index_selector_components(sel.iter_raw_match_order());
                    }
                }
                self.index_rules(sc.rules.read_with(guard), guard);
            }
            CssRule::Container(c) => self.index_rules(c.rules.read_with(guard), guard),
            CssRule::Document(d) => self.index_rules(d.rules.read_with(guard), guard),
            CssRule::StartingStyle(st) => self.index_rules(st.rules.read_with(guard), guard),
            CssRule::AppearanceBase(ab) => self.index_rules(ab.rules.read_with(guard), guard),
            CssRule::Namespace(_)
            | CssRule::Import(_)
            | CssRule::CustomMedia(_)
            | CssRule::FontFace(_)
            | CssRule::FontFeatureValues(_)
            | CssRule::FontPaletteValues(_)
            | CssRule::CounterStyle(_)
            | CssRule::Keyframes(_)
            | CssRule::Margin(_)
            | CssRule::Page(_)
            | CssRule::Property(_)
            | CssRule::LayerStatement(_)
            | CssRule::PositionTry(_)
            | CssRule::NestedDeclarations(_)
            | CssRule::ViewTransition(_) => {}
        }
    }

    fn index_selector_components<'a>(
        &mut self,
        iter: impl Iterator<Item = &'a Component<SelectorImpl>>,
    ) {
        for comp in iter {
            self.index_component(comp);
        }
    }

    fn insert_attr_name(&mut self, name: &LocalName) {
        self.attrs.insert(name.clone());
        let s: &str = &name.0;
        let lower = s.to_ascii_lowercase();
        self.attrs.insert(LocalName::from(lower.as_str()));
    }

    fn index_component(&mut self, comp: &Component<SelectorImpl>) {
        match comp {
            Component::Class(atom) => {
                self.classes.insert(atom.clone());
            }
            Component::ID(atom) => {
                self.ids.insert(atom.clone());
            }
            Component::AttributeInNoNamespaceExists {
                local_name,
                local_name_lower,
            } => {
                self.insert_attr_name(local_name);
                self.insert_attr_name(local_name_lower);
            }
            Component::AttributeInNoNamespace { local_name, .. } => {
                self.insert_attr_name(local_name);
            }
            Component::AttributeOther(boxed) => {
                self.insert_attr_name(&boxed.local_name);
                self.insert_attr_name(&boxed.local_name_lower);
            }
            Component::NonTSPseudoClass(pc) => self.index_pseudo_class(pc),
            Component::Negation(list) | Component::Is(list) | Component::Where(list) => {
                for sel in list.slice() {
                    self.index_selector_components(sel.iter_raw_match_order());
                }
            }
            Component::NthOf(nth_of) => {
                for sel in nth_of.selectors() {
                    self.index_selector_components(sel.iter_raw_match_order());
                }
            }
            Component::Has(rel_list) => {
                for rel in rel_list.iter() {
                    self.index_selector_components(rel.selector.iter_raw_match_order());
                }
            }
            Component::Slotted(sel) => self.index_selector_components(sel.iter_raw_match_order()),
            Component::Host(opt_sel) => {
                if let Some(sel) = opt_sel {
                    self.index_selector_components(sel.iter_raw_match_order());
                }
            }
            Component::Part(_) => self.conservative_attrs = true,
            Component::LocalName(_)
            | Component::ExplicitUniversalType
            | Component::ExplicitAnyNamespace
            | Component::ExplicitNoNamespace
            | Component::DefaultNamespace(_)
            | Component::Namespace(..)
            | Component::Root
            | Component::Empty
            | Component::Scope
            | Component::ImplicitScope
            | Component::ParentSelector
            | Component::Nth(_)
            | Component::Invalid(_)
            | Component::PseudoElement(_)
            | Component::Combinator(_)
            | Component::RelativeSelectorAnchor => {}
        }
    }

    fn index_pseudo_class(&mut self, pc: &NonTSPseudoClass) {
        let flag = pc.state_flag();
        if !flag.is_empty() {
            self.states.insert(flag);
        }
        match pc {
            NonTSPseudoClass::Link | NonTSPseudoClass::AnyLink => {
                self.attrs.insert(LocalName::from("href"));
            }
            NonTSPseudoClass::Lang(_) => {
                self.attrs.insert(LocalName::from("lang"));
            }
            _ => {}
        }
    }

    fn class_attr_referenced(&self) -> bool {
        self.conservative_attrs || self.attrs.contains(&LocalName::from("class"))
    }

    fn id_attr_referenced(&self) -> bool {
        self.conservative_attrs || self.attrs.contains(&LocalName::from("id"))
    }
}

fn normalize_attr_list(attrs: &[ElementAttr]) -> Option<Vec<(LocalName, String)>> {
    let mut out: Vec<(LocalName, String)> = Vec::with_capacity(attrs.len());
    for attr in attrs {
        let lower = attr.name.to_ascii_lowercase();
        if matches!(lower.as_str(), "id" | "class" | "style" | "href" | "lang") {
            return None;
        }
        let key = LocalName::from(lower.as_str());
        if let Some((_, existing)) = out.iter_mut().find(|(k, _)| *k == key) {
            *existing = attr.value.clone();
        } else {
            out.push((key, attr.value.clone()));
        }
    }
    Some(out)
}

impl StyloStyleEngine {
    pub(crate) fn on_stylesheets_mutated(&mut self) {
        self.lowering_cache.borrow_mut().clear();
        self.rebuild_selector_deps();
        self.dom.mark_all_dirty();
        self.lazy_pseudos_dirty = true;
    }

    pub(crate) fn rebuild_selector_deps(&mut self) {
        let guard = self.dom.shared_lock.read();
        self.selector_deps
            .rebuild(self.sheets.iter().map(|s| &s.sheet), &guard);
    }

    pub(crate) fn record_filter_skip(&mut self) {
        let mut c = self.perf_counters.get();
        c.restyle_skipped_by_filter += 1;
        self.perf_counters.set(c);
    }

    /// Attempts to apply `mutation` silently in-place without dirtying Stylo or recording snapshots
    /// when none of the mutated classes, attributes, IDs, or state bits appear in any stylesheet.
    pub(crate) fn try_apply_filtered_mutation(&mut self, mutation: &StyloDomMutation) -> bool {
        match mutation {
            StyloDomMutation::SetClasses { node, classes } => {
                self.try_skip_set_classes(*node, classes)
            }
            StyloDomMutation::SetId { node, id } => self.try_skip_set_id(*node, id.as_deref()),
            StyloDomMutation::SetState { node, state } => self.try_skip_set_state(*node, *state),
            StyloDomMutation::SetSingleAttribute { node, name, value } => {
                self.try_skip_single_attr(*node, name, value.as_deref())
            }
            StyloDomMutation::SetAttributes { node, attrs } => {
                self.try_skip_set_attrs(*node, attrs)
            }
            _ => false,
        }
    }

    fn try_skip_set_classes(&mut self, node: StyloNodeId, classes: &[String]) -> bool {
        if self.selector_deps.class_attr_referenced() {
            return false;
        }
        let Some(idx) = self.dom.resolve_live(node) else {
            return false;
        };
        let next: Vec<AtomIdent> = classes
            .iter()
            .filter(|s| !s.trim().is_empty())
            .map(|s| AtomIdent::from(s.as_str()))
            .collect();
        let old = &self.dom.slots[idx as usize].classes;
        if old
            .iter()
            .any(|a| !next.contains(a) && self.selector_deps.classes.contains(a))
            || next
                .iter()
                .any(|a| !old.contains(a) && self.selector_deps.classes.contains(a))
        {
            return false;
        }
        self.dom.slots[idx as usize].classes = next;
        self.record_filter_skip();
        true
    }

    fn try_skip_set_id(&mut self, node: StyloNodeId, id: Option<&str>) -> bool {
        if self.selector_deps.id_attr_referenced() {
            return false;
        }
        let Some(idx) = self.dom.resolve_live(node) else {
            return false;
        };
        let next = id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(AtomIdent::from);
        let old = &self.dom.slots[idx as usize].id;
        if old == &next {
            self.record_filter_skip();
            return true;
        }
        if old
            .as_ref()
            .is_some_and(|o| self.selector_deps.ids.contains(o))
            || next
                .as_ref()
                .is_some_and(|n| self.selector_deps.ids.contains(n))
        {
            return false;
        }
        self.dom.slots[idx as usize].id = next;
        self.record_filter_skip();
        true
    }

    fn try_skip_set_state(&mut self, node: StyloNodeId, state: crate::DomElementState) -> bool {
        let Some(idx) = self.dom.resolve_live(node) else {
            return false;
        };
        let old = self.dom.slots[idx as usize].state;
        let next = map_dom_state(state);
        if !((old ^ next) & self.selector_deps.states).is_empty() {
            return false;
        }
        self.dom.slots[idx as usize].state = next;
        self.record_filter_skip();
        true
    }

    fn try_skip_single_attr(&mut self, node: StyloNodeId, name: &str, value: Option<&str>) -> bool {
        if self.selector_deps.conservative_attrs {
            return false;
        }
        let lower = name.to_ascii_lowercase();
        if matches!(lower.as_str(), "id" | "class" | "style" | "href" | "lang") {
            return false;
        }
        let key = LocalName::from(lower.as_str());
        if self.selector_deps.attrs.contains(&key) {
            return false;
        }
        let Some(idx) = self.dom.resolve_live(node) else {
            return false;
        };
        let attrs = &mut self.dom.slots[idx as usize].attrs;
        match value {
            Some(val) => {
                if let Some((_, existing)) = attrs.iter_mut().find(|(k, _)| *k == key) {
                    *existing = AttrValue::String(val.to_string());
                } else {
                    attrs.push((key, AttrValue::String(val.to_string())));
                }
            }
            None => attrs.retain(|(k, _)| *k != key),
        }
        self.record_filter_skip();
        true
    }

    fn try_skip_set_attrs(&mut self, node: StyloNodeId, attrs: &[ElementAttr]) -> bool {
        if self.selector_deps.conservative_attrs {
            return false;
        }
        let Some(next) = normalize_attr_list(attrs) else {
            return false;
        };
        let Some(idx) = self.dom.resolve_live(node) else {
            return false;
        };
        let slot = &self.dom.slots[idx as usize];
        if slot.id.is_some()
            || !slot.classes.is_empty()
            || slot
                .attrs
                .iter()
                .any(|(k, _)| self.selector_deps.attrs.contains(k))
            || next
                .iter()
                .any(|(k, _)| self.selector_deps.attrs.contains(k))
        {
            return false;
        }
        self.dom.slots[idx as usize].attrs = next
            .into_iter()
            .map(|(k, v)| (k, AttrValue::String(v)))
            .collect();
        self.record_filter_skip();
        true
    }
}
