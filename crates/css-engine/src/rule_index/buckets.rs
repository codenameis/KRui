//! Rightmost-keyed rule bucket sets and merged [`RuleIndex`] queries.

use super::{
    IndexedRule, LayerTable, ParsedStylesheet, PropertyDef, RawFontFaceRule, RawKeyframesRule,
    SheetEntry, SheetFlags,
};
use crate::atoms::{AtomId, AtomPool};
use crate::dom::DomArena;
use crate::media_query::MediaDeps;
use crate::selector_match::ScopeFrame;
use crate::selector_parse::{
    SelectorDeps, collect_selector_deps, collect_selector_deps_as_ancestor,
};
use crate::{DeviceConfig, PseudoElementKind, StyleSheetOrigin};
use smallvec::SmallVec;
use std::collections::HashMap;
use std::sync::Arc;

fn build_origin_layers(sheets: &[SheetEntry], unstyled: bool) -> (LayerTable, LayerTable) {
    let (mut ua_layers, mut author_layers) = (LayerTable::default(), LayerTable::default());
    for (origin, table) in [
        (StyleSheetOrigin::UserAgent, &mut ua_layers),
        (StyleSheetOrigin::Author, &mut author_layers),
    ] {
        for sheet in sheets {
            if sheet.origin != origin || (sheet.is_unstyled_ua && !unstyled) {
                continue;
            }
            for layer in &sheet.parsed.layer_decls {
                let qualified = qualify_sheet_layer_name(sheet.handle.0, layer);
                table.declare(&qualified);
            }
        }
        table.finalize();
    }
    (ua_layers, author_layers)
}

fn qualify_sheet_layer_name(sheet_id: u64, raw: &str) -> String {
    raw.split('.')
        .map(|seg| {
            if let Some(seq) = seg.strip_prefix("__anon_") {
                format!("__anon_s{sheet_id}_{seq}")
            } else {
                seg.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(".")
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
        if let Some(id_atom) = slot.id_attr()
            && let Some(id_rules) = self.id_buckets.get(&id_atom)
        {
            push_bucket(id_rules, out);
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
    pub(crate) fn rebuild(&mut self, atoms: &AtomPool, unstyled: bool, cfg: DeviceConfig) {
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
        let (ua_layers, author_layers) = build_origin_layers(&sheets, unstyled);
        let mut source_order = 0_u32;
        let mut rule_id = 0_u32;
        let mut eff_pseudo = [false; 5];
        for (origin, table) in [
            (StyleSheetOrigin::UserAgent, &ua_layers),
            (StyleSheetOrigin::Author, &author_layers),
        ] {
            for sheet in &sheets {
                if sheet.origin != origin || (sheet.is_unstyled_ua && !unstyled) {
                    continue;
                }
                self.merge_sheet_metadata(&sheet.parsed, cfg);
                self.index_sheet_rules(
                    sheet,
                    table,
                    atoms,
                    (&mut source_order, &mut rule_id, &mut eff_pseudo),
                );
            }
        }
        self.has_effective_pseudo = eff_pseudo;
        self.sheets = sheets;
        self.epoch = self.epoch.wrapping_add(1);
    }

    fn index_sheet_rules(
        &mut self,
        sheet: &SheetEntry,
        table: &LayerTable,
        atoms: &AtomPool,
        (source_order, rule_id, eff_pseudo): (&mut u32, &mut u32, &mut [bool; 5]),
    ) {
        for (selectors, base_block) in &sheet.parsed.rules {
            let layer_order = base_block.layer_name.as_deref().and_then(|name| {
                let qualified = qualify_sheet_layer_name(sheet.handle.0, name);
                table.lookup(&qualified)
            });
            let mut block = (**base_block).clone();
            block.layer_order = layer_order;
            block.source_order = *source_order;
            *source_order = source_order.saturating_add(1);
            let shared_block = Arc::new(block);
            record_scope_deps(&shared_block.scopes, atoms, &mut self.selector_deps);
            for decl in &shared_block.decls {
                if decl.name == "content" || decl.name == "all" {
                    record_content_attr_deps(&decl.value, atoms, &mut self.selector_deps);
                }
            }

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
                    rule_id: *rule_id,
                    selector: sel.clone(),
                    block: Arc::clone(&shared_block),
                };
                *rule_id = rule_id.saturating_add(1);
                self.insert_rule(item);
            }
        }
    }

    fn merge_sheet_metadata(&mut self, parsed: &ParsedStylesheet, cfg: DeviceConfig) {
        for prop in &parsed.properties {
            if prop.media.iter().all(|m| m.matches(cfg)) {
                self.properties.insert(prop.name.clone(), prop.clone());
            }
        }
        for kf in &parsed.keyframes {
            if !kf.media.iter().all(|m| m.matches(cfg)) {
                continue;
            }
            if let Some(pos) = self.keyframes.iter().position(|k| k.name == kf.name) {
                self.keyframes[pos] = kf.clone();
            } else {
                self.keyframes.push(kf.clone());
            }
        }
        for ff in &parsed.font_faces {
            if ff.media.iter().all(|m| m.matches(cfg)) {
                self.font_faces.push(ff.clone());
            }
        }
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
            if sheet
                .parsed
                .properties
                .iter()
                .flat_map(|p| &p.media)
                .chain(sheet.parsed.keyframes.iter().flat_map(|k| &k.media))
                .chain(sheet.parsed.font_faces.iter().flat_map(|f| &f.media))
                .any(|mq| mq.matches(old_cfg) != mq.matches(new_cfg))
            {
                return true;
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

fn record_content_attr_deps(raw: &str, atoms: &AtomPool, deps: &mut SelectorDeps) {
    let bytes = raw.as_bytes();
    if bytes.windows(4).any(|w| w.eq_ignore_ascii_case(b"var(")) {
        deps.mark_any_attr();
        return;
    }
    let mut i = 0_usize;
    while i + 5 <= bytes.len() {
        if bytes[i..i + 5].eq_ignore_ascii_case(b"attr(") {
            let start = i + 5;
            let Some(rel_end) = raw[start..].find(')') else {
                deps.mark_any_attr();
                return;
            };
            let ident = raw[start..start + rel_end]
                .split_whitespace()
                .next()
                .unwrap_or("");
            if !ident.is_empty() {
                if let Some(atom) = atoms.lookup(&ident.to_ascii_lowercase()) {
                    deps.attrs.insert(atom);
                } else {
                    deps.mark_any_attr();
                    return;
                }
            }
            i = start + rel_end + 1;
            continue;
        }
        i += 1;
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
