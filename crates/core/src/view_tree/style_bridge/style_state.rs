//! Encapsulated Stylo CSS engine, DOM mapping, stylesheets, theme/motion preferences,
//! embedded font/SVG assets, viewport/DPR metrics, and `@keyframes` animation driver state.

mod prefs_and_assets;

use self::prefs_and_assets::{
    StyleAssetStore, StyleRuntimeDrivers, StyloSheetRegistry, ThemeMotionPrefs,
    ViewportContainerMetrics,
};
use super::content_visibility::ContentVisibilityTracker;
use super::keyframes_driver::KeyframeDriver;
use super::viewport_quarantine::AutoQuarantineState;
use crate::view_tree::NodeId;
use krui_css_engine::{
    CssDomMutation, CssEngine, CssNodeId, DeviceConfig, RestyleReport, StyleSheetHandle,
    StyleSheetOrigin,
};
use krui_style::Color;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(super) const DEFAULT_SCALE_FACTOR: f32 = 1.0;
pub(super) const DEFAULT_VIEWPORT_WIDTH_PX: f32 = 1024.0;
pub(super) const DEFAULT_VIEWPORT_HEIGHT_PX: f32 = 768.0;
pub(super) const MIN_SCALE_FACTOR: f32 = 1.0;
pub(super) const MAX_SCALE_FACTOR: f32 = 4.0;
pub(super) const SCALE_FACTOR_CHANGE_EPSILON: f32 = 0.005;
const TEXT_INTERNER_MAX_ENTRIES: usize = 4096;
const TEXT_INTERNER_MAX_BYTES: usize = 256;

#[derive(Clone, Copy, Debug)]
struct StyloDirtyFlags {
    style: bool,
    fonts_keyframes: bool,
}

/// Consolidated CSS, Stylo, theme, font/SVG asset, viewport, and keyframe state owned by `ViewTreeInner`.
pub(crate) struct StyleSyncState {
    stylo: CssEngine,
    stylo_doc_root: CssNodeId,
    stylo_body_root: CssNodeId,
    stylo_to_view: HashMap<CssNodeId, NodeId>,
    dirty: StyloDirtyFlags,
    sheets: StyloSheetRegistry,
    prefs: ThemeMotionPrefs,
    assets: StyleAssetStore,
    viewport: ViewportContainerMetrics,
    drivers: StyleRuntimeDrivers,
}

impl Default for StyleSyncState {
    fn default() -> Self {
        Self::new()
    }
}

impl StyleSyncState {
    pub(crate) fn new() -> Self {
        let mut stylo = CssEngine::new(DeviceConfig {
            unstyled: true,
            ..DeviceConfig::default()
        });
        let stylo_doc_root = stylo.alloc_element("html");
        let stylo_body_root = stylo.alloc_element("body");
        stylo.set_root_element(stylo_doc_root);
        stylo.apply_mutation(CssDomMutation::AppendChild {
            parent: stylo_doc_root,
            child: stylo_body_root,
        });
        Self {
            stylo,
            stylo_doc_root,
            stylo_body_root,
            stylo_to_view: HashMap::new(),
            dirty: StyloDirtyFlags {
                style: true,
                fonts_keyframes: true,
            },
            sheets: StyloSheetRegistry::default(),
            prefs: ThemeMotionPrefs::default(),
            assets: StyleAssetStore::default(),
            viewport: ViewportContainerMetrics::default(),
            drivers: StyleRuntimeDrivers::default(),
        }
    }

    pub(crate) fn reset_for_tree_replace(&mut self, to_dispose: &[CssNodeId]) {
        for &sid in to_dispose {
            self.stylo
                .apply_mutation(CssDomMutation::DisposeSubtree(sid));
        }
        self.stylo_to_view.clear();
        self.compact_after_unmount();
        self.sheets.propagated_canvas_node = None;
        self.viewport.container_type_changed = false;
        self.viewport.ime_padded_scroll_node = None;
        self.viewport.size_container_nodes.clear();
        self.drivers.keyframes.clear_all();
        self.drivers.content_visibility.clear();
        self.drivers.auto_quarantine.clear();
        self.assets.text_interner.clear();
        self.assets.image_dedup.clear();
        self.clear_svg_cache();
        self.assets.media_diagnostics.clear();
        self.sheets.doc_sheet_hash = None;
        self.dirty.style = true;
        self.dirty.fonts_keyframes = true;
    }

    pub(crate) fn dispose_node_stylo(
        &mut self,
        id: NodeId,
        stylo_node: Option<CssNodeId>,
        text_stylo_node: Option<CssNodeId>,
    ) {
        if self.sheets.propagated_canvas_node == Some(id) {
            self.sheets.propagated_canvas_node = None;
        }
        self.drivers.keyframes.purge_node(id);
        self.drivers.content_visibility.remove_node(id);
        self.drivers.auto_quarantine.remove_node(id);
        self.viewport.size_container_nodes.remove(&id);
        self.dispose_stylo_subtrees(stylo_node, text_stylo_node);
    }

    pub(crate) fn dispose_stylo_subtrees(
        &mut self,
        stylo_node: Option<CssNodeId>,
        text_stylo_node: Option<CssNodeId>,
    ) {
        if let Some(ts) = text_stylo_node {
            self.stylo_to_view.remove(&ts);
            self.stylo
                .apply_mutation(CssDomMutation::DisposeSubtree(ts));
        }
        if let Some(sn) = stylo_node {
            self.stylo_to_view.remove(&sn);
            self.stylo
                .apply_mutation(CssDomMutation::DisposeSubtree(sn));
        }
    }

    pub(crate) fn replace_synthetic_text_stylo(
        &mut self,
        prev_sid: Option<CssNodeId>,
        node_id: NodeId,
        non_empty: bool,
    ) -> CssNodeId {
        if let Some(prev) = prev_sid {
            self.stylo_to_view.remove(&prev);
            self.stylo
                .apply_mutation(CssDomMutation::DisposeSubtree(prev));
        }
        let text_sid = self.stylo.alloc_text(non_empty);
        self.stylo_to_view.insert(text_sid, node_id);
        self.dirty.style = true;
        text_sid
    }

    #[inline]
    pub(crate) fn stylo(&self) -> &CssEngine {
        &self.stylo
    }

    #[inline]
    pub(super) fn stylo_mut(&mut self) -> &mut CssEngine {
        &mut self.stylo
    }

    #[inline]
    pub(crate) fn reset_perf_counters(&mut self) {
        self.stylo.reset_perf_counters();
    }

    pub(crate) fn set_lowering_cache_limit(&mut self, max_entries: usize) {
        self.stylo.set_lowering_cache_limit(max_entries);
    }

    pub(crate) fn compact_after_unmount(&mut self) {
        self.stylo.compact_after_unmount();
        self.assets.image_dedup.prune_dead();
        if self.stylo_to_view.capacity() > 256
            && self.stylo_to_view.len() * 4 < self.stylo_to_view.capacity()
        {
            self.stylo_to_view
                .shrink_to((self.stylo_to_view.len() * 2).max(64));
        }
        if self.viewport.size_container_nodes.capacity() > 256
            && self.viewport.size_container_nodes.len() * 4
                < self.viewport.size_container_nodes.capacity()
        {
            self.viewport
                .size_container_nodes
                .shrink_to((self.viewport.size_container_nodes.len() * 2).max(64));
        }
    }

    pub(crate) fn prune_dead_caches_after_unmount(&mut self) {
        self.stylo.compact_after_unmount();
        self.assets.image_dedup.prune_dead();
    }

    pub(crate) fn intern_text(&mut self, text: &str) -> Arc<str> {
        if text.is_empty() {
            return Arc::default();
        }
        if let Some(existing) = self.assets.text_interner.get(text) {
            return Arc::clone(existing);
        }
        let arc: Arc<str> = Arc::from(text);
        if text.len() <= TEXT_INTERNER_MAX_BYTES
            && self.assets.text_interner.len() < TEXT_INTERNER_MAX_ENTRIES
        {
            self.assets.text_interner.insert(Arc::clone(&arc));
        }
        arc
    }

    #[inline]
    pub(crate) fn stylo_body_root(&self) -> CssNodeId {
        self.stylo_body_root
    }

    #[inline]
    pub(crate) fn view_for_stylo(&self, sid: CssNodeId) -> Option<NodeId> {
        self.stylo_to_view.get(&sid).copied()
    }

    #[inline]
    pub(crate) fn register_stylo_node(&mut self, sid: CssNodeId, vid: NodeId) {
        self.stylo_to_view.insert(sid, vid);
    }

    #[inline]
    pub(crate) fn is_stylo_dirty(&self) -> bool {
        self.dirty.style
    }

    pub(crate) fn sync_size_container_tracking(&mut self, id: NodeId, is_size_container: bool) {
        let changed = if is_size_container {
            self.viewport.size_container_nodes.insert(id)
        } else {
            self.viewport.size_container_nodes.remove(&id)
        };
        if changed {
            self.viewport.container_type_changed = true;
        }
    }

    #[inline]
    pub(crate) fn size_container_nodes(&self) -> &HashSet<NodeId> {
        &self.viewport.size_container_nodes
    }

    #[inline]
    pub(crate) fn has_tracked_size_containers(&self) -> bool {
        !self.viewport.size_container_nodes.is_empty()
    }

    #[inline]
    pub(crate) fn take_container_type_changed(&mut self) -> bool {
        std::mem::replace(&mut self.viewport.container_type_changed, false)
    }

    #[inline]
    pub(crate) fn mark_stylo_dirty(&mut self) {
        self.dirty.style = true;
    }

    #[inline]
    pub(crate) fn needs_restyle(&self) -> bool {
        self.dirty.style || self.dirty.fonts_keyframes
    }

    pub(crate) fn take_restyle_report(&mut self) -> (bool, RestyleReport) {
        let sync_kf_fonts = self.dirty.fonts_keyframes;
        let report = self.stylo.restyle();
        self.dirty.style = false;
        self.dirty.fonts_keyframes = false;
        (sync_kf_fonts, report)
    }

    pub(crate) fn set_root_attribute(&mut self, name: &str, value: Option<&str>) {
        self.stylo
            .apply_mutation(CssDomMutation::SetSingleAttribute {
                node: self.stylo_doc_root,
                name: name.to_string(),
                value: value.map(str::to_string),
            });
        self.dirty.style = true;
    }

    pub(crate) fn add_author_stylesheet(&mut self, css: &str) -> StyleSheetHandle {
        let handle = self.stylo.add_stylesheet(StyleSheetOrigin::Author, css);
        self.sheets.doc_sheet_hash = None;
        self.dirty.style = true;
        self.dirty.fonts_keyframes = true;
        self.drivers.auto_quarantine.mark_needs_rescan();
        handle
    }

    pub(crate) fn register_scoped_stylesheet(
        &mut self,
        scope_key: &'static str,
        css: &str,
    ) -> bool {
        if !self.sheets.registered_scopes.insert(scope_key) {
            return false;
        }
        let _ = self.add_author_stylesheet(css);
        true
    }

    pub(crate) fn has_scoped_stylesheet(&self, scope_key: &str) -> bool {
        self.sheets.registered_scopes.contains(scope_key)
    }

    pub(crate) fn set_managed_stylesheet(
        &mut self,
        slot_key: &'static str,
        css: &str,
        next_hash: u64,
    ) -> bool {
        if let Some(&(handle, prev_hash)) = self.sheets.managed_sheets.get(slot_key) {
            if prev_hash == next_hash {
                return false;
            }
            if self.stylo.replace_stylesheet(handle, css) {
                self.sheets
                    .managed_sheets
                    .insert(slot_key, (handle, next_hash));
                self.sheets.doc_sheet_hash = None;
                self.dirty.style = true;
                self.dirty.fonts_keyframes = true;
                self.drivers.auto_quarantine.mark_needs_rescan();
                return true;
            }
        }
        let handle = self.add_author_stylesheet(css);
        self.sheets
            .managed_sheets
            .insert(slot_key, (handle, next_hash));
        true
    }

    pub(crate) fn remove_managed_stylesheet(&mut self, slot_key: &'static str) -> bool {
        let Some((handle, _)) = self.sheets.managed_sheets.remove(slot_key) else {
            return false;
        };
        let removed = self.stylo.remove_stylesheet(handle);
        if removed {
            self.stylo.compact_after_unmount();
        }
        self.sheets.doc_sheet_hash = None;
        self.dirty.style = true;
        self.dirty.fonts_keyframes = true;
        self.drivers.auto_quarantine.mark_needs_rescan();
        removed
    }

    pub(crate) fn has_managed_stylesheet(&self, slot_key: &str) -> bool {
        self.sheets.managed_sheets.contains_key(slot_key)
    }

    pub(crate) fn active_managed_stylesheet_keys(&self) -> Vec<&'static str> {
        let mut keys: Vec<&'static str> = self.sheets.managed_sheets.keys().copied().collect();
        keys.sort_unstable();
        keys
    }

    pub(crate) fn set_document_stylesheets(
        &mut self,
        sheets: &[&str],
        next_hash: u64,
        prelude: &str,
    ) -> bool {
        if self.sheets.doc_sheet_hash == Some(next_hash) {
            return false;
        }
        self.replace_author_stylesheets(sheets, next_hash, prelude);
        true
    }

    pub(crate) fn replace_author_stylesheets(
        &mut self,
        sheets: &[&str],
        next_hash: u64,
        prelude: &str,
    ) {
        let mut all_sheets = Vec::with_capacity(sheets.len() + 1);
        if !sheets.is_empty() {
            all_sheets.push(prelude);
        }
        all_sheets.extend_from_slice(sheets);
        self.sheets.doc_sheet_handles = self.stylo.replace_author_stylesheets_batch(&all_sheets);
        self.sheets.doc_sheet_hash = Some(next_hash);
        self.sheets.registered_scopes.clear();
        self.sheets.managed_sheets.clear();
        self.dirty.style = true;
        self.dirty.fonts_keyframes = true;
        self.drivers.auto_quarantine.mark_needs_rescan();
    }

    pub(crate) fn set_unstyled(&mut self, unstyled: bool) {
        self.stylo.set_unstyled(unstyled);
        self.dirty.style = true;
        self.dirty.fonts_keyframes = true;
    }

    #[inline]
    pub(crate) fn propagated_canvas_node(&self) -> Option<NodeId> {
        self.sheets.propagated_canvas_node
    }

    #[inline]
    pub(crate) fn set_propagated_canvas_node(&mut self, node: Option<NodeId>) {
        self.sheets.propagated_canvas_node = node;
    }

    pub(crate) fn resolve_canvas_clear_color(&self) -> (Color, Option<NodeId>) {
        let (color, sid_opt) = self
            .stylo
            .resolve_canvas_background(self.stylo_doc_root, self.stylo_body_root);
        let prop_node = sid_opt.and_then(|sid| self.stylo_to_view.get(&sid).copied());
        (color, prop_node)
    }

    #[inline]
    pub(crate) fn keyframes(&self) -> &KeyframeDriver {
        &self.drivers.keyframes
    }

    #[inline]
    pub(super) fn keyframes_mut(&mut self) -> &mut KeyframeDriver {
        &mut self.drivers.keyframes
    }

    #[inline]
    pub(crate) fn has_keyframe_node(&self, id: NodeId) -> bool {
        self.drivers.keyframes.has_node(id)
    }

    #[inline]
    pub(crate) fn has_tier2_keyframe_node(&self, id: NodeId) -> bool {
        self.drivers.keyframes.has_tier2_layout_node(id)
    }

    pub(crate) fn sync_keyframe_definitions_from_stylo(&mut self) {
        let kf_defs = self.stylo.keyframes_defs();
        self.drivers.keyframes.replace_definitions(kf_defs);
    }

    #[inline]
    pub(crate) fn has_content_visibility_auto(&self) -> bool {
        self.drivers.content_visibility.has_auto()
    }

    #[inline]
    pub(super) fn content_visibility(&self) -> &ContentVisibilityTracker {
        &self.drivers.content_visibility
    }

    #[inline]
    pub(super) fn content_visibility_mut(&mut self) -> &mut ContentVisibilityTracker {
        &mut self.drivers.content_visibility
    }

    #[inline]
    pub(crate) fn auto_quarantine(&self) -> &AutoQuarantineState {
        &self.drivers.auto_quarantine
    }

    #[inline]
    pub(crate) fn auto_quarantine_mut(&mut self) -> &mut AutoQuarantineState {
        &mut self.drivers.auto_quarantine
    }

    #[inline]
    pub(crate) fn image_dedup(&self) -> &super::image_dedup::DecodedImageCache {
        &self.assets.image_dedup
    }

    #[inline]
    pub(crate) fn image_dedup_mut(&mut self) -> &mut super::image_dedup::DecodedImageCache {
        &mut self.assets.image_dedup
    }

    pub(crate) fn trim_idle_caches(&mut self) {
        self.compact_after_unmount();
        self.assets.text_interner.clear();
        self.assets.text_interner.shrink_to_fit();
        if self.assets.svg_src_cache.len() > 64 {
            self.clear_svg_cache();
            self.assets.svg_src_cache.shrink_to_fit();
            self.assets.svg_src_order.shrink_to_fit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_finite_and_non_positive_scale_and_viewport() {
        let mut st = StyleSyncState::new();
        assert!(st.set_scale_factor(2.0));
        assert!(st.sync_viewport(1280.0, 720.0));
        assert_eq!(st.scale_factor(), 2.0);
        assert_eq!(st.last_viewport(), (1280.0, 720.0));

        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.5] {
            assert!(!st.set_scale_factor(bad));
            assert_eq!(st.scale_factor(), 2.0);

            assert!(!st.sync_viewport(bad, 720.0));
            assert!(!st.sync_viewport(1280.0, bad));
            assert_eq!(st.last_viewport(), (1280.0, 720.0));

            st.set_last_viewport((bad, 720.0));
            st.set_last_viewport((1280.0, bad));
            assert_eq!(st.last_viewport(), (1280.0, 720.0));
        }
    }

    #[test]
    fn clamps_scale_factor_to_min_and_max_bounds() {
        let mut st = StyleSyncState::new();
        assert!(st.set_scale_factor(6.0));
        assert_eq!(st.scale_factor(), MAX_SCALE_FACTOR);
        assert!(st.set_scale_factor(0.5));
        assert_eq!(st.scale_factor(), MIN_SCALE_FACTOR);
    }

    #[test]
    fn trim_idle_caches_clears_both_svg_src_cache_and_order() {
        let mut st = StyleSyncState::new();
        let tpl = krui_ui_types::SvgVectorTemplate {
            view_box: [0.0, 0.0, 1.0, 1.0],
            intrinsic_size: (1.0, 1.0),
            ops: std::sync::Arc::from([]),
        };
        for i in 0..80_usize {
            st.cache_svg(format!("icon_{i}.svg"), tpl.clone());
        }
        assert_eq!(st.assets.svg_src_cache.len(), 80);
        assert_eq!(st.assets.svg_src_order.len(), 80);
        st.trim_idle_caches();
        assert!(st.assets.svg_src_cache.is_empty());
        assert!(st.assets.svg_src_order.is_empty());
        st.cache_svg("reloaded.svg".to_string(), tpl);
        assert!(st.cached_svg("reloaded.svg").is_some());
    }
}
