//! Public [`CssEngine`] facade uniting DOM arena, stylesheets, cascade, incremental restyle,
//! font/keyframe compilation, diagnostics, and optional Taffy 0.15 layout execution.

mod font_face;
mod mutations;

use crate::atoms::AtomPool;
use crate::computed_style::pseudo_idx;
#[cfg(feature = "taffy")]
use crate::computed_style::ComputedNodeStyle;
use crate::dom::DomArena;
use crate::prop_paint::keyframes::{compile_keyframes_def, KeyframeCompileCtx};
use crate::restyle::RestyleStore;
use crate::rule_index::{RawFontFaceRule, RuleIndex, SheetEntry};
use crate::sheet_parse::parse_stylesheet;
use crate::{
    BoxMeta, CssDiagnostic, CssDomMutation, CssNodeId, CssPerfCounters, DeviceConfig, PointerKind,
    PseudoElementKind, RestyleReport, StyleSheetHandle, StyleSheetOrigin,
};
use krui_style::{
    Color, ColorScheme, FontFaceRule, InheritedTextProps, KeyframesDef, LayoutStyle, PaintStyle,
    TextStyle,
};
use std::cell::RefCell;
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
        self.rules.sheets[pos].parsed = parsed;
        self.rules.rebuild(&self.atoms, self.config.unstyled);
        self.restyle.invalidate_lowering_cache();
        self.restyle.all_dirty = true;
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

    pub fn set_viewport(&mut self, width: f32, height: f32, dpr: f32) -> bool {
        if (self.config.viewport_width - width).abs() <= f32::EPSILON
            && (self.config.viewport_height - height).abs() <= f32::EPSILON
            && (self.config.dpr - dpr).abs() <= f32::EPSILON
        {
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
        if !self.pending_viewport_restyle
            && !self.rules.flags.uses_viewport_units()
            && !media_flipped
        {
            self.restyle.record_skip();
            return false;
        }
        self.pending_viewport_restyle = true;
        self.restyle.all_dirty = true;
        true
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
            .map(|o| o.paint)
    }

    #[must_use]
    pub fn text_style(&self, node: CssNodeId) -> Option<(TextStyle, InheritedTextProps)> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle
            .query_lowered(idx, self.rules.epoch)
            .map(|o| o.text)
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
            .map(|o| o.layout)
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
    pub fn pseudo_paint_style(
        &self,
        node: CssNodeId,
        pseudo: PseudoElementKind,
    ) -> Option<PaintStyle> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle.pseudos.get(idx as usize)?[pseudo_idx(pseudo)]
            .as_ref()
            .map(|c| c.paint_style())
    }

    #[must_use]
    pub fn pseudo_layout_style(
        &self,
        node: CssNodeId,
        pseudo: PseudoElementKind,
    ) -> Option<LayoutStyle> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle.pseudos.get(idx as usize)?[pseudo_idx(pseudo)]
            .as_ref()
            .map(|c| c.layout_style())
    }

    #[must_use]
    pub fn pseudo_box_meta(&self, node: CssNodeId, pseudo: PseudoElementKind) -> Option<BoxMeta> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle.pseudos.get(idx as usize)?[pseudo_idx(pseudo)]
            .as_ref()
            .map(|c| c.box_meta())
    }

    #[must_use]
    pub fn pseudo_text_style(
        &self,
        node: CssNodeId,
        pseudo: PseudoElementKind,
    ) -> Option<(TextStyle, InheritedTextProps)> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle.pseudos.get(idx as usize)?[pseudo_idx(pseudo)]
            .as_ref()
            .map(|c| c.text_style())
    }

    #[must_use]
    pub fn pseudo_content(&self, node: CssNodeId, pseudo: PseudoElementKind) -> Option<String> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle.pseudos.get(idx as usize)?[pseudo_idx(pseudo)]
            .as_ref()
            .and_then(|c| c.content.clone())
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
    pub fn canvas_background(&self, root_node: CssNodeId) -> Color {
        if let Some(bg) = self.paint_style(root_node).map(|p| p.background_color) {
            if bg.a > 0 {
                return bg;
            }
        }
        let Some(root_idx) = self.dom.resolve_live(root_node) else {
            return Color::TRANSPARENT;
        };
        let mut child = self.dom.slots[root_idx as usize].first_child;
        while let Some(c_idx) = child {
            if self.dom.slots[c_idx as usize].tag == self.atoms.wk.body {
                if let Some(bg) = self.slot_opaque_bg(c_idx).map(|(c, _)| c) {
                    return bg;
                }
            }
            child = self.dom.slots[c_idx as usize].next_sibling;
        }
        Color::TRANSPARENT
    }

    fn slot_opaque_bg(&self, idx: u32) -> Option<(Color, CssNodeId)> {
        let id = self.dom.node_id_at(idx)?;
        let bg = self.paint_style(id).map(|p| p.background_color)?;
        (bg.a > 0).then_some((bg, id))
    }

    fn find_body_child_bg(&self, parent_idx: u32) -> Option<(Color, CssNodeId)> {
        let mut inner = self.dom.slots[parent_idx as usize].first_child;
        while let Some(ic) = inner {
            let islot = &self.dom.slots[ic as usize];
            if islot.is_alive() && islot.is_element() && islot.tag == self.atoms.wk.body {
                if let Some(hit) = self.slot_opaque_bg(ic) {
                    return Some(hit);
                }
            }
            inner = islot.next_sibling;
        }
        None
    }

    fn find_author_canvas_bg(&self, container_idx: u32) -> Option<(Color, CssNodeId)> {
        let mut child = self.dom.slots[container_idx as usize].first_child;
        while let Some(c_idx) = child {
            let slot = &self.dom.slots[c_idx as usize];
            if slot.is_alive() && slot.is_element() {
                if slot.tag == self.atoms.wk.html {
                    return self
                        .slot_opaque_bg(c_idx)
                        .or_else(|| self.find_body_child_bg(c_idx));
                }
                if slot.tag == self.atoms.wk.body {
                    return self.slot_opaque_bg(c_idx);
                }
            }
            child = slot.next_sibling;
        }
        None
    }

    /// Resolves CSS root canvas background across author `<html>`/`<body>` and fallback `doc_html`/`doc_body`.
    #[must_use]
    pub fn resolve_canvas_background(
        &self,
        doc_html: CssNodeId,
        doc_body: CssNodeId,
    ) -> (Color, Option<CssNodeId>) {
        if let Some(body_idx) = self.dom.resolve_live(doc_body) {
            if let Some((bg, id)) = self.find_author_canvas_bg(body_idx) {
                return (bg, Some(id));
            }
        }
        for candidate in [doc_html, doc_body] {
            if let Some(bg) = self.paint_style(candidate).map(|p| p.background_color) {
                if bg.a > 0 {
                    return (bg, Some(candidate));
                }
            }
        }
        (Color::WHITE, None)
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
