//! Stylesheet registry, cascade `@layer` order, `@property` registry, rightmost selector
//! bucketing, and aggregated `SelectorDeps` for O(1) restyle skipping.

use crate::atoms::{AtomId, AtomPool};
use crate::dom::DomArena;
use crate::media_query::{ContainerQuery, MediaDeps, MediaQueryList};
use crate::selector_match::ScopeFrame;
use crate::selector_parse::{
    collect_selector_deps, collect_selector_deps_as_ancestor, ComplexSelector, SelectorDeps,
};
use crate::{CssDiagnostic, DeviceConfig, PseudoElementKind, StyleSheetHandle, StyleSheetOrigin};
use smallvec::SmallVec;
use std::collections::HashMap;
use std::sync::Arc;

/// Unparsed CSS declaration preserved until cascade & `var()` substitution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RawDeclaration {
    pub(crate) name: String,
    pub(crate) value: String,
    pub(crate) important: bool,
}

/// Shared metadata across selectors in one rule block.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RuleBlock {
    pub(crate) origin: StyleSheetOrigin,
    pub(crate) layer_name: Option<String>,
    pub(crate) layer_order: Option<u16>,
    pub(crate) source_order: u32,
    pub(crate) media: Vec<MediaQueryList>,
    pub(crate) containers: Vec<ContainerQuery>,
    pub(crate) scopes: Vec<ScopeFrame>,
    pub(crate) decls: Vec<RawDeclaration>,
}

/// Single flattened complex selector paired with its rule declarations and conditions.
#[derive(Clone, Debug)]
pub(crate) struct IndexedRule {
    pub(crate) rule_id: u32,
    pub(crate) selector: ComplexSelector,
    pub(crate) block: Arc<RuleBlock>,
}

/// Registered `@property` typed custom property descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PropertyDef {
    pub(crate) name: String,
    pub(crate) syntax: String,
    pub(crate) inherits: bool,
    pub(crate) initial_value: Option<String>,
}

/// Raw parsed keyframe stop prior to converting paint/layout patch operations.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawKeyframeStop {
    pub(crate) offset: f32,
    pub(crate) easing_raw: Option<String>,
    pub(crate) decls: Vec<RawDeclaration>,
}

/// Raw `@keyframes <name>` rule retained per stylesheet.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawKeyframesRule {
    pub(crate) name: String,
    pub(crate) stops: Vec<RawKeyframeStop>,
}

/// Raw `@font-face` descriptor bundle retained per stylesheet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RawFontFaceRule {
    pub(crate) family: String,
    pub(crate) src: String,
    pub(crate) weight: String,
    pub(crate) style: String,
    pub(crate) unicode_range: String,
    pub(crate) ascent_override: String,
    pub(crate) descent_override: String,
    pub(crate) line_gap_override: String,
}

const SF_CONTAINER_QUERIES: u8 = 1 << 0;
const SF_SIZE_CONTAINERS: u8 = 1 << 1;
const SF_VIEWPORT_UNITS: u8 = 1 << 2;
const SF_CONTAINER_UNITS: u8 = 1 << 3;
const SF_VIEWPORT_W: u8 = 1 << 4;
const SF_VIEWPORT_H: u8 = 1 << 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SheetFlags(pub(crate) u8);

impl SheetFlags {
    #[inline]
    pub(crate) const fn has_container_queries(self) -> bool {
        (self.0 & SF_CONTAINER_QUERIES) != 0
    }

    #[inline]
    pub(crate) const fn has_size_containers(self) -> bool {
        (self.0 & SF_SIZE_CONTAINERS) != 0
    }

    #[inline]
    pub(crate) const fn uses_viewport_units(self) -> bool {
        (self.0 & (SF_VIEWPORT_UNITS | SF_VIEWPORT_W | SF_VIEWPORT_H)) != 0
    }

    #[inline]
    pub(crate) const fn uses_container_units(self) -> bool {
        (self.0 & SF_CONTAINER_UNITS) != 0
    }

    #[inline]
    pub(crate) fn set_container_queries(&mut self) {
        self.0 |= SF_CONTAINER_QUERIES;
    }

    #[inline]
    pub(crate) fn set_size_containers(&mut self) {
        self.0 |= SF_SIZE_CONTAINERS;
    }

    #[inline]
    pub(crate) fn set_viewport_w(&mut self) {
        self.0 |= SF_VIEWPORT_W | SF_VIEWPORT_UNITS;
    }

    #[inline]
    pub(crate) fn set_viewport_h(&mut self) {
        self.0 |= SF_VIEWPORT_H | SF_VIEWPORT_UNITS;
    }

    #[inline]
    pub(crate) fn set_container_units(&mut self) {
        self.0 |= SF_CONTAINER_UNITS;
    }

    #[inline]
    pub(crate) fn merge(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// Intermediate result of parsing a single stylesheet string.
#[derive(Clone, Debug, Default)]
pub(crate) struct ParsedStylesheet {
    /// `@layer name;` and `@layer block` declarations in statement encounter order.
    pub(crate) layer_decls: Vec<String>,
    pub(crate) rules: Vec<(Vec<ComplexSelector>, Arc<RuleBlock>)>,
    pub(crate) properties: Vec<PropertyDef>,
    pub(crate) keyframes: Vec<RawKeyframesRule>,
    pub(crate) font_faces: Vec<RawFontFaceRule>,
    pub(crate) media_deps: MediaDeps,
    pub(crate) flags: SheetFlags,
    pub(crate) diagnostics: Vec<CssDiagnostic>,
}

/// Registered stylesheet entry paired with its cached parse output.
#[derive(Clone)]
pub(crate) struct SheetEntry {
    pub(crate) handle: StyleSheetHandle,
    pub(crate) origin: StyleSheetOrigin,
    pub(crate) is_unstyled_ua: bool,
    pub(crate) parsed: ParsedStylesheet,
}

/// Ordered CSS Cascade Layer registry assigning dense order ranks.
#[derive(Clone, Debug, Default)]
pub(crate) struct LayerTable {
    names: Vec<String>,
    index: HashMap<String, u16>,
}

impl LayerTable {
    pub(crate) fn declare(&mut self, name: &str) -> u16 {
        if let Some(&id) = self.index.get(name) {
            return id;
        }
        let id = u16::try_from(self.names.len()).unwrap_or(u16::MAX);
        self.names.push(name.to_owned());
        self.index.insert(name.to_owned(), id);
        id
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<u16> {
        self.index.get(name).copied()
    }
}

#[derive(Default)]
struct RuleBucketSet {
    id_buckets: HashMap<AtomId, Vec<IndexedRule>>,
    class_buckets: HashMap<AtomId, Vec<IndexedRule>>,
    tag_buckets: HashMap<AtomId, Vec<IndexedRule>>,
    universal_rules: Vec<IndexedRule>,
}

impl RuleBucketSet {
    fn clear(&mut self) {
        self.id_buckets.clear();
        self.class_buckets.clear();
        self.tag_buckets.clear();
        self.universal_rules.clear();
    }

    fn insert(&mut self, rule: IndexedRule) {
        let Some(rightmost) = rule.selector.components.last() else {
            self.universal_rules.push(rule);
            return;
        };
        if let Some(id) = rightmost.id {
            self.id_buckets.entry(id).or_default().push(rule);
        } else if let Some(&cls) = rightmost.classes.first() {
            self.class_buckets.entry(cls).or_default().push(rule);
        } else if let Some(tag) = rightmost.tag {
            self.tag_buckets.entry(tag).or_default().push(rule);
        } else {
            self.universal_rules.push(rule);
        }
    }

    fn collect_for_slot<'a>(
        &'a self,
        dom: &DomArena,
        node_idx: u32,
        cfg: DeviceConfig,
        out: &mut SmallVec<[&'a IndexedRule; 32]>,
    ) {
        let slot = &dom.slots[node_idx as usize];
        out.clear();
        let push_bucket = |bucket: &'a [IndexedRule], out: &mut SmallVec<[&'a IndexedRule; 32]>| {
            for r in bucket {
                if r.block.media.is_empty() || r.block.media.iter().all(|mq| mq.matches(cfg)) {
                    out.push(r);
                }
            }
        };
        push_bucket(&self.universal_rules, out);
        if let Some(tag_rules) = self.tag_buckets.get(&slot.tag) {
            push_bucket(tag_rules, out);
        }
        if let Some(id_atom) = slot.id_attr() {
            if let Some(id_rules) = self.id_buckets.get(&id_atom) {
                push_bucket(id_rules, out);
            }
        }
        for cls in dom.slot_classes(node_idx) {
            if let Some(cls_rules) = self.class_buckets.get(cls) {
                push_bucket(cls_rules, out);
            }
        }
    }
}

/// Merged, rightmost-keyed rule index across all active UA and Author stylesheets.
#[derive(Default)]
pub(crate) struct RuleIndex {
    pub(crate) sheets: Vec<SheetEntry>,
    pub(crate) layers: LayerTable,
    pub(crate) properties: HashMap<String, PropertyDef>,
    pub(crate) keyframes: Vec<RawKeyframesRule>,
    pub(crate) font_faces: Vec<RawFontFaceRule>,
    base_buckets: RuleBucketSet,
    pseudo_buckets: [RuleBucketSet; 5],
    has_effective_pseudo: [bool; 5],
    pub(crate) selector_deps: SelectorDeps,
    pub(crate) media_deps: MediaDeps,
    pub(crate) flags: SheetFlags,
    pub(crate) epoch: u64,
}

impl RuleIndex {
    /// Rebuilds the active index buckets and metadata from `self.sheets`.
    pub(crate) fn rebuild(&mut self, atoms: &AtomPool, unstyled: bool) {
        self.layers = LayerTable::default();
        self.properties.clear();
        self.keyframes.clear();
        self.font_faces.clear();
        self.base_buckets.clear();
        for b in &mut self.pseudo_buckets {
            b.clear();
        }
        self.has_effective_pseudo = [false; 5];
        self.selector_deps = SelectorDeps::default();
        self.media_deps = MediaDeps::default();
        self.flags = SheetFlags::default();

        let sheets = std::mem::take(&mut self.sheets);
        // First register layer order across active sheets (UA before Author).
        for origin in [StyleSheetOrigin::UserAgent, StyleSheetOrigin::Author] {
            for sheet in &sheets {
                if sheet.origin != origin || (sheet.is_unstyled_ua && !unstyled) {
                    continue;
                }
                for layer in &sheet.parsed.layer_decls {
                    self.layers.declare(layer);
                }
            }
        }

        let mut source_order = 0_u32;
        let mut rule_id = 0_u32;
        let mut eff_pseudo = [false; 5];
        for origin in [StyleSheetOrigin::UserAgent, StyleSheetOrigin::Author] {
            for sheet in &sheets {
                if sheet.origin != origin || (sheet.is_unstyled_ua && !unstyled) {
                    continue;
                }
                self.merge_sheet_metadata(&sheet.parsed);
                for (selectors, base_block) in &sheet.parsed.rules {
                    let layer_order = base_block
                        .layer_name
                        .as_deref()
                        .and_then(|name| self.layers.lookup(name));
                    let mut block = (**base_block).clone();
                    block.layer_order = layer_order;
                    block.source_order = source_order;
                    source_order = source_order.saturating_add(1);
                    let shared_block = Arc::new(block);
                    record_scope_deps(&shared_block.scopes, atoms, &mut self.selector_deps);

                    for sel in selectors {
                        if sel.pseudo_never_matches {
                            continue;
                        }
                        collect_selector_deps(
                            &crate::selector_parse::SelectorList(smallvec::smallvec![sel.clone()]),
                            atoms,
                            &mut self.selector_deps,
                        );
                        if let Some(pe) = sel.pseudo_element {
                            let idx = pseudo_bucket_idx(pe);
                            eff_pseudo[idx] |=
                                !matches!(pe, PseudoElementKind::Before | PseudoElementKind::After)
                                    || shared_block
                                        .decls
                                        .iter()
                                        .any(|d| d.name == "content" || d.name == "all");
                        }
                        let item = IndexedRule {
                            rule_id,
                            selector: sel.clone(),
                            block: Arc::clone(&shared_block),
                        };
                        rule_id = rule_id.saturating_add(1);
                        self.insert_rule(item);
                    }
                }
            }
        }
        self.has_effective_pseudo = eff_pseudo;
        self.sheets = sheets;
        self.epoch = self.epoch.wrapping_add(1);
    }

    fn merge_sheet_metadata(&mut self, parsed: &ParsedStylesheet) {
        for prop in &parsed.properties {
            self.properties.insert(prop.name.clone(), prop.clone());
        }
        for kf in &parsed.keyframes {
            if let Some(pos) = self.keyframes.iter().position(|k| k.name == kf.name) {
                self.keyframes[pos] = kf.clone();
            } else {
                self.keyframes.push(kf.clone());
            }
        }
        self.font_faces.extend(parsed.font_faces.iter().cloned());
        self.media_deps.merge(parsed.media_deps);
        self.flags.merge(parsed.flags);
    }

    fn insert_rule(&mut self, rule: IndexedRule) {
        if let Some(pe) = rule.selector.pseudo_element {
            self.pseudo_buckets[pseudo_bucket_idx(pe)].insert(rule);
            return;
        }
        self.base_buckets.insert(rule);
    }

    /// Collects all candidate base-element rules whose rightmost bucket matches `node_idx` and `@media` passes.
    pub(crate) fn collect_candidates<'a>(
        &'a self,
        dom: &DomArena,
        node_idx: u32,
        cfg: DeviceConfig,
        out: &mut SmallVec<[&'a IndexedRule; 32]>,
    ) {
        self.base_buckets.collect_for_slot(dom, node_idx, cfg, out);
    }

    /// Returns `true` if any rule targeting `pseudo` can actually materialize a pseudo-element.
    #[inline]
    pub(crate) const fn has_effective_pseudo_rules(&self, pseudo: PseudoElementKind) -> bool {
        self.has_effective_pseudo[pseudo_bucket_idx(pseudo)]
    }

    /// Returns candidate rules targeting `pseudo` filtered by `node_idx`'s originating rightmost key and `@media`.
    pub(crate) fn collect_pseudo_candidates<'a>(
        &'a self,
        dom: &DomArena,
        node_idx: u32,
        pseudo: PseudoElementKind,
        cfg: DeviceConfig,
        out: &mut SmallVec<[&'a IndexedRule; 32]>,
    ) {
        self.pseudo_buckets[pseudo_bucket_idx(pseudo)].collect_for_slot(dom, node_idx, cfg, out);
    }

    /// Returns `true` if any active `@media` block condition changes between `old_cfg` and `new_cfg`.
    pub(crate) fn any_media_flipped(
        &self,
        unstyled: bool,
        old_cfg: DeviceConfig,
        new_cfg: DeviceConfig,
    ) -> bool {
        for sheet in &self.sheets {
            if sheet.is_unstyled_ua && !unstyled {
                continue;
            }
            for (_, block) in &sheet.parsed.rules {
                if block
                    .media
                    .iter()
                    .any(|mq| mq.matches(old_cfg) != mq.matches(new_cfg))
                {
                    return true;
                }
            }
        }
        false
    }

    /// Returns `true` if any active `@container` query condition flips across container resize.
    pub(crate) fn any_container_query_flipped(
        &self,
        unstyled: bool,
        prev: (Option<f32>, Option<f32>),
        next: (Option<f32>, Option<f32>),
    ) -> bool {
        if !self.flags.has_container_queries() {
            return false;
        }
        for sheet in &self.sheets {
            if sheet.is_unstyled_ua && !unstyled {
                continue;
            }
            for (_, block) in &sheet.parsed.rules {
                if block
                    .containers
                    .iter()
                    .any(|cq| cq.matches(prev.0, prev.1) != cq.matches(next.0, next.1))
                {
                    return true;
                }
            }
        }
        false
    }
}

fn record_scope_deps(scopes: &[ScopeFrame], atoms: &AtomPool, deps: &mut SelectorDeps) {
    if scopes.is_empty() {
        return;
    }
    deps.mark_descendants();
    for scope in scopes {
        if let Some(start) = &scope.start {
            collect_selector_deps_as_ancestor(start, atoms, deps);
        }
        if let Some(limit) = &scope.limit {
            collect_selector_deps_as_ancestor(limit, atoms, deps);
        }
    }
}

#[inline]
const fn pseudo_bucket_idx(pseudo: PseudoElementKind) -> usize {
    match pseudo {
        PseudoElementKind::Before => 0,
        PseudoElementKind::After => 1,
        PseudoElementKind::Selection => 2,
        PseudoElementKind::Placeholder => 3,
        PseudoElementKind::Backdrop => 4,
    }
}
