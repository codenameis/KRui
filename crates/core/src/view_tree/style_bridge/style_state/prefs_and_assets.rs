//! Cohesive sub-structs and theme/motion/asset/viewport state helpers for [`StyleSyncState`].

use super::{
    DEFAULT_SCALE_FACTOR, DEFAULT_VIEWPORT_HEIGHT_PX, DEFAULT_VIEWPORT_WIDTH_PX, MAX_SCALE_FACTOR,
    MIN_SCALE_FACTOR, SCALE_FACTOR_CHANGE_EPSILON, StyleSyncState,
};
use crate::view_tree::NodeId;
use crate::view_tree::insets::ViewportInsets;
use crate::view_tree::style_bridge::content_visibility::ContentVisibilityTracker;
use crate::view_tree::style_bridge::keyframes_driver::KeyframeDriver;
use crate::view_tree::style_bridge::viewport_quarantine::AutoQuarantineState;
use krui_css_engine::StyleSheetHandle;
use krui_style::{ColorScheme, ColorSchemePreference, FontFaceRule, ReducedMotionPreference};
use krui_ui_types::SvgVectorTemplate;
use krui_ui_types::{AssetLoader, TaskSpawner};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

const MAX_SVG_SRC_CACHE_ENTRIES: usize = 128;
const MAX_MEDIA_DIAGNOSTICS: usize = 64;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct MotionFlags {
    pub(super) os_reduced_motion: bool,
    pub(super) animations_paused: bool,
}

#[derive(Default)]
pub(super) struct StyloSheetRegistry {
    pub(super) doc_sheet_handles: Vec<StyleSheetHandle>,
    pub(super) doc_sheet_hash: Option<u64>,
    pub(super) registered_scopes: HashSet<&'static str>,
    pub(super) managed_sheets: HashMap<&'static str, (StyleSheetHandle, u64)>,
    pub(super) propagated_canvas_node: Option<NodeId>,
}

pub(super) struct ThemeMotionPrefs {
    pub(super) color_scheme_pref: ColorSchemePreference,
    pub(super) system_color_scheme: ColorScheme,
    pub(super) reduced_motion_pref: ReducedMotionPreference,
    pub(super) motion: MotionFlags,
}

impl Default for ThemeMotionPrefs {
    fn default() -> Self {
        Self {
            color_scheme_pref: ColorSchemePreference::System,
            system_color_scheme: ColorScheme::Light,
            reduced_motion_pref: ReducedMotionPreference::System,
            motion: MotionFlags::default(),
        }
    }
}

#[derive(Default)]
pub(super) struct StyleAssetStore {
    pub(super) embedded_fonts: HashMap<String, Arc<[u8]>>,
    pub(super) asset_loader: Option<Arc<dyn AssetLoader>>,
    pub(super) task_spawner: Option<Arc<dyn TaskSpawner>>,
    pub(super) svg_src_cache: HashMap<String, SvgVectorTemplate>,
    pub(super) svg_src_order: VecDeque<String>,
    pub(super) media_diagnostics: VecDeque<String>,
    pub(super) image_dedup: crate::view_tree::style_bridge::image_dedup::DecodedImageCache,
    pub(super) text_interner: HashSet<Arc<str>>,
}

pub(super) struct ViewportContainerMetrics {
    pub(super) scale_factor: f32,
    pub(super) last_viewport: (f32, f32),
    pub(super) viewport_insets: ViewportInsets,
    pub(super) ime_padded_scroll_node: Option<NodeId>,
    pub(super) container_type_changed: bool,
    pub(super) size_container_nodes: HashSet<NodeId>,
}

impl Default for ViewportContainerMetrics {
    fn default() -> Self {
        Self {
            scale_factor: DEFAULT_SCALE_FACTOR,
            last_viewport: (DEFAULT_VIEWPORT_WIDTH_PX, DEFAULT_VIEWPORT_HEIGHT_PX),
            viewport_insets: ViewportInsets::default(),
            ime_padded_scroll_node: None,
            container_type_changed: false,
            size_container_nodes: HashSet::new(),
        }
    }
}

#[derive(Default)]
pub(super) struct StyleRuntimeDrivers {
    pub(super) keyframes: KeyframeDriver,
    pub(super) content_visibility: ContentVisibilityTracker,
    pub(super) auto_quarantine: AutoQuarantineState,
}

impl StyleSyncState {
    pub(crate) fn set_color_scheme_preference(&mut self, pref: ColorSchemePreference) -> bool {
        if self.prefs.color_scheme_pref == pref {
            return false;
        }
        self.prefs.color_scheme_pref = pref;
        let resolved =
            resolve_color_scheme(self.prefs.color_scheme_pref, self.prefs.system_color_scheme);
        self.stylo.set_color_scheme(resolved);
        self.dirty.style = true;
        true
    }

    pub(crate) fn set_system_color_scheme(&mut self, scheme: ColorScheme) -> bool {
        if self.prefs.system_color_scheme == scheme {
            return false;
        }
        self.prefs.system_color_scheme = scheme;
        if self.prefs.color_scheme_pref == ColorSchemePreference::System {
            self.stylo.set_color_scheme(scheme);
            self.dirty.style = true;
            true
        } else {
            false
        }
    }

    #[inline]
    pub(crate) fn effective_color_scheme(&self) -> ColorScheme {
        resolve_color_scheme(self.prefs.color_scheme_pref, self.prefs.system_color_scheme)
    }

    pub(crate) fn set_reduced_motion_preference(&mut self, pref: ReducedMotionPreference) -> bool {
        if self.prefs.reduced_motion_pref == pref {
            return false;
        }
        let prev_eff = self.effective_reduced_motion();
        self.prefs.reduced_motion_pref = pref;
        let next_eff = self.effective_reduced_motion();
        if next_eff != prev_eff {
            self.set_root_attribute("data-krui-motion", next_eff.then_some("reduce"));
        }
        true
    }

    pub(crate) fn set_os_reduced_motion(&mut self, reduced: bool) -> bool {
        if self.prefs.motion.os_reduced_motion == reduced {
            return false;
        }
        let prev_eff = self.effective_reduced_motion();
        self.prefs.motion.os_reduced_motion = reduced;
        let next_eff = self.effective_reduced_motion();
        if next_eff != prev_eff {
            self.set_root_attribute("data-krui-motion", next_eff.then_some("reduce"));
        }
        true
    }

    #[inline]
    pub(crate) fn effective_reduced_motion(&self) -> bool {
        match self.prefs.reduced_motion_pref {
            ReducedMotionPreference::System => self.prefs.motion.os_reduced_motion,
            ReducedMotionPreference::Reduce => true,
            ReducedMotionPreference::NoPreference => false,
        }
    }

    pub(crate) fn insert_embedded_font(&mut self, key: String, bytes: Arc<[u8]>) {
        self.assets.embedded_fonts.insert(key, bytes);
        self.dirty.fonts_keyframes = true;
    }

    pub(crate) fn extract_font_face_rules(&self) -> Vec<FontFaceRule> {
        let fonts = &self.assets.embedded_fonts;
        self.stylo
            .font_face_rules_with(|url| resolve_embedded_font(fonts, url))
    }

    #[inline]
    pub(crate) fn asset_loader(&self) -> Option<Arc<dyn AssetLoader>> {
        self.assets.asset_loader.clone()
    }

    #[inline]
    pub(crate) fn set_asset_loader(&mut self, loader: Arc<dyn AssetLoader>) {
        self.assets.asset_loader = Some(loader);
    }

    #[inline]
    pub(crate) fn task_spawner(&self) -> Option<Arc<dyn TaskSpawner>> {
        self.assets.task_spawner.clone()
    }

    #[inline]
    pub(crate) fn set_task_spawner(&mut self, spawner: Arc<dyn TaskSpawner>) {
        self.assets.task_spawner = Some(spawner);
    }

    pub(crate) fn push_media_diagnostic(&mut self, msg: String) {
        while self.assets.media_diagnostics.len() >= MAX_MEDIA_DIAGNOSTICS {
            drop(self.assets.media_diagnostics.pop_front());
        }
        self.assets.media_diagnostics.push_back(msg);
    }

    pub(crate) fn take_media_diagnostics(&mut self) -> Vec<String> {
        self.assets.media_diagnostics.drain(..).collect()
    }

    pub(crate) fn clear_svg_cache(&mut self) {
        self.assets.svg_src_cache.clear();
        self.assets.svg_src_order.clear();
    }

    #[inline]
    pub(crate) fn cached_svg(&self, key: &str) -> Option<SvgVectorTemplate> {
        self.assets.svg_src_cache.get(key).cloned()
    }

    #[inline]
    pub(crate) fn cache_svg(&mut self, key: String, tpl: SvgVectorTemplate) {
        if let Some(existing) = self.assets.svg_src_cache.get_mut(&key) {
            *existing = tpl;
            return;
        }
        while self.assets.svg_src_cache.len() >= MAX_SVG_SRC_CACHE_ENTRIES {
            let Some(oldest) = self.assets.svg_src_order.pop_front() else {
                self.assets.svg_src_cache.clear();
                break;
            };
            self.assets.svg_src_cache.remove(&oldest);
        }
        self.assets.svg_src_order.push_back(key.clone());
        self.assets.svg_src_cache.insert(key, tpl);
    }

    #[inline]
    pub(crate) fn scale_factor(&self) -> f32 {
        self.viewport.scale_factor
    }

    pub(crate) fn set_scale_factor(&mut self, scale_factor: f32) -> bool {
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return false;
        }
        let clamped = scale_factor.clamp(MIN_SCALE_FACTOR, MAX_SCALE_FACTOR);
        if (self.viewport.scale_factor - clamped).abs() <= SCALE_FACTOR_CHANGE_EPSILON {
            return false;
        }
        self.viewport.scale_factor = clamped;
        let (vw, vh) = self.viewport.last_viewport;
        self.stylo.set_viewport(vw, vh, clamped);
        self.dirty.style = true;
        true
    }

    #[inline]
    pub(crate) fn last_viewport(&self) -> (f32, f32) {
        self.viewport.last_viewport
    }

    #[inline]
    pub(crate) fn set_last_viewport(&mut self, vp: (f32, f32)) {
        if vp.0.is_finite() && vp.1.is_finite() && vp.0 > 0.0 && vp.1 > 0.0 {
            self.viewport.last_viewport = vp;
        }
    }

    pub(crate) fn sync_viewport(&mut self, vw: f32, vh: f32) -> bool {
        if !vw.is_finite() || !vh.is_finite() || vw <= 0.0 || vh <= 0.0 {
            return false;
        }
        if self.stylo.set_viewport(vw, vh, self.viewport.scale_factor) {
            self.dirty.style = true;
        }
        let (prev_w, prev_h) = self.viewport.last_viewport;
        if (prev_w - vw).abs() > f32::EPSILON || (prev_h - vh).abs() > f32::EPSILON {
            self.viewport.last_viewport = (vw, vh);
            true
        } else {
            false
        }
    }

    #[inline]
    pub(crate) fn viewport_insets(&self) -> ViewportInsets {
        self.viewport.viewport_insets
    }

    #[inline]
    pub(crate) fn ime_padded_scroll_node(&self) -> Option<NodeId> {
        self.viewport.ime_padded_scroll_node
    }

    #[inline]
    pub(crate) fn set_ime_padded_scroll_node(&mut self, node: Option<NodeId>) {
        self.viewport.ime_padded_scroll_node = node;
    }

    pub(crate) fn set_viewport_insets(&mut self, sanitized: ViewportInsets) -> bool {
        if self.viewport.viewport_insets != sanitized {
            self.viewport.viewport_insets = sanitized;
            true
        } else {
            false
        }
    }

    #[inline]
    pub(crate) fn animations_paused(&self) -> bool {
        self.prefs.motion.animations_paused
    }

    pub(crate) fn set_animations_paused(&mut self, paused: bool) -> bool {
        if self.prefs.motion.animations_paused != paused {
            self.prefs.motion.animations_paused = paused;
            true
        } else {
            false
        }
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
    fn svg_src_cache_caps_at_128_and_clears_on_tree_replace() {
        let mut st = StyleSyncState::new();
        let tpl = SvgVectorTemplate {
            view_box: [0.0, 0.0, 1.0, 1.0],
            intrinsic_size: (1.0, 1.0),
            ops: Arc::from([]),
        };
        for i in 0..160_usize {
            st.cache_svg(format!("icon_{i}.svg"), tpl.clone());
        }
        assert_eq!(st.assets.svg_src_cache.len(), MAX_SVG_SRC_CACHE_ENTRIES);
        assert!(st.cached_svg("icon_0.svg").is_none());
        assert!(st.cached_svg("icon_159.svg").is_some());

        st.reset_for_tree_replace(&[]);
        assert!(st.assets.svg_src_cache.is_empty());
        assert!(st.assets.svg_src_order.is_empty());
    }
}
