//! Public [`CssEngine`] facade uniting DOM arena, stylesheets, cascade, incremental restyle,
//! font/keyframe compilation, diagnostics, and optional Taffy 0.15 layout execution.

mod font_face;
mod mutations;
mod queries;

use crate::atoms::AtomPool;
#[cfg(feature = "taffy")]
use crate::computed_style::ComputedNodeStyle;
use crate::dom::DomArena;
use crate::prop_paint::keyframes::{compile_keyframes_def, KeyframeCompileCtx};
use crate::restyle::RestyleStore;
use crate::rule_index::{RawFontFaceRule, RuleIndex, SheetEntry};
use crate::sheet_parse::parse_stylesheet;
use crate::{
    BoxMeta, CssDiagnostic, CssDomMutation, CssNodeId, CssPerfCounters, DeviceConfig, PointerKind,
    RestyleReport, StyleSheetHandle, StyleSheetOrigin,
};
use krui_style::{
    ColorScheme, CompiledStyle, FontFaceRule, InheritedTextProps, KeyframesDef, LayoutStyle,
    PaintStyle, TextStyle,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const UA_SHARED_CSS: &str = include_str!("../ua/ua_shared.css");
const UA_UNSTYLED_CSS: &str = include_str!("../ua/unstyled.css");

/// Pure-Rust CSS engine owning mirrored DOM state, cascading stylesheets, and computed styles.
pub struct CssEngine {
    config: DeviceConfig,
    atoms: AtomPool,
    dom: DomArena,
    rules: RuleIndex,
    restyle: RestyleStore,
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
        engine.rules.rebuild(&engine.atoms, engine.config.unstyled);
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

    pub fn add_stylesheet(&mut self, origin: StyleSheetOrigin, css: &str) -> StyleSheetHandle {
        let parsed = parse_stylesheet(css, origin, &mut self.atoms);
        if !parsed.diagnostics.is_empty() {
            self.diagnostics
                .borrow_mut()
                .extend(parsed.diagnostics.iter().cloned());
        }
        let handle = StyleSheetHandle(self.next_sheet_id);
        self.next_sheet_id = self.next_sheet_id.saturating_add(1);
        self.rules.sheets.push(SheetEntry {
            handle,
            origin,
            is_unstyled_ua: false,
            parsed,
        });
        self.rules.rebuild(&self.atoms, self.config.unstyled);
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
        if !parsed.diagnostics.is_empty() {
            self.diagnostics
                .borrow_mut()
                .extend(parsed.diagnostics.iter().cloned());
        }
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
        self.rules.rebuild(&self.atoms, self.config.unstyled);
        self.restyle.invalidate_lowering_cache();
        self.restyle.all_dirty = true;
        true
    }

    pub fn set_unstyled(&mut self, unstyled: bool) {
        if self.config.unstyled != unstyled {
            self.config.unstyled = unstyled;
            self.rules.rebuild(&self.atoms, unstyled);
            self.restyle.invalidate_lowering_cache();
            self.restyle.all_dirty = true;
        }
    }

    pub fn clear_author_stylesheets(&mut self) {
        self.rules
            .sheets
            .retain(|s| s.origin == StyleSheetOrigin::UserAgent);
        self.rules.rebuild(&self.atoms, self.config.unstyled);
        self.restyle.invalidate_lowering_cache();
        self.restyle.all_dirty = true;
    }

    /// Replaces all author stylesheets in a single `RuleIndex::rebuild()` pass.
    pub fn replace_author_stylesheets_batch(&mut self, sheets: &[&str]) -> Vec<StyleSheetHandle> {
        let mut parsed_list = Vec::with_capacity(sheets.len());
        let mut handles = Vec::with_capacity(sheets.len());
        for css in sheets {
            let parsed = parse_stylesheet(css, StyleSheetOrigin::Author, &mut self.atoms);
            if !parsed.diagnostics.is_empty() {
                self.diagnostics
                    .borrow_mut()
                    .extend(parsed.diagnostics.iter().cloned());
            }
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
        self.rules.rebuild(&self.atoms, self.config.unstyled);
        self.restyle.invalidate_lowering_cache();
        if root_vars_only {
            if let Some(root_idx) = self.dom.root_element {
                self.restyle.mark_single(&mut self.dom, root_idx);
                return;
            }
        }
        self.restyle.all_dirty = true;
    }

    pub fn set_viewport(&mut self, width: f32, height: f32, dpr: f32) -> bool {
        let w_changed = (self.config.viewport_width - width).abs() > f32::EPSILON;
        let h_changed = (self.config.viewport_height - height).abs() > f32::EPSILON;
        let dpr_changed = (self.config.dpr - dpr).abs() > f32::EPSILON;
        if !w_changed && !h_changed && !dpr_changed {
            return false;
        }
        let prev = self.config;
        self.config.viewport_width = width;
        self.config.viewport_height = height;
        self.config.dpr = dpr;
        let media_flipped = self.rules.media_deps.uses_viewport()
            && self
                .rules
                .any_media_flipped(self.config.unstyled, prev, self.config);
        if media_flipped {
            self.pending_viewport_restyle = true;
            self.restyle.all_dirty = true;
            return true;
        }
        if self.restyle.all_dirty {
            if self.rules.flags.uses_viewport_units() {
                self.pending_viewport_restyle = true;
                return true;
            }
            if !self.pending_viewport_restyle {
                self.restyle.record_skip();
            }
            return self.pending_viewport_restyle;
        }
        let need_w = w_changed && self.dom.vw_dep_count > 0;
        let need_h = h_changed && self.dom.vh_dep_count > 0;
        if !need_w && !need_h {
            if !self.pending_viewport_restyle {
                self.restyle.record_skip();
            }
            return self.pending_viewport_restyle;
        }
        let match_mask = if need_w && need_h {
            crate::dom::SLOT_USES_VW | crate::dom::SLOT_USES_VH
        } else if need_w {
            crate::dom::SLOT_USES_VW
        } else {
            crate::dom::SLOT_USES_VH
        };
        let mut marked = 0_usize;
        for idx in 0..self.dom.slots.len() {
            let slot = &self.dom.slots[idx];
            if slot.is_alive() && (slot.flags & match_mask) != 0 {
                self.restyle.mark_single(&mut self.dom, idx as u32);
                marked += 1;
            }
        }
        if marked > 0 {
            self.pending_viewport_restyle = true;
        } else if !self.pending_viewport_restyle {
            self.restyle.record_skip();
        }
        self.pending_viewport_restyle
    }

    /// Marks or clears viewport quarantine on a subtree without discarding existing `computed` styles.
    /// When un-quarantining (`quarantined == false`), returns `true` if deferred styles need restyle.
    pub fn set_subtree_quarantined(&mut self, node: CssNodeId, quarantined: bool) -> bool {
        let Some(idx) = self.dom.resolve_live(node) else {
            return false;
        };
        if quarantined {
            self.dom.slots[idx as usize].set_quarantined(true);
            return false;
        }
        self.dom.slots[idx as usize].set_quarantined(false);
        let slot = &mut self.dom.slots[idx as usize];
        let had_deferred = slot.is_deferred_style_dirty()
            || slot.is_dirty()
            || self
                .restyle
                .has_dirty_descendant
                .get(idx as usize)
                .copied()
                .unwrap_or(false)
            || self.restyle.all_dirty;
        slot.set_deferred_style_dirty(false);
        if had_deferred {
            self.restyle.mark_subtree(&mut self.dom, idx);
            true
        } else {
            false
        }
    }

    pub fn set_color_scheme(&mut self, color_scheme: ColorScheme) {
        if self.config.color_scheme != color_scheme {
            self.config.color_scheme = color_scheme;
            self.restyle.all_dirty = true;
        }
    }

    pub fn set_pointer(&mut self, pointer: PointerKind) {
        if self.config.pointer != pointer {
            self.config.pointer = pointer;
            if self.rules.media_deps.uses_pointer() {
                self.restyle.all_dirty = true;
            }
        }
    }

    pub fn restyle(&mut self) -> RestyleReport {
        self.pending_viewport_restyle = false;
        self.restyle
            .run_restyle(&mut self.dom, &mut self.atoms, &self.rules, self.config)
    }

    #[must_use]
    pub fn take_diagnostics(&self) -> Vec<CssDiagnostic> {
        std::mem::take(&mut *self.diagnostics.borrow_mut())
    }

    #[must_use]
    pub fn paint_style(&self, node: CssNodeId) -> Option<PaintStyle> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle
            .query_lowered(idx, self.rules.epoch)
            .map(|o| o.compiled.paint)
    }

    #[must_use]
    pub fn text_style(&self, node: CssNodeId) -> Option<(TextStyle, InheritedTextProps)> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle
            .query_lowered(idx, self.rules.epoch)
            .map(|o| (o.compiled.text, o.inherited_text))
    }

    #[must_use]
    pub fn box_meta(&self, node: CssNodeId) -> Option<BoxMeta> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle
            .query_lowered(idx, self.rules.epoch)
            .map(|o| o.box_meta)
    }

    #[must_use]
    pub fn layout_style(&self, node: CssNodeId) -> Option<LayoutStyle> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle
            .query_lowered(idx, self.rules.epoch)
            .map(|o| o.compiled.layout)
    }

    /// Queries paint, text, layout, and box metadata in a single live-node + lowering lookup.
    #[must_use]
    pub fn lowered_node_styles(
        &self,
        node: CssNodeId,
    ) -> Option<(
        PaintStyle,
        (TextStyle, InheritedTextProps),
        LayoutStyle,
        BoxMeta,
    )> {
        let idx = self.dom.resolve_live(node)?;
        let o = self.restyle.query_lowered(idx, self.rules.epoch)?;
        Some((
            o.compiled.paint,
            (o.compiled.text, o.inherited_text),
            o.compiled.layout,
            o.box_meta,
        ))
    }

    /// Queries a shared `Rc<CompiledStyle>` along with inherited typography and box metadata.
    #[must_use]
    pub fn lowered_compiled_style(
        &self,
        node: CssNodeId,
    ) -> Option<(Rc<CompiledStyle>, InheritedTextProps, BoxMeta)> {
        let idx = self.dom.resolve_live(node)?;
        let o = self.restyle.query_lowered(idx, self.rules.epoch)?;
        Some((Rc::clone(&o.compiled), o.inherited_text, o.box_meta))
    }

    /// Sets the maximum number of entries retained in the epoch-scoped lowering cache.
    pub fn set_lowering_cache_limit(&mut self, max_entries: usize) {
        self.restyle.set_lowering_cache_limit(max_entries);
    }

    /// Reclaims trailing dead DOM/restyle capacity after large subtree unmounts.
    pub fn compact_after_unmount(&mut self) {
        let active = self.dom.active_slot_count();
        let len = self.dom.slots.len();
        let cap = self.dom.slots.capacity();
        if (len > 256 && active * 4 < len) || (cap > 512 && active * 4 < cap) {
            let new_len = self.dom.compact_trailing_dead_slots();
            self.restyle.compact_to_len(new_len);
        }
    }

    /// Current allocated capacity of the internal CSS DOM arena.
    #[must_use]
    pub fn arena_capacity(&self) -> usize {
        self.dom.slots.capacity()
    }

    #[must_use]
    pub fn container_type_axes(&self, node: CssNodeId) -> (bool, bool) {
        let Some(idx) = self.dom.resolve_live(node) else {
            return (false, false);
        };
        let Some(comp) = self
            .restyle
            .computed
            .get(idx as usize)
            .and_then(|o| o.as_ref())
        else {
            return (false, false);
        };
        (comp.container.inline_size, comp.container.block_size)
    }

    #[cfg(feature = "taffy")]
    #[must_use]
    pub(crate) fn computed_style_borrowed(&self, node: CssNodeId) -> Option<&ComputedNodeStyle> {
        let idx = self.dom.resolve_live(node)?;
        if !self.dom.slots[idx as usize].is_element() {
            return None;
        }
        self.restyle.computed.get(idx as usize)?.as_deref()
    }

    #[must_use]
    pub fn keyframes_defs(&mut self) -> Vec<KeyframesDef> {
        let root_props = self
            .dom
            .root_element
            .and_then(|r| self.restyle.computed.get(r as usize))
            .and_then(|o| o.as_ref())
            .map_or(&self.restyle.empty_custom_props, |st| {
                &st.inherited.custom_props
            });
        let ctx = KeyframeCompileCtx {
            custom_props: root_props,
            color_scheme: self.config.color_scheme,
            root_font_size: self.restyle.cached_root_font_size,
            viewport_width: self.config.viewport_width,
            viewport_height: self.config.viewport_height,
        };
        self.rules
            .keyframes
            .iter()
            .map(|kf| compile_keyframes_def(kf, &mut self.atoms, &ctx))
            .collect()
    }

    #[must_use]
    pub fn font_face_rules(&self) -> Vec<FontFaceRule> {
        self.font_face_rules_with(|_| None)
    }

    #[must_use]
    pub fn font_face_rules_with<F>(&self, resolve_embedded: F) -> Vec<FontFaceRule>
    where
        F: Fn(&str) -> Option<Arc<[u8]>>,
    {
        self.rules
            .font_faces
            .iter()
            .filter_map(|raw| convert_font_face(raw, &resolve_embedded))
            .collect()
    }

    #[must_use]
    pub fn is_text_node(&self, node: CssNodeId) -> bool {
        self.dom
            .resolve_live(node)
            .is_some_and(|idx| !self.dom.slots[idx as usize].is_element())
    }

    #[must_use]
    pub fn perf_counters(&self) -> CssPerfCounters {
        self.restyle.counters.get()
    }

    pub fn reset_perf_counters(&mut self) {
        self.restyle.counters.set(CssPerfCounters::default());
    }

    #[cfg(feature = "taffy")]
    pub fn run_taffy_layout<H: crate::TaffyLayoutHost>(
        &self,
        host: &mut H,
        root: taffy::NodeId,
        available_space: taffy::Size<taffy::AvailableSpace>,
        use_rounding: bool,
    ) {
        crate::taffy_adapter::run_engine_taffy_layout(
            self,
            host,
            root,
            available_space,
            use_rounding,
        );
    }
}

fn convert_font_face(
    raw: &RawFontFaceRule,
    resolve_embedded: &dyn Fn(&str) -> Option<Arc<[u8]>>,
) -> Option<FontFaceRule> {
    font_face::convert_font_face(raw, resolve_embedded)
}
