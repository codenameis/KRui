//! Public [`CssEngine`] facade uniting DOM arena, stylesheets, cascade, incremental restyle,
//! font/keyframe compilation, diagnostics, and optional Taffy 0.15 layout execution.

mod font_face;
mod mutations;
mod queries;
mod sync;

use crate::atoms::AtomPool;
use crate::dom::DomArena;
use crate::restyle::RestyleStore;
use crate::rule_index::{RuleIndex, SheetEntry};
use crate::sheet_parse::parse_stylesheet;
use crate::{
    CssDiagnostic, CssDomMutation, CssNodeId, DeviceConfig, StyleSheetHandle, StyleSheetOrigin,
};
use std::cell::RefCell;

const UA_SHARED_CSS: &str = include_str!("../ua/ua_shared.css");
const UA_UNSTYLED_CSS: &str = include_str!("../ua/unstyled.css");
const MAX_ENGINE_DIAGNOSTICS: usize = 256;

/// Pure-Rust CSS engine owning mirrored DOM state, cascading stylesheets, and computed styles.
pub struct CssEngine {
    config: DeviceConfig,
    atoms: AtomPool,
    dom: DomArena,
    rules: RuleIndex,
    pub(crate) restyle: RestyleStore,
    pending_viewport_restyle: bool,
    next_sheet_id: u64,
    diagnostics: RefCell<Vec<CssDiagnostic>>,
}

impl CssEngine {
    /// Initializes a new CSS engine loaded with KRui's built-in UA stylesheets.
    #[must_use]
    pub fn new(config: DeviceConfig) -> Self {
        let mut engine = Self {
            config,
            atoms: AtomPool::new(),
            dom: DomArena::new(),
            rules: RuleIndex::default(),
            restyle: RestyleStore::default(),
            pending_viewport_restyle: false,
            next_sheet_id: 1,
            diagnostics: RefCell::new(Vec::new()),
        };
        engine.register_ua_sheet(UA_SHARED_CSS, false);
        engine.register_ua_sheet(UA_UNSTYLED_CSS, true);
        engine
            .rules
            .rebuild(&engine.atoms, engine.config.unstyled, engine.config);
        engine
    }

    fn register_ua_sheet(&mut self, css: &str, is_unstyled_ua: bool) {
        let parsed = parse_stylesheet(css, StyleSheetOrigin::UserAgent, &mut self.atoms);
        let handle = StyleSheetHandle(self.next_sheet_id);
        self.next_sheet_id = self.next_sheet_id.saturating_add(1);
        self.rules.sheets.push(SheetEntry {
            handle,
            origin: StyleSheetOrigin::UserAgent,
            is_unstyled_ua,
            parsed,
        });
    }

    pub fn alloc_element(&mut self, local_name: &str) -> CssNodeId {
        let id = self.dom.alloc_element(&mut self.atoms, local_name);
        self.restyle.ensure_capacity(self.dom.slots.len());
        id
    }

    pub fn alloc_text(&mut self, non_empty: bool) -> CssNodeId {
        let id = self.dom.alloc_text(non_empty);
        self.restyle.ensure_capacity(self.dom.slots.len());
        id
    }

    #[must_use]
    pub fn active_slot_count(&self) -> usize {
        self.dom.active_slot_count()
    }

    pub fn set_root_element(&mut self, root: CssNodeId) {
        self.dom.set_root_element(root);
        self.restyle.all_dirty = true;
    }

    /// Updates inline CSS on `node` and returns `true` only when the string changed and marked restyle dirty.
    pub fn set_inline_style_if_changed(&mut self, node: CssNodeId, css: String) -> bool {
        if let Some(idx) = self.dom.resolve_live(node)
            && self.dom.set_inline_css(idx, css)
        {
            let style_atom = self.atoms.wk.style;
            self.restyle.mark_mutation(
                &mut self.dom,
                &self.rules,
                idx,
                crate::restyle::MutationKind::InlineStyle,
            );
            let deps = &self.rules.selector_deps;
            if deps.watches_attr(style_atom) || deps.has_deps.arg_deps.matches_attr(style_atom) {
                self.restyle.mark_mutation(
                    &mut self.dom,
                    &self.rules,
                    idx,
                    crate::restyle::MutationKind::Attr {
                        changed: &[style_atom],
                    },
                );
            }
            return true;
        }
        false
    }

    pub fn apply_mutation(&mut self, mutation: CssDomMutation) {
        match mutation {
            CssDomMutation::AppendChild { .. }
            | CssDomMutation::InsertBefore { .. }
            | CssDomMutation::ReplaceChildren { .. }
            | CssDomMutation::DetachNode(_)
            | CssDomMutation::DisposeSubtree(_) => self.apply_tree_mutation(mutation),
            CssDomMutation::SetTag { .. }
            | CssDomMutation::SetClasses { .. }
            | CssDomMutation::SetId { .. }
            | CssDomMutation::SetAttributes { .. }
            | CssDomMutation::SetSingleAttribute { .. } => self.apply_attr_mutation(mutation),
            CssDomMutation::SetInlineStyle { .. }
            | CssDomMutation::SetState { .. }
            | CssDomMutation::SetTextNonEmpty { .. } => self.apply_state_mutation(mutation),
        }
    }

    fn push_diagnostics(&self, incoming: &[CssDiagnostic]) {
        if incoming.is_empty() {
            return;
        }
        let mut guard = self.diagnostics.borrow_mut();
        let remaining = MAX_ENGINE_DIAGNOSTICS.saturating_sub(guard.len());
        if remaining == 0 {
            return;
        }
        let take = incoming.len().min(remaining);
        guard.extend(incoming.iter().take(take).cloned());
    }

    pub fn add_stylesheet(&mut self, origin: StyleSheetOrigin, css: &str) -> StyleSheetHandle {
        let parsed = parse_stylesheet(css, origin, &mut self.atoms);
        self.push_diagnostics(&parsed.diagnostics);
        let handle = StyleSheetHandle(self.next_sheet_id);
        self.next_sheet_id = self.next_sheet_id.saturating_add(1);
        self.rules.sheets.push(SheetEntry {
            handle,
            origin,
            is_unstyled_ua: false,
            parsed,
        });
        self.rules
            .rebuild(&self.atoms, self.config.unstyled, self.config);
        self.restyle.invalidate_lowering_cache();
        self.restyle.all_dirty = true;
        handle
    }

    pub fn replace_stylesheet(&mut self, handle: StyleSheetHandle, css: &str) -> bool {
        let Some(pos) = self.rules.sheets.iter().position(|s| s.handle == handle) else {
            return false;
        };
        let origin = self.rules.sheets[pos].origin;
        let parsed = parse_stylesheet(css, origin, &mut self.atoms);
        self.push_diagnostics(&parsed.diagnostics);
        let root_vars_only = origin == StyleSheetOrigin::Author
            && !self.restyle.all_dirty
            && crate::restyle::fast_paths::is_root_custom_props_only_diff(
                &[&self.rules.sheets[pos].parsed],
                &[&parsed],
                self.atoms.lookup("html"),
            );
        self.rules.sheets[pos].parsed = parsed;
        self.finish_stylesheet_swap(root_vars_only);
        true
    }

    pub fn remove_stylesheet(&mut self, handle: StyleSheetHandle) -> bool {
        let Some(pos) = self.rules.sheets.iter().position(|s| s.handle == handle) else {
            return false;
        };
        self.rules.sheets.remove(pos);
        self.rules
            .rebuild(&self.atoms, self.config.unstyled, self.config);
        self.restyle.invalidate_lowering_cache();
        self.restyle.all_dirty = true;
        true
    }

    pub fn set_unstyled(&mut self, unstyled: bool) {
        if self.config.unstyled != unstyled {
            self.config.unstyled = unstyled;
            self.rules.rebuild(&self.atoms, unstyled, self.config);
            self.restyle.invalidate_lowering_cache();
            self.restyle.all_dirty = true;
        }
    }

    pub fn clear_author_stylesheets(&mut self) {
        self.rules
            .sheets
            .retain(|s| s.origin == StyleSheetOrigin::UserAgent);
        self.rules
            .rebuild(&self.atoms, self.config.unstyled, self.config);
        self.restyle.invalidate_lowering_cache();
        self.restyle.all_dirty = true;
    }

    /// Replaces all author stylesheets in a single `RuleIndex::rebuild()` pass.
    pub fn replace_author_stylesheets_batch(&mut self, sheets: &[&str]) -> Vec<StyleSheetHandle> {
        let mut parsed_list = Vec::with_capacity(sheets.len());
        let mut handles = Vec::with_capacity(sheets.len());
        for css in sheets {
            let parsed = parse_stylesheet(css, StyleSheetOrigin::Author, &mut self.atoms);
            self.push_diagnostics(&parsed.diagnostics);
            let handle = StyleSheetHandle(self.next_sheet_id);
            self.next_sheet_id = self.next_sheet_id.saturating_add(1);
            parsed_list.push(parsed);
            handles.push(handle);
        }
        let root_vars_only = !self.restyle.all_dirty && {
            let old_refs: Vec<_> = self
                .rules
                .sheets
                .iter()
                .filter(|s| s.origin == StyleSheetOrigin::Author)
                .map(|s| &s.parsed)
                .collect();
            let new_refs: Vec<_> = parsed_list.iter().collect();
            crate::restyle::fast_paths::is_root_custom_props_only_diff(
                &old_refs,
                &new_refs,
                self.atoms.lookup("html"),
            )
        };
        self.rules
            .sheets
            .retain(|s| s.origin == StyleSheetOrigin::UserAgent);
        for (handle, parsed) in handles.iter().copied().zip(parsed_list) {
            self.rules.sheets.push(SheetEntry {
                handle,
                origin: StyleSheetOrigin::Author,
                is_unstyled_ua: false,
                parsed,
            });
        }
        self.finish_stylesheet_swap(root_vars_only);
        handles
    }

    fn finish_stylesheet_swap(&mut self, root_vars_only: bool) {
        self.rules
            .rebuild(&self.atoms, self.config.unstyled, self.config);
        self.restyle.invalidate_lowering_cache();
        if root_vars_only && let Some(root_idx) = self.dom.root_element {
            self.restyle.mark_single(&mut self.dom, root_idx);
            return;
        }
        self.restyle.all_dirty = true;
    }
}

#[cfg(test)]
impl CssEngine {
    pub(crate) fn atom_str(&self, id: crate::atoms::AtomId) -> &str {
        self.atoms.as_str(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_diagnostics_are_capped_across_repeated_stylesheet_swaps() {
        let mut engine = CssEngine::new(DeviceConfig::default());
        let bad_css = ".a { unknown-prop-1: foo; unknown-prop-2: bar; }";
        let handle = engine.add_stylesheet(StyleSheetOrigin::Author, bad_css);
        for _ in 0..300 {
            assert!(engine.replace_stylesheet(handle, bad_css));
        }
        let diags = engine.take_diagnostics();
        assert!(
            diags.len() <= MAX_ENGINE_DIAGNOSTICS,
            "diagnostics must stay bounded, got {}",
            diags.len()
        );
        assert!(engine.take_diagnostics().is_empty());
    }
}
