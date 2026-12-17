//! Encapsulated Stylo CSS engine, DOM mapping, stylesheets, theme/motion preferences,
//! embedded font/SVG assets, viewport/DPR metrics, and `@keyframes` animation driver state.

use super::content_visibility::ContentVisibilityTracker;
use super::insets::ViewportInsets;
use super::keyframes_driver::KeyframeDriver;
use super::viewport_quarantine::AutoQuarantineState;
use crate::media::SvgVectorTemplate;
use crate::view_tree::NodeId;
use krui_css_engine::{
    CssDomMutation, CssEngine, CssNodeId, DeviceConfig, RestyleReport, StyleSheetHandle,
    StyleSheetOrigin,
};
use krui_style::{
    Color, ColorScheme, ColorSchemePreference, FontFaceRule, ReducedMotionPreference,
};
use krui_ui_types::AssetLoader;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const DEFAULT_SCALE_FACTOR: f32 = 1.0;
const DEFAULT_VIEWPORT_WIDTH_PX: f32 = 1024.0;
const DEFAULT_VIEWPORT_HEIGHT_PX: f32 = 768.0;
const MIN_SCALE_FACTOR: f32 = 1.0;
const MAX_SCALE_FACTOR: f32 = 4.0;
const SCALE_FACTOR_CHANGE_EPSILON: f32 = 0.005;
const TEXT_INTERNER_MAX_ENTRIES: usize = 4096;
const TEXT_INTERNER_MAX_BYTES: usize = 256;

#[derive(Clone, Copy, Debug)]
struct StyloDirtyFlags {
    style: bool,
    fonts_keyframes: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct MotionFlags {
    os_reduced_motion: bool,
    animations_paused: bool,
}

/// Consolidated CSS, Stylo, theme, font/SVG asset, viewport, and keyframe state owned by `ViewTreeInner`.
pub(crate) struct StyleSyncState {
    stylo: CssEngine,
    stylo_doc_root: CssNodeId,
    stylo_body_root: CssNodeId,
    stylo_to_view: HashMap<CssNodeId, NodeId>,
    dirty: StyloDirtyFlags,
    doc_sheet_handles: Vec<StyleSheetHandle>,
    doc_sheet_hash: Option<u64>,
    propagated_canvas_node: Option<NodeId>,
    color_scheme_pref: ColorSchemePreference,
    system_color_scheme: ColorScheme,
    reduced_motion_pref: ReducedMotionPreference,
    motion: MotionFlags,
    embedded_fonts: HashMap<String, Arc<[u8]>>,
    asset_loader: Option<Arc<dyn AssetLoader>>,
    svg_src_cache: HashMap<String, SvgVectorTemplate>,
    scale_factor: f32,
    last_viewport: (f32, f32),
    viewport_insets: ViewportInsets,
    container_type_changed: bool,
    size_container_nodes: HashSet<NodeId>,
    keyframes: KeyframeDriver,
    content_visibility: ContentVisibilityTracker,
    auto_quarantine: AutoQuarantineState,
    text_interner: HashSet<Arc<str>>,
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
            doc_sheet_handles: Vec::new(),
            doc_sheet_hash: None,
            propagated_canvas_node: None,
            color_scheme_pref: ColorSchemePreference::System,
            system_color_scheme: ColorScheme::Light,
            reduced_motion_pref: ReducedMotionPreference::System,
            motion: MotionFlags::default(),
            embedded_fonts: HashMap::new(),
            asset_loader: None,
            svg_src_cache: HashMap::new(),
            scale_factor: DEFAULT_SCALE_FACTOR,
            last_viewport: (DEFAULT_VIEWPORT_WIDTH_PX, DEFAULT_VIEWPORT_HEIGHT_PX),
            viewport_insets: ViewportInsets::default(),
            container_type_changed: false,
            size_container_nodes: HashSet::new(),
            keyframes: KeyframeDriver::default(),
            content_visibility: ContentVisibilityTracker::default(),
            auto_quarantine: AutoQuarantineState::default(),
            text_interner: HashSet::new(),
        }
    }

    pub(crate) fn reset_for_tree_replace(&mut self, to_dispose: &[CssNodeId]) {
        for &sid in to_dispose {
            self.stylo
                .apply_mutation(CssDomMutation::DisposeSubtree(sid));
        }
        self.stylo_to_view.clear();
        self.compact_after_unmount();
        self.propagated_canvas_node = None;
        self.container_type_changed = false;
        self.size_container_nodes.clear();
        self.keyframes.clear_all();
        self.content_visibility.clear();
        self.auto_quarantine.clear();
        self.text_interner.clear();
        self.doc_sheet_hash = None;
        self.dirty.style = true;
        self.dirty.fonts_keyframes = true;
    }

    pub(crate) fn dispose_node_stylo(
        &mut self,
        id: NodeId,
        stylo_node: Option<CssNodeId>,
        text_stylo_node: Option<CssNodeId>,
    ) {
        if self.propagated_canvas_node == Some(id) {
            self.propagated_canvas_node = None;
        }
        self.keyframes.purge_node(id);
        self.content_visibility.remove_node(id);
        self.auto_quarantine.remove_node(id);
        self.size_container_nodes.remove(&id);
        self.dispose_stylo_subtrees(stylo_node, text_stylo_node);
    }

    pub(crate) fn dispose_stylo_subtrees(
        &mut self,
        stylo_node: Option<CssNodeId>,
        text_stylo_node: Option<CssNodeId>,
    ) {
        if let Some(ts) = text_stylo_node {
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
        if self.stylo_to_view.capacity() > 256
            && self.stylo_to_view.len() * 4 < self.stylo_to_view.capacity()
        {
            self.stylo_to_view
                .shrink_to((self.stylo_to_view.len() * 2).max(64));
        }
        if self.size_container_nodes.capacity() > 256
            && self.size_container_nodes.len() * 4 < self.size_container_nodes.capacity()
        {
            self.size_container_nodes
                .shrink_to((self.size_container_nodes.len() * 2).max(64));
        }
    }

    pub(crate) fn intern_text(&mut self, text: &str) -> Arc<str> {
        if text.is_empty() {
            return Arc::default();
        }
        if let Some(existing) = self.text_interner.get(text) {
            return Arc::clone(existing);
        }
        let arc: Arc<str> = Arc::from(text);
        if text.len() <= TEXT_INTERNER_MAX_BYTES
            && self.text_interner.len() < TEXT_INTERNER_MAX_ENTRIES
        {
            self.text_interner.insert(Arc::clone(&arc));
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
            self.size_container_nodes.insert(id)
        } else {
            self.size_container_nodes.remove(&id)
        };
        if changed {
            self.container_type_changed = true;
        }
    }

    #[inline]
    pub(crate) fn size_container_nodes(&self) -> &HashSet<NodeId> {
        &self.size_container_nodes
    }

    #[inline]
    pub(crate) fn has_tracked_size_containers(&self) -> bool {
        !self.size_container_nodes.is_empty()
    }

    #[inline]
    pub(crate) fn take_container_type_changed(&mut self) -> bool {
        std::mem::replace(&mut self.container_type_changed, false)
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
        self.dirty.style = true;
        self.dirty.fonts_keyframes = true;
        self.auto_quarantine.mark_needs_rescan();
        handle
    }

    pub(crate) fn set_document_stylesheets(
        &mut self,
        sheets: &[&str],
        next_hash: u64,
        prelude: &str,
    ) -> bool {
        if self.doc_sheet_hash == Some(next_hash) {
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
        self.doc_sheet_handles = self.stylo.replace_author_stylesheets_batch(&all_sheets);
        self.doc_sheet_hash = Some(next_hash);
        self.dirty.style = true;
        self.dirty.fonts_keyframes = true;
        self.auto_quarantine.mark_needs_rescan();
    }

    pub(crate) fn set_unstyled(&mut self) {
        self.stylo.set_unstyled(true);
        self.dirty.style = true;
        self.dirty.fonts_keyframes = true;
    }

    #[inline]
    pub(crate) fn propagated_canvas_node(&self) -> Option<NodeId> {
        self.propagated_canvas_node
    }

    #[inline]
    pub(crate) fn set_propagated_canvas_node(&mut self, node: Option<NodeId>) {
        self.propagated_canvas_node = node;
    }

    pub(crate) fn resolve_canvas_clear_color(&self) -> (Color, Option<NodeId>) {
        let (color, sid_opt) = self
            .stylo
            .resolve_canvas_background(self.stylo_doc_root, self.stylo_body_root);
        let prop_node = sid_opt.and_then(|sid| self.stylo_to_view.get(&sid).copied());
        (color, prop_node)
    }

    pub(crate) fn set_color_scheme_preference(&mut self, pref: ColorSchemePreference) -> bool {
        if self.color_scheme_pref == pref {
            return false;
        }
        self.color_scheme_pref = pref;
        let resolved = resolve_color_scheme(self.color_scheme_pref, self.system_color_scheme);
        self.stylo.set_color_scheme(resolved);
        self.dirty.style = true;
        true
    }

    pub(crate) fn set_system_color_scheme(&mut self, scheme: ColorScheme) -> bool {
        if self.system_color_scheme == scheme {
            return false;
        }
        self.system_color_scheme = scheme;
        if self.color_scheme_pref == ColorSchemePreference::System {
            self.stylo.set_color_scheme(scheme);
            self.dirty.style = true;
            true
        } else {
            false
        }
    }

    #[inline]
    pub(crate) fn effective_color_scheme(&self) -> ColorScheme {
        resolve_color_scheme(self.color_scheme_pref, self.system_color_scheme)
    }

    pub(crate) fn set_reduced_motion_preference(&mut self, pref: ReducedMotionPreference) -> bool {
        if self.reduced_motion_pref == pref {
            return false;
        }
        let prev_eff = self.effective_reduced_motion();
        self.reduced_motion_pref = pref;
        let next_eff = self.effective_reduced_motion();
        if next_eff != prev_eff {
            self.set_root_attribute("data-krui-motion", next_eff.then_some("reduce"));
        }
        true
    }

    pub(crate) fn set_os_reduced_motion(&mut self, reduced: bool) -> bool {
        if self.motion.os_reduced_motion == reduced {
            return false;
        }
        let prev_eff = self.effective_reduced_motion();
        self.motion.os_reduced_motion = reduced;
        let next_eff = self.effective_reduced_motion();
        if next_eff != prev_eff {
            self.set_root_attribute("data-krui-motion", next_eff.then_some("reduce"));
        }
        true
    }

    #[inline]
    pub(crate) fn effective_reduced_motion(&self) -> bool {
        match self.reduced_motion_pref {
            ReducedMotionPreference::System => self.motion.os_reduced_motion,
            ReducedMotionPreference::Reduce => true,
            ReducedMotionPreference::NoPreference => false,
        }
    }

    pub(crate) fn insert_embedded_font(&mut self, key: String, bytes: Arc<[u8]>) {
        self.embedded_fonts.insert(key, bytes);
        self.dirty.fonts_keyframes = true;
    }

    pub(crate) fn extract_font_face_rules(&self) -> Vec<FontFaceRule> {
        let fonts = &self.embedded_fonts;
        self.stylo
            .font_face_rules_with(|url| resolve_embedded_font(fonts, url))
    }

    #[inline]
    pub(crate) fn asset_loader(&self) -> Option<Arc<dyn AssetLoader>> {
        self.asset_loader.clone()
    }

    #[inline]
    pub(crate) fn set_asset_loader(&mut self, loader: Arc<dyn AssetLoader>) {
        self.asset_loader = Some(loader);
    }

    #[inline]
    pub(crate) fn cached_svg(&self, key: &str) -> Option<SvgVectorTemplate> {
        self.svg_src_cache.get(key).cloned()
    }

    #[inline]
    pub(crate) fn cache_svg(&mut self, key: String, tpl: SvgVectorTemplate) {
        self.svg_src_cache.insert(key, tpl);
    }

    #[inline]
    pub(crate) fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    pub(crate) fn set_scale_factor(&mut self, scale_factor: f32) -> bool {
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return false;
        }
        let clamped = scale_factor.clamp(MIN_SCALE_FACTOR, MAX_SCALE_FACTOR);
        if (self.scale_factor - clamped).abs() <= SCALE_FACTOR_CHANGE_EPSILON {
            return false;
        }
        self.scale_factor = clamped;
        let (vw, vh) = self.last_viewport;
        self.stylo.set_viewport(vw, vh, clamped);
        self.dirty.style = true;
        true
    }

    #[inline]
    pub(crate) fn last_viewport(&self) -> (f32, f32) {
        self.last_viewport
    }

    #[inline]
    pub(crate) fn set_last_viewport(&mut self, vp: (f32, f32)) {
        if vp.0.is_finite() && vp.1.is_finite() && vp.0 > 0.0 && vp.1 > 0.0 {
            self.last_viewport = vp;
        }
    }

    pub(crate) fn sync_viewport(&mut self, vw: f32, vh: f32) -> bool {
        if !vw.is_finite() || !vh.is_finite() || vw <= 0.0 || vh <= 0.0 {
            return false;
        }
        if self.stylo.set_viewport(vw, vh, self.scale_factor) {
            self.dirty.style = true;
        }
        let (prev_w, prev_h) = self.last_viewport;
        if (prev_w - vw).abs() > f32::EPSILON || (prev_h - vh).abs() > f32::EPSILON {
            self.last_viewport = (vw, vh);
            true
        } else {
            false
        }
    }

    #[inline]
    pub(crate) fn viewport_insets(&self) -> ViewportInsets {
        self.viewport_insets
    }

    pub(crate) fn set_viewport_insets(&mut self, sanitized: ViewportInsets) -> bool {
        if self.viewport_insets != sanitized {
            self.viewport_insets = sanitized;
            true
        } else {
            false
        }
    }

    #[inline]
    pub(crate) fn animations_paused(&self) -> bool {
        self.motion.animations_paused
    }

    pub(crate) fn set_animations_paused(&mut self, paused: bool) -> bool {
        if self.motion.animations_paused != paused {
            self.motion.animations_paused = paused;
            true
        } else {
            false
        }
    }

    #[inline]
    pub(crate) fn keyframes(&self) -> &KeyframeDriver {
        &self.keyframes
    }

    #[inline]
    pub(super) fn keyframes_mut(&mut self) -> &mut KeyframeDriver {
        &mut self.keyframes
    }

    #[inline]
    pub(crate) fn has_keyframe_node(&self, id: NodeId) -> bool {
        self.keyframes.has_node(id)
    }

    pub(crate) fn sync_keyframe_definitions_from_stylo(&mut self) {
        let kf_defs = self.stylo.keyframes_defs();
        self.keyframes.replace_definitions(kf_defs);
    }

    #[inline]
    pub(crate) fn has_content_visibility_auto(&self) -> bool {
        self.content_visibility.has_auto()
    }

    #[inline]
    pub(super) fn content_visibility(&self) -> &ContentVisibilityTracker {
        &self.content_visibility
    }

    #[inline]
    pub(super) fn content_visibility_mut(&mut self) -> &mut ContentVisibilityTracker {
        &mut self.content_visibility
    }

    #[inline]
    pub(crate) fn auto_quarantine(&self) -> &AutoQuarantineState {
        &self.auto_quarantine
    }

    #[inline]
    pub(crate) fn auto_quarantine_mut(&mut self) -> &mut AutoQuarantineState {
        &mut self.auto_quarantine
    }
}

fn resolve_color_scheme(pref: ColorSchemePreference, sys: ColorScheme) -> ColorScheme {
    match pref {
        ColorSchemePreference::System => sys,
        ColorSchemePreference::Light => ColorScheme::Light,
        ColorSchemePreference::Dark => ColorScheme::Dark,
    }
}

fn resolve_embedded_font(fonts: &HashMap<String, Arc<[u8]>>, url: &str) -> Option<Arc<[u8]>> {
    let trimmed = url.trim_start_matches("./");
    fonts.get(url).or_else(|| fonts.get(trimmed)).cloned()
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
}
