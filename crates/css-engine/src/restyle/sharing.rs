//! Per-restyle-pass element + pseudo style-sharing cache keyed on `(tag, parent, container, matched_rules)`.

use crate::atoms::{AtomId, AtomPool};
use crate::calc_expr::{reset_vp_unit_mask, take_vp_unit_mask};
use crate::cascade::{
    build_computed_style, collect_effective_decls, finish_pseudo_style_from_decls, CascadeEnv,
    CascadeTarget, MatchedDecl, MatchedRuleKey,
};
use crate::computed_style::{pseudo_idx, ComputedNodeStyle};
use crate::rule_index::RawDeclaration;
use crate::sheet_parse::parse_inline_declarations;
use crate::PseudoElementKind;
use smallvec::SmallVec;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

const MAX_SHARING_ENTRIES: usize = 4096;

const PSEUDO_KINDS: [PseudoElementKind; 5] = [
    PseudoElementKind::Before,
    PseudoElementKind::After,
    PseudoElementKind::Selection,
    PseudoElementKind::Placeholder,
    PseudoElementKind::Backdrop,
];

pub(crate) type PseudoKeySlice = SmallVec<[(u8, SmallVec<[MatchedRuleKey; 16]>); 2]>;

/// Pre-computed ancestor hints threaded top-down during `restyle_subtree` to avoid upward DOM walks.
#[derive(Clone, Copy, Default)]
pub(crate) struct AncestorCascadeHints {
    pub(crate) flex_or_grid: bool,
    pub(crate) container_dims: (Option<f32>, Option<f32>),
}

struct SharedStyleEntry {
    tag: AtomId,
    parent_ptr: usize,
    parent_fg_bits: u8,
    container_bits: (Option<u32>, Option<u32>),
    inline_css: String,
    rule_keys: SmallVec<[MatchedRuleKey; 16]>,
    pseudo_keys: PseudoKeySlice,
    computed: Rc<ComputedNodeStyle>,
    pseudos: [Option<Rc<ComputedNodeStyle>>; 5],
    rules_inline_hash: u64,
    vp_mask: u8,
    uses_var: bool,
    defines_custom_prop: bool,
}

/// Bounded per-pass style & inline-parse cache preventing redundant cascade & `var()`/`color-mix()` work.
#[derive(Default)]
pub(crate) struct StyleSharingCache {
    buckets: HashMap<u64, SmallVec<[SharedStyleEntry; 4]>>,
    total_entries: usize,
    inline_cache: HashMap<String, Rc<[RawDeclaration]>>,
}

pub(crate) struct ResolvedElementBundle {
    pub(crate) style: Rc<ComputedNodeStyle>,
    pub(crate) pseudos: [Option<Rc<ComputedNodeStyle>>; 5],
    pub(crate) rules_inline_hash: u64,
    pub(crate) vp_mask: u8,
    pub(crate) uses_var: bool,
    pub(crate) defines_custom_prop: bool,
}

struct ShareLookupKey<'a> {
    tag: AtomId,
    parent_ptr: usize,
    parent_fg_bits: u8,
    container_bits: (Option<u32>, Option<u32>),
    inline_css: &'a str,
    rule_keys: &'a [MatchedRuleKey],
    pseudo_keys: &'a [(u8, SmallVec<[MatchedRuleKey; 16]>)],
}

impl ShareLookupKey<'_> {
    fn hash_u64(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.tag.0.hash(&mut h);
        self.parent_ptr.hash(&mut h);
        self.parent_fg_bits.hash(&mut h);
        self.container_bits.hash(&mut h);
        self.inline_css.hash(&mut h);
        self.rule_keys.hash(&mut h);
        self.pseudo_keys.hash(&mut h);
        h.finish()
    }

    fn matches_entry(&self, entry: &SharedStyleEntry) -> bool {
        entry.tag == self.tag
            && entry.parent_ptr == self.parent_ptr
            && entry.parent_fg_bits == self.parent_fg_bits
            && entry.container_bits == self.container_bits
            && entry.inline_css == self.inline_css
            && entry.rule_keys.as_slice() == self.rule_keys
            && entry.pseudo_keys.as_slice() == self.pseudo_keys
    }
}

struct PseudoDeclsItem<'a> {
    kind: PseudoElementKind,
    decls: SmallVec<[MatchedDecl<'a>; 16]>,
}

fn decls_use_attr(decls: &[MatchedDecl<'_>]) -> bool {
    decls.iter().any(|d| d.value.contains("attr("))
}

fn decls_use_var(decls: &[MatchedDecl<'_>]) -> bool {
    decls
        .iter()
        .any(|d| d.name == "all" || crate::custom_props::contains_var_ascii(d.value))
}

fn decls_define_custom_prop(decls: &[MatchedDecl<'_>]) -> bool {
    decls.iter().any(|d| d.name.starts_with("--"))
}

fn collect_pseudo_rule_decls<'a>(
    env: &CascadeEnv<'a>,
    atoms: &mut AtomPool,
    node_idx: u32,
) -> (Vec<PseudoDeclsItem<'a>>, PseudoKeySlice, bool) {
    let mut items = Vec::new();
    let mut keys_only = PseudoKeySlice::new();
    let mut any_attr = false;
    for kind in PSEUDO_KINDS {
        if !env.rules.has_effective_pseudo_rules(kind) {
            continue;
        }
        let (keys, decls) = collect_effective_decls(env, atoms, node_idx, Some(kind), &[]);
        if keys.is_empty() {
            continue;
        }
        any_attr |= decls_use_attr(&decls);
        keys_only.push((pseudo_idx(kind) as u8, keys));
        items.push(PseudoDeclsItem { kind, decls });
    }
    (items, keys_only, any_attr)
}

fn build_pseudos_from_items(
    env: &CascadeEnv<'_>,
    atoms: &mut AtomPool,
    node_idx: u32,
    host_style: &ComputedNodeStyle,
    items: &[PseudoDeclsItem<'_>],
) -> [Option<Rc<ComputedNodeStyle>>; 5] {
    let mut out = [None, None, None, None, None];
    for item in items {
        if let Some(st) =
            finish_pseudo_style_from_decls(env, atoms, node_idx, item.kind, host_style, &item.decls)
        {
            out[pseudo_idx(item.kind)] = Some(Rc::new(st));
        }
    }
    out
}

impl StyleSharingCache {
    pub(crate) fn parse_inline_cached(&mut self, css: &str) -> Rc<[RawDeclaration]> {
        if let Some(cached) = self.inline_cache.get(css) {
            return Rc::clone(cached);
        }
        let parsed: Rc<[RawDeclaration]> = Rc::from(parse_inline_declarations(css));
        if self.inline_cache.len() < 1024 {
            self.inline_cache.insert(css.to_owned(), Rc::clone(&parsed));
        }
        parsed
    }

    pub(crate) fn compute_or_share_element(
        &mut self,
        env: &CascadeEnv<'_>,
        atoms: &mut AtomPool,
        (node_idx, ancestor_hints): (u32, AncestorCascadeHints),
        parent_style: Option<&Rc<ComputedNodeStyle>>,
        inline_parsed: &[RawDeclaration],
    ) -> ResolvedElementBundle {
        let slot = &env.dom.slots[node_idx as usize];
        let parent_ref = parent_style.map(Rc::as_ref);
        let (rule_keys, decls) = collect_effective_decls(env, atoms, node_idx, None, inline_parsed);
        let (pseudo_items, pseudo_keys, pseudo_attr) =
            collect_pseudo_rule_decls(env, atoms, node_idx);

        let can_share = !decls_use_attr(&decls) && !pseudo_attr;
        let parent_ptr = parent_style.map_or(0, |p| Rc::as_ptr(p) as usize);
        let parent_flex_or_grid = ancestor_hints.flex_or_grid;
        let parent_fg_bits = u8::from(parent_flex_or_grid);
        let cdims = ancestor_hints.container_dims;
        let container_bits = (cdims.0.map(f32::to_bits), cdims.1.map(f32::to_bits));

        let inline_css = env.dom.slot_inline_css(node_idx);
        let lookup = ShareLookupKey {
            tag: slot.tag,
            parent_ptr,
            parent_fg_bits,
            container_bits,
            inline_css,
            rule_keys: &rule_keys,
            pseudo_keys: &pseudo_keys,
        };
        let hash = lookup.hash_u64();
        if can_share {
            if let Some(hit) = self.lookup_shared(hash, &lookup) {
                return hit;
            }
        }

        let uses_var =
            decls_use_var(&decls) || pseudo_items.iter().any(|it| decls_use_var(&it.decls));
        let defines_custom_prop = decls_define_custom_prop(&decls)
            || pseudo_items
                .iter()
                .any(|it| decls_define_custom_prop(&it.decls));

        reset_vp_unit_mask();
        let target = CascadeTarget::with_ancestors(node_idx, cdims, parent_flex_or_grid);
        let mut base = build_computed_style(env, atoms, target, parent_ref, &decls);
        let pseudos = build_pseudos_from_items(env, atoms, node_idx, &base, &pseudo_items);
        let vp_mask = take_vp_unit_mask();
        super::sync_pseudo_paint_fields(&pseudos, &mut base);
        let computed = Rc::new(base);
        let rules_inline_hash = super::damage::compute_rules_inline_hash(
            rule_keys.iter().map(|&(id, _)| id),
            inline_css,
        );

        if can_share && self.total_entries < MAX_SHARING_ENTRIES {
            let entry = SharedStyleEntry {
                tag: slot.tag,
                parent_ptr,
                parent_fg_bits,
                container_bits,
                inline_css: inline_css.to_owned(),
                rule_keys,
                pseudo_keys,
                computed: Rc::clone(&computed),
                pseudos: pseudos.clone(),
                rules_inline_hash,
                vp_mask,
                uses_var,
                defines_custom_prop,
            };
            self.buckets.entry(hash).or_default().push(entry);
            self.total_entries += 1;
        }
        ResolvedElementBundle {
            style: computed,
            pseudos,
            rules_inline_hash,
            vp_mask,
            uses_var,
            defines_custom_prop,
        }
    }

    fn lookup_shared(
        &self,
        hash: u64,
        lookup: &ShareLookupKey<'_>,
    ) -> Option<ResolvedElementBundle> {
        let hit = self
            .buckets
            .get(&hash)?
            .iter()
            .find(|e| lookup.matches_entry(e))?;
        Some(ResolvedElementBundle {
            style: Rc::clone(&hit.computed),
            pseudos: hit.pseudos.clone(),
            rules_inline_hash: hit.rules_inline_hash,
            vp_mask: hit.vp_mask,
            uses_var: hit.uses_var,
            defines_custom_prop: hit.defines_custom_prop,
        })
    }
}
