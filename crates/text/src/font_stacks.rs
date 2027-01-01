//! Isolated vs shared `FontSystem` management, ordered CSS `font-family` per-character
//! fallback (`@font-face` `unicode-range` + variable-font `wght`), strut resolution, and `Buffer` shaping.

mod keep_all;
mod loader;
mod span_attrs;
pub(crate) use span_attrs::SanitizedRichSpan;
pub use span_attrs::is_cjk_or_hangul;
use span_attrs::{MatchedFace, SystemFaceEntry};

use crate::cache::{BoundedLruCache, normalize_font_weight};
use crate::font_metrics::{CachedFaceMeta, RegisteredFontFace, extract_face_meta_from_bytes};
use crate::font_presets::{ResolvedFontStack, expand_stack_candidates, generic_fallback_family};
use crate::font_var_raster::{DecodedGlyphBitmap, ResolvedAxisSetting};
use cosmic_text::fontdb::ID as FontId;
use cosmic_text::{Attrs, AttrsOwned, CacheKey, Family, FontSystem, Style, SwashCache, Weight};
use krui_style::{FontFamilyStack, FontStyleSlope};
use std::collections::{HashMap, HashSet};
#[cfg(feature = "system-fonts")]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use swash::scale::ScaleContext;
use swash::zeno::Placement;

pub(crate) const GLYPH_BITMAP_CACHE_CAPACITY: usize = 4_096;
pub(crate) const GLYPH_METRICS_CACHE_CAPACITY: usize = 4_096;
const MAX_RESOLVED_FONT_STACKS: usize = 512;
const MAX_PENDING_COLD_FAMILIES: usize = 64;
const MAX_PENDING_FONT_FACE_RULES: usize = 64;

fn evict_half<K, V>(map: &mut HashMap<K, V>) {
    let target = map.len() / 2;
    let mut removed = 0_usize;
    map.retain(|_, _| {
        if removed < target {
            removed += 1;
            false
        } else {
            true
        }
    });
}

fn evict_half_set<T>(set: &mut HashSet<T>) {
    let target = set.len() / 2;
    let mut removed = 0_usize;
    set.retain(|_| {
        if removed < target {
            removed += 1;
            false
        } else {
            true
        }
    });
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct GlyphBitmapKey {
    font_id: FontId,
    glyph_id: u16,
    ppem_q: u32,
    x_bin: u8,
    y_bin: u8,
    flags_bits: u32,
    vars: Vec<([u8; 4], i16)>,
}

impl GlyphBitmapKey {
    pub(crate) fn from_physical(ck: CacheKey, active_vars: &[ResolvedAxisSetting]) -> Self {
        let ppem_q = (f32::from_bits(ck.font_size_bits).max(1.0) * 4.0).round() as u32;
        let vars = active_vars
            .iter()
            .map(|v| (v.tag, v.quantized_norm_bin))
            .collect();
        Self {
            font_id: ck.font_id,
            glyph_id: ck.glyph_id,
            ppem_q,
            x_bin: ck.x_bin as u8,
            y_bin: ck.y_bin as u8,
            flags_bits: ck.flags.bits(),
            vars,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CachedDecodedGlyph {
    pub(crate) bitmap: DecodedGlyphBitmap,
    pub(crate) placement: Placement,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct GlyphPlacementMetrics {
    pub(crate) placement: Placement,
    pub(crate) is_color: bool,
}

pub(crate) static SHARED_FONT_FACE_EPOCH: AtomicU64 = AtomicU64::new(0);

/// Owns a `FontSystem`, `SwashCache`, variable-axis `ScaleContext`, and font-face caches.
pub(crate) struct FontContext {
    pub(crate) font_system: FontSystem,
    pub(crate) swash_cache: SwashCache,
    pub(crate) scale_ctx: ScaleContext,
    pub(crate) resolved_stacks: HashMap<FontFamilyStack, ResolvedFontStack>,
    pub(crate) face_meta_cache: HashMap<FontId, CachedFaceMeta>,
    pub(crate) custom_faces: Vec<RegisteredFontFace>,
    pub(crate) pending_font_face_rules: Vec<krui_style::FontFaceRule>,
    system_families: HashMap<String, Vec<SystemFaceEntry>>,
    cmap_cache: HashMap<(FontId, char), bool>,
    pub(crate) font_face_epoch: u64,
    pub(crate) is_shared: bool,
    pub(crate) remaining_system_fonts_loaded: bool,
    #[cfg(feature = "system-fonts")]
    pub(crate) deferred_font_paths: Vec<PathBuf>,
    #[cfg(feature = "system-fonts")]
    pub(crate) checked_deferred_families: HashSet<String>,
    #[cfg(feature = "system-fonts")]
    pub(crate) checked_deferred_order: std::collections::VecDeque<String>,
    pub(crate) pending_cold_families: Vec<String>,
    pub(crate) missing_chars: HashSet<char>,
    pub(crate) epoch_tracker: loader::DeferredEpochTracker,
    pub(crate) swash_rasterize_ops: u32,
    pub(crate) glyph_bitmap_cache: BoundedLruCache<GlyphBitmapKey, CachedDecodedGlyph>,
    pub(crate) glyph_metrics_cache: BoundedLruCache<GlyphBitmapKey, GlyphPlacementMetrics>,
}

impl FontContext {
    pub(crate) fn ensure_stack_resolved(&mut self, font_family: FontFamilyStack) {
        if self.resolved_stacks.contains_key(&font_family) {
            return;
        }
        if self.resolved_stacks.len() >= MAX_RESOLVED_FONT_STACKS {
            evict_half(&mut self.resolved_stacks);
        }
        self.resolved_stacks.insert(
            font_family,
            ResolvedFontStack {
                candidates: expand_stack_candidates(font_family),
            },
        );
    }

    pub(crate) fn ensure_face_meta(&mut self, face_id: FontId) -> CachedFaceMeta {
        if let Some(m) = self.face_meta_cache.get(&face_id) {
            return m.clone();
        }
        let raw_meta = match self.font_system.get_font(face_id) {
            Some(font) => {
                let idx = self
                    .font_system
                    .db()
                    .face(face_id)
                    .map_or(0, |info| info.index);
                extract_face_meta_from_bytes(font.data(), idx)
            }
            _ => CachedFaceMeta::default(),
        };
        let meta = self
            .custom_faces
            .iter()
            .find(|cf| cf.face_id == face_id)
            .map_or_else(
                || raw_meta.clone(),
                |cf| raw_meta.with_overrides(cf.dedup_rule.metrics_override),
            );
        if self.face_meta_cache.len() >= 512 {
            evict_half(&mut self.face_meta_cache);
        }
        self.face_meta_cache.insert(face_id, meta.clone());
        meta
    }

    fn face_covers_char(&mut self, face_id: FontId, ch: char) -> bool {
        if let Some(&hit) = self.cmap_cache.get(&(face_id, ch)) {
            return hit;
        }
        let covers = self
            .font_system
            .get_font(face_id)
            .is_some_and(|f| f.rustybuzz().glyph_index(ch).is_some());
        if self.cmap_cache.len() >= 16_384 {
            evict_half(&mut self.cmap_cache);
        }
        self.cmap_cache.insert((face_id, ch), covers);
        covers
    }

    pub(crate) fn queue_cold_family(&mut self, family: &str) -> bool {
        if self.remaining_system_fonts_loaded {
            return false;
        }
        let trimmed = family.trim();
        let low = trimmed.to_ascii_lowercase();
        if low.is_empty() {
            return false;
        }
        let is_remaining = low == loader::REMAINING_SYSTEM_FONTS_TOKEN;
        #[cfg(feature = "system-fonts")]
        if !is_remaining && self.checked_deferred_families.contains(&low) {
            return false;
        }
        if self
            .pending_cold_families
            .iter()
            .any(|f| f.eq_ignore_ascii_case(trimmed))
        {
            return true;
        }
        if !is_remaining && self.pending_cold_families.len() >= MAX_PENDING_COLD_FAMILIES {
            return false;
        }
        self.pending_cold_families.push(trimmed.to_owned());
        true
    }

    pub(crate) fn drain_pending_cold_families(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_cold_families)
    }

    pub(crate) fn prewarm_locale_families(
        &mut self,
        permit: &crate::ColdPermit,
        locale: &str,
    ) -> usize {
        let mut loaded = 0_usize;
        let core = ["Segoe UI", "DejaVu Sans", "Arial"];
        let loc_low = locale.trim().to_ascii_lowercase();
        let regional: &[&str] = if loc_low.starts_with("ko") {
            &["Malgun Gothic", "Noto Sans CJK KR", "NanumGothic"]
        } else if loc_low.starts_with("ja") {
            &["Yu Gothic UI", "Noto Sans CJK JP"]
        } else if loc_low.starts_with("zh") {
            &["Microsoft YaHei UI", "Noto Sans CJK SC", "Noto Sans CJK TC"]
        } else {
            &[]
        };
        for &fam in core.iter().chain(regional.iter()) {
            if !self.has_matching_face_loaded(fam, 400, false)
                && self.try_load_deferred_family(fam, permit)
            {
                loaded += 1;
            }
        }
        loaded
    }

    /// Resolves the CSS strut font (first available font in `font_family`) and its vertical metrics.
    pub(crate) fn resolve_strut(
        &mut self,
        font_family: FontFamilyStack,
        weight: u16,
        italic: bool,
        policy: crate::FontLoadPolicy<'_>,
    ) -> (AttrsOwned, CachedFaceMeta) {
        self.ensure_stack_resolved(font_family);
        #[cfg(feature = "system-fonts")]
        let mut queued_higher_priority = false;
        if !self.remaining_system_fonts_loaded
            && let Some(&fam) = font_family.custom_families().and_then(|f| f.first())
            && crate::font_presets::expand_generic_keyword(fam).is_none()
            && !self.has_matching_face_loaded(fam, weight, italic)
        {
            match policy {
                crate::FontLoadPolicy::NoLoad => {
                    if self.queue_cold_family(fam) {
                        #[cfg(feature = "system-fonts")]
                        {
                            queued_higher_priority |= !self.deferred_font_paths.is_empty();
                        }
                    }
                }
                crate::FontLoadPolicy::Load(permit) => {
                    let _ = self.try_load_deferred_family(fam, permit);
                }
            }
        }
        let candidates = self
            .resolved_stacks
            .get(&font_family)
            .map(|s| s.candidates.clone())
            .unwrap_or_default();
        let req_w = normalize_font_weight(weight);
        for cand in &candidates {
            if !self.has_matching_face_loaded(cand, req_w, italic)
                && crate::font_presets::expand_generic_keyword(cand).is_none()
            {
                match policy {
                    crate::FontLoadPolicy::NoLoad => {
                        if self.queue_cold_family(cand) {
                            #[cfg(feature = "system-fonts")]
                            {
                                queued_higher_priority |= !self.deferred_font_paths.is_empty();
                            }
                        }
                    }
                    crate::FontLoadPolicy::Load(permit) => {
                        let _ = self.try_load_deferred_family(cand, permit);
                    }
                }
            }
            if let Some(m) = self.match_first_in_family(cand, None, req_w, italic) {
                #[cfg(feature = "system-fonts")]
                if queued_higher_priority {
                    self.epoch_tracker.mark_strut_fallback();
                }
                let meta = self.ensure_face_meta(m.face_id);
                let attrs = Attrs::new()
                    .family(Family::Name(&m.cosmic_family))
                    .weight(Weight(m.db_weight))
                    .style(m.db_style);
                return (AttrsOwned::new(attrs), meta);
            }
        }
        self.epoch_tracker.mark_strut_fallback();
        let fallback = Attrs::new()
            .family(generic_fallback_family(font_family))
            .weight(Weight(req_w));
        (AttrsOwned::new(fallback), CachedFaceMeta::default())
    }

    fn match_first_in_family(
        &mut self,
        cand_name: &str,
        ch_opt: Option<char>,
        req_weight: u16,
        italic: bool,
    ) -> Option<MatchedFace> {
        let cand_low = cand_name.to_ascii_lowercase();
        if let Some(m) = self.match_custom_face(&cand_low, ch_opt, req_weight, italic) {
            return Some(m);
        }
        self.match_system_face(&cand_low, ch_opt, req_weight, italic)
    }

    fn match_custom_face(
        &mut self,
        cand_low: &str,
        ch_opt: Option<char>,
        req_weight: u16,
        italic: bool,
    ) -> Option<MatchedFace> {
        let mut matches: Vec<(u16, usize)> = self
            .custom_faces
            .iter()
            .enumerate()
            .filter(|(_, rf)| {
                rf.family_lower == cand_low && ch_opt.is_none_or(|c| rf.matches_char(c))
            })
            .map(|(idx, rf)| {
                let want_italic = italic;
                let got_italic = !matches!(rf.slope, FontStyleSlope::Normal);
                let slope_pen = u16::from(want_italic != got_italic) * 2000;
                (slope_pen + rf.weight_distance(req_weight), idx)
            })
            .collect();
        matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        for (_, idx) in matches {
            let rf = self.custom_faces[idx].clone();
            if ch_opt.is_none_or(|ch| self.face_covers_char(rf.face_id, ch)) {
                return Some(MatchedFace {
                    cosmic_family: Arc::from(rf.cosmic_family_name.as_str()),
                    db_weight: rf.db_weight,
                    db_style: rf.db_style,
                    face_id: rf.face_id,
                });
            }
        }
        None
    }

    fn match_system_face(
        &mut self,
        cand_low: &str,
        ch_opt: Option<char>,
        req_weight: u16,
        italic: bool,
    ) -> Option<MatchedFace> {
        let entries = self.system_families.get(cand_low)?.clone();
        let check_var = entries.len() > 1;
        let mut scored: Vec<(u16, SystemFaceEntry)> = Vec::with_capacity(entries.len());
        for entry in entries {
            let got_italic = entry.db_style != Style::Normal;
            let slope_pen = u16::from(italic != got_italic) * 2000;
            let w_pen = if !check_var {
                0
            } else if entry.maybe_variable {
                let meta = self.ensure_face_meta(entry.face_id);
                if let Some((wmin, wmax)) = meta.wght_range() {
                    let rw = req_weight as f32;
                    if rw < wmin {
                        (wmin - rw).round() as u16
                    } else if rw > wmax {
                        (rw - wmax).round() as u16
                    } else {
                        0
                    }
                } else {
                    entry.db_weight.abs_diff(req_weight)
                }
            } else {
                entry.db_weight.abs_diff(req_weight)
            };
            scored.push((slope_pen + w_pen, entry));
        }
        scored.sort_by_key(|(s, _)| *s);
        for (_, entry) in scored {
            if ch_opt.is_none_or(|ch| self.face_covers_char(entry.face_id, ch)) {
                return Some(MatchedFace {
                    cosmic_family: entry.family_name,
                    db_weight: entry.db_weight,
                    db_style: entry.db_style,
                    face_id: entry.face_id,
                });
            }
        }
        None
    }

    fn match_any_loaded_system_face(
        &mut self,
        ch: char,
        req_weight: u16,
        italic: bool,
    ) -> Option<MatchedFace> {
        let mut keys: Vec<String> = self.system_families.keys().cloned().collect();
        keys.sort_unstable();
        for fam in keys {
            if let Some(m) = self.match_system_face(&fam, Some(ch), req_weight, italic) {
                return Some(m);
            }
        }
        None
    }

    fn resolve_missing_char_with_remaining(
        &mut self,
        query: MissingCharQuery<'_>,
        policy: crate::FontLoadPolicy<'_>,
    ) -> Option<MatchedFace> {
        let MissingCharQuery {
            candidates,
            ch,
            req_weight,
            italic,
            queued_deferred_match,
        } = query;
        if !ch.is_ascii()
            && let Some(m) = self.match_any_loaded_system_face(ch, req_weight, italic)
        {
            return Some(m);
        }
        if !ch.is_ascii() && !self.remaining_system_fonts_loaded && self.has_deferred_font_paths() {
            match policy {
                crate::FontLoadPolicy::NoLoad if !queued_deferred_match => {
                    let _ = self.queue_cold_family(loader::REMAINING_SYSTEM_FONTS_TOKEN);
                }
                crate::FontLoadPolicy::NoLoad => {}
                crate::FontLoadPolicy::Load(permit)
                    if self.ensure_remaining_system_fonts(permit) =>
                {
                    for &cand in candidates {
                        if let Some(m) =
                            self.match_first_in_family(cand, Some(ch), req_weight, italic)
                        {
                            return Some(m);
                        }
                    }
                    for &script_fam in loader::script_fallback_families_for_char(ch) {
                        if let Some(m) =
                            self.match_first_in_family(script_fam, Some(ch), req_weight, italic)
                        {
                            return Some(m);
                        }
                    }
                    if let Some(m) = self.match_any_loaded_system_face(ch, req_weight, italic) {
                        return Some(m);
                    }
                }
                crate::FontLoadPolicy::Load(_) => {}
            }
        }
        None
    }

    fn finish_char_face(&mut self, m: MatchedFace, deferred: bool) -> Option<MatchedFace> {
        if deferred {
            self.epoch_tracker.mark_strut_fallback();
        }
        Some(m)
    }

    fn resolve_char_face(
        &mut self,
        candidates: &[&'static str],
        ch: char,
        req_weight: u16,
        italic: bool,
        policy: crate::FontLoadPolicy<'_>,
    ) -> Option<MatchedFace> {
        let mut queued_deferred_match = false;
        for &cand in candidates {
            if !self.has_matching_face_loaded(cand, req_weight, italic)
                && crate::font_presets::expand_generic_keyword(cand).is_none()
                && loader::candidate_matches_char_script(cand, ch)
            {
                match policy {
                    crate::FontLoadPolicy::NoLoad => {
                        if self.queue_cold_family(cand) {
                            queued_deferred_match |= self.has_matching_deferred_family(cand);
                        }
                    }
                    crate::FontLoadPolicy::Load(permit) => {
                        let _ = self.try_load_deferred_family(cand, permit);
                    }
                }
            }
            if let Some(m) = self.match_first_in_family(cand, Some(ch), req_weight, italic) {
                return self.finish_char_face(m, queued_deferred_match);
            }
        }
        if self.missing_chars.contains(&ch) {
            return None;
        }
        for &script_fam in loader::script_fallback_families_for_char(ch) {
            if !self.has_matching_face_loaded(script_fam, req_weight, italic) {
                match policy {
                    crate::FontLoadPolicy::NoLoad => {
                        if self.queue_cold_family(script_fam) {
                            queued_deferred_match |= self.has_matching_deferred_family(script_fam);
                        }
                    }
                    crate::FontLoadPolicy::Load(permit) => {
                        let _ = self.try_load_deferred_family(script_fam, permit);
                    }
                }
            }
            if let Some(m) = self.match_first_in_family(script_fam, Some(ch), req_weight, italic) {
                return self.finish_char_face(m, queued_deferred_match);
            }
        }
        if let Some(m) = self.resolve_missing_char_with_remaining(
            MissingCharQuery {
                candidates,
                ch,
                req_weight,
                italic,
                queued_deferred_match,
            },
            policy,
        ) {
            return self.finish_char_face(m, queued_deferred_match);
        }
        if self.missing_chars.len() >= loader::MAX_MISSING_CHAR_CACHE {
            self.epoch_tracker.mark_missing_overflowed();
            evict_half_set(&mut self.missing_chars);
        }
        self.missing_chars.insert(ch);
        None
    }

    pub(crate) fn trim_idle_caches(&mut self) {
        self.glyph_bitmap_cache.trim_to_warm_floor();
        self.glyph_metrics_cache.trim_to_warm_floor();
        if self.cmap_cache.len() > 2_048 {
            while self.cmap_cache.len() > 1_024 {
                evict_half(&mut self.cmap_cache);
            }
            self.cmap_cache.shrink_to_fit();
        }
    }

    pub(crate) fn retain_unresolved_font_face_rules(&mut self, rules: &[krui_style::FontFaceRule]) {
        for rule in rules {
            let has_local = rule
                .sources
                .iter()
                .any(|s| matches!(s, krui_style::FontFaceSource::Local(_)));
            if !has_local
                || crate::font_metrics::is_font_face_rule_registered(&self.custom_faces, rule)
                || self
                    .pending_font_face_rules
                    .iter()
                    .any(|p| crate::font_metrics::font_face_rules_eq(p, rule))
            {
                continue;
            }
            if self.pending_font_face_rules.len() >= MAX_PENDING_FONT_FACE_RULES {
                self.pending_font_face_rules.drain(..1);
            }
            self.pending_font_face_rules.push(rule.clone());
        }
    }

    #[cfg(feature = "system-fonts")]
    pub(super) fn finalize_deferred_family_load(
        &mut self,
        prev_faces: &HashSet<cosmic_text::fontdb::ID>,
        replayed: bool,
    ) {
        let new_faces: Vec<(cosmic_text::fontdb::ID, Vec<String>)> = self
            .font_system
            .db()
            .faces()
            .filter(|f| !prev_faces.contains(&f.id))
            .map(|f| {
                let fams = f
                    .families
                    .iter()
                    .map(|(n, _)| n.to_ascii_lowercase())
                    .collect();
                (f.id, fams)
            })
            .collect();
        let missing_snapshot: Vec<char> = self.missing_chars.iter().copied().collect();
        let resolved_missing = !missing_snapshot.is_empty()
            && new_faces.iter().any(|(fid, _)| {
                missing_snapshot
                    .iter()
                    .any(|&ch| self.face_covers_char(*fid, ch))
            });
        if replayed || self.epoch_tracker.needs_epoch_bump(&new_faces) || resolved_missing {
            self.missing_chars.clear();
            self.epoch_tracker.reset_flags();
            for (_, fams) in &new_faces {
                for f in fams {
                    self.epoch_tracker.remove_failed_family(f);
                }
            }
            self.bump_font_face_epoch(false);
        } else if !self.remaining_system_fonts_loaded
            && !self.deferred_font_paths.is_empty()
            && missing_snapshot.iter().any(|c| !c.is_ascii())
        {
            self.queue_cold_family(loader::REMAINING_SYSTEM_FONTS_TOKEN);
        }
    }

    pub(crate) fn replay_pending_font_face_rules(&mut self) -> bool {
        if self.pending_font_face_rules.is_empty() {
            return false;
        }
        let pending = std::mem::take(&mut self.pending_font_face_rules);
        let changed = crate::font_metrics::register_font_face_rules(
            &mut self.font_system,
            &mut self.face_meta_cache,
            &mut self.custom_faces,
            &pending,
        );
        self.retain_unresolved_font_face_rules(&pending);
        changed
    }
}

struct MissingCharQuery<'a> {
    candidates: &'a [&'static str],
    ch: char,
    req_weight: u16,
    italic: bool,
    queued_deferred_match: bool,
}

mod spans;
pub(crate) use self::spans::{populate_buffer_lines, shape_rich_cosmic_buffer};

#[cfg(all(test, feature = "system-fonts"))]
mod tests;
