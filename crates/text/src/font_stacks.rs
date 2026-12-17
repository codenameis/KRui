//! Isolated vs shared `FontSystem` management, ordered CSS `font-family` per-character
//! fallback (`@font-face` `unicode-range` + variable-font `wght`), strut resolution, and `Buffer` shaping.

mod span_attrs;
pub use span_attrs::is_cjk_or_hangul;
pub(crate) use span_attrs::SanitizedRichSpan;
use span_attrs::{
    index_system_families, make_span_attrs, resolve_cosmic_align, MatchedFace, SystemFaceEntry,
};

use crate::cache::normalize_font_weight;
use crate::font_metrics::{
    extract_face_meta_from_bytes, register_font_face_rules, CachedFaceMeta, RegisteredFontFace,
};
use crate::font_presets::{
    expand_stack_candidates, generic_fallback_family, purge_symbol_and_dingbat_faces,
    resolve_builtin_multilingual_stacks, ResolvedFontStack,
};
use crate::rasterize::LineLayoutConfig;
use crate::text_wrap_ellipsis::{cosmic_wrap_for_config, shape_keep_all_cosmic_buffer};
use cosmic_text::fontdb::{self, ID as FontId};
use cosmic_text::{
    Align, Attrs, AttrsList, AttrsOwned, Buffer, BufferLine, Family, FontSystem, LineEnding,
    Metrics, Shaping, Style, SwashCache, Weight,
};
use krui_style::{FontFaceRule, FontFamilyStack, FontStyleSlope, WordBreakMode};
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use swash::scale::ScaleContext;

pub(crate) static SHARED_FONT_FACE_EPOCH: AtomicU64 = AtomicU64::new(0);

/// Owns a `FontSystem`, `SwashCache`, variable-axis `ScaleContext`, and font-face caches.
pub(crate) struct FontContext {
    pub(crate) font_system: FontSystem,
    pub(crate) swash_cache: SwashCache,
    pub(crate) scale_ctx: ScaleContext,
    pub(crate) resolved_stacks: HashMap<FontFamilyStack, ResolvedFontStack>,
    pub(crate) face_meta_cache: HashMap<FontId, CachedFaceMeta>,
    pub(crate) custom_faces: Vec<RegisteredFontFace>,
    system_families: HashMap<String, Vec<SystemFaceEntry>>,
    cmap_cache: HashMap<(FontId, char), bool>,
    pub(crate) font_face_epoch: u64,
    remaining_system_fonts_loaded: bool,
}

impl FontContext {
    pub(crate) fn new() -> Self {
        #[cfg(target_os = "windows")]
        {
            let (db, loaded_all) = crate::windows_font_loader::load_core_windows_font_db();
            Self::from_font_system_with_flag(
                FontSystem::new_with_locale_and_db("en-US".to_owned(), db),
                loaded_all,
            )
        }
        #[cfg(not(target_os = "windows"))]
        {
            Self::from_font_system_with_flag(FontSystem::new(), true)
        }
    }

    pub(crate) fn new_from_dirs(dirs: &[&Path]) -> Self {
        let mut db = fontdb::Database::new();
        #[cfg(not(target_arch = "wasm32"))]
        for dir in dirs {
            db.load_fonts_dir(dir);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = dirs;
        Self::from_font_system_with_flag(
            FontSystem::new_with_locale_and_db("en-US".to_owned(), db),
            true,
        )
    }

    fn from_font_system_with_flag(
        mut font_system: FontSystem,
        remaining_system_fonts_loaded: bool,
    ) -> Self {
        purge_symbol_and_dingbat_faces(&mut font_system);
        let system_families = index_system_families(&font_system);
        let resolved_stacks = resolve_builtin_multilingual_stacks();
        Self {
            font_system,
            swash_cache: SwashCache::new(),
            scale_ctx: ScaleContext::new(),
            resolved_stacks,
            face_meta_cache: HashMap::new(),
            custom_faces: Vec::new(),
            system_families,
            cmap_cache: HashMap::new(),
            font_face_epoch: 0,
            remaining_system_fonts_loaded,
        }
    }

    pub(crate) fn ensure_remaining_system_fonts(&mut self) -> bool {
        if self.remaining_system_fonts_loaded {
            return false;
        }
        self.remaining_system_fonts_loaded = true;
        #[cfg(target_os = "windows")]
        {
            crate::windows_font_loader::load_remaining_windows_fonts(self.font_system.db_mut());
            purge_symbol_and_dingbat_faces(&mut self.font_system);
            self.system_families = index_system_families(&self.font_system);
        }
        true
    }

    fn has_loaded_family(&self, family_name: &str) -> bool {
        let low = family_name.to_ascii_lowercase();
        self.system_families.contains_key(&low)
            || self.custom_faces.iter().any(|rf| rf.family_lower == low)
    }

    pub(crate) fn register_font_faces_internal(
        &mut self,
        rules: &[FontFaceRule],
        is_shared: bool,
    ) -> bool {
        if rules.is_empty() {
            return false;
        }
        let changed = register_font_face_rules(
            &mut self.font_system,
            &mut self.face_meta_cache,
            &mut self.custom_faces,
            rules,
        );
        if changed {
            self.font_face_epoch = self.font_face_epoch.wrapping_add(1);
            if is_shared {
                SHARED_FONT_FACE_EPOCH.fetch_add(1, Ordering::Release);
            }
        }
        changed
    }

    pub(crate) fn merged_face_meta_for_char(
        &mut self,
        candidates: &[&'static str],
        ch: char,
        weight: u16,
        italic: bool,
    ) -> Option<CachedFaceMeta> {
        let req_w = normalize_font_weight(weight);
        for cand in candidates {
            if let Some(m) = self.match_first_in_family(cand, Some(ch), req_w, italic) {
                return Some(self.ensure_face_meta(m.face_id));
            }
        }
        None
    }

    pub(crate) fn ensure_stack_resolved(&mut self, font_family: FontFamilyStack) {
        self.resolved_stacks
            .entry(font_family)
            .or_insert_with(|| ResolvedFontStack {
                candidates: expand_stack_candidates(font_family),
            });
    }

    pub(crate) fn ensure_face_meta(&mut self, face_id: FontId) -> CachedFaceMeta {
        if let Some(m) = self.face_meta_cache.get(&face_id) {
            return m.clone();
        }
        let meta = if let Some(font) = self.font_system.get_font(face_id) {
            let idx = self
                .font_system
                .db()
                .face(face_id)
                .map_or(0, |info| info.index);
            extract_face_meta_from_bytes(font.data(), idx)
        } else {
            CachedFaceMeta::default()
        };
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
        self.cmap_cache.insert((face_id, ch), covers);
        covers
    }

    /// Resolves the CSS strut font (first available font in `font_family`) and its vertical metrics.
    pub(crate) fn resolve_strut(
        &mut self,
        font_family: FontFamilyStack,
        weight: u16,
        italic: bool,
    ) -> (AttrsOwned, CachedFaceMeta) {
        self.ensure_stack_resolved(font_family);
        if !self.remaining_system_fonts_loaded {
            if let Some(&fam) = font_family.custom_families().and_then(|f| f.first()) {
                if crate::font_presets::expand_generic_keyword(fam).is_none()
                    && !self.has_loaded_family(fam)
                {
                    let _ = self.ensure_remaining_system_fonts();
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
            if let Some(m) = self.match_first_in_family(cand, None, req_w, italic) {
                let meta = self.ensure_face_meta(m.face_id);
                let attrs = Attrs::new()
                    .family(Family::Name(&m.cosmic_family))
                    .weight(Weight(m.db_weight))
                    .style(m.db_style);
                return (AttrsOwned::new(attrs), meta);
            }
        }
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
        let mut scored: Vec<(u16, SystemFaceEntry)> = Vec::with_capacity(entries.len());
        for entry in entries {
            let meta = self.ensure_face_meta(entry.face_id);
            let got_italic = entry.db_style != Style::Normal;
            let slope_pen = u16::from(italic != got_italic) * 2000;
            let w_pen = if let Some((wmin, wmax)) = meta.wght_range() {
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

    fn resolve_char_face(
        &mut self,
        candidates: &[&'static str],
        ch: char,
        req_weight: u16,
        italic: bool,
    ) -> Option<MatchedFace> {
        for &cand in candidates {
            if let Some(m) = self.match_first_in_family(cand, Some(ch), req_weight, italic) {
                return Some(m);
            }
        }
        if self.ensure_remaining_system_fonts() {
            for &cand in candidates {
                if let Some(m) = self.match_first_in_family(cand, Some(ch), req_weight, italic) {
                    return Some(m);
                }
            }
        }
        None
    }
}

fn build_ranged_span_attrs(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
) -> Vec<(Range<usize>, AttrsOwned)> {
    let mut ranged = Vec::new();
    let mut cursor_b = 0_usize;
    for (span_idx, span) in spans.iter().enumerate() {
        ctx.ensure_stack_resolved(span.font_family);
        if span.text.is_empty() {
            continue;
        }
        let candidates = ctx
            .resolved_stacks
            .get(&span.font_family)
            .map(|s| s.candidates.clone())
            .unwrap_or_default();
        let req_w = normalize_font_weight(span.font_weight);
        append_span_runs(
            ctx,
            span_idx,
            span,
            (&candidates, req_w),
            &mut cursor_b,
            &mut ranged,
        );
    }
    ranged
}

fn append_span_runs(
    ctx: &mut FontContext,
    span_idx: usize,
    span: &SanitizedRichSpan,
    (candidates, req_w): (&[&'static str], u16),
    cursor_b: &mut usize,
    ranged: &mut Vec<(Range<usize>, AttrsOwned)>,
) {
    let base_b = *cursor_b;
    *cursor_b += span.text.len();
    let mut run_start = 0usize;
    let mut active_face: Option<Option<MatchedFace>> = None;
    for (idx, ch) in span.text.char_indices() {
        let next_face = if ch.is_whitespace() {
            active_face.clone().unwrap_or(None)
        } else {
            ctx.resolve_char_face(candidates, ch, req_w, span.italic)
        };
        match &active_face {
            None => {
                active_face = Some(next_face);
                run_start = idx;
            }
            Some(prev) if *prev != next_face && !ch.is_whitespace() => {
                ranged.push((
                    (base_b + run_start)..(base_b + idx),
                    make_span_attrs(span_idx, span, req_w, prev.as_ref()),
                ));
                active_face = Some(next_face);
                run_start = idx;
            }
            _ => {}
        }
    }
    if let Some(last) = active_face {
        ranged.push((
            (base_b + run_start)..(base_b + span.text.len()),
            make_span_attrs(span_idx, span, req_w, last.as_ref()),
        ));
    }
}

pub(crate) fn shape_rich_cosmic_buffer(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    full_text: &str,
    cfg: LineLayoutConfig,
) -> ((Buffer, Vec<usize>), CachedFaceMeta) {
    let safe_cosmic_lh = (cfg.font_size * 4.0).max(16.0);
    let (base_fam, base_w, base_it) = spans
        .first()
        .map_or((FontFamilyStack::FluentUI, 400, false), |s| {
            (s.font_family, s.font_weight, s.italic)
        });
    let (strut_attrs, strut_meta) = ctx.resolve_strut(base_fam, base_w, base_it);
    let ranged_attrs = build_ranged_span_attrs(ctx, spans);
    let line_align = resolve_cosmic_align(cfg.align, cfg.direction, cfg.max_width.is_some());

    if cfg.white_space.allows_wrap()
        && cfg.word_break == WordBreakMode::KeepAll
        && cfg.max_width.is_some()
    {
        let res = shape_keep_all_cosmic_buffer(
            ctx,
            full_text,
            cfg,
            safe_cosmic_lh,
            (&strut_attrs, &ranged_attrs),
            line_align,
        );
        return (res, strut_meta);
    }

    let mut buffer = Buffer::new(
        &mut ctx.font_system,
        Metrics::new(cfg.font_size, safe_cosmic_lh),
    );
    buffer.set_wrap(&mut ctx.font_system, cosmic_wrap_for_config(&cfg));
    buffer.set_size(&mut ctx.font_system, cfg.max_width, None);
    let offsets = populate_buffer_lines(
        &mut buffer,
        full_text,
        None,
        &strut_attrs,
        &ranged_attrs,
        line_align,
    );
    buffer.shape_until_scroll(&mut ctx.font_system, false);
    ((buffer, offsets), strut_meta)
}

pub(crate) fn populate_buffer_lines(
    buffer: &mut Buffer,
    full_text: &str,
    explicit_slices: Option<&[(usize, usize)]>,
    strut_attrs: &AttrsOwned,
    ranged_attrs: &[(Range<usize>, AttrsOwned)],
    line_align: Option<Align>,
) -> Vec<usize> {
    let mut lines = Vec::new();
    let mut offsets = Vec::new();
    let mut push_slice = |s_b: usize, e_b: usize| {
        offsets.push(s_b);
        let mut attrs_list = AttrsList::new(strut_attrs.as_attrs());
        for (range, owned) in ranged_attrs {
            let s = range.start.max(s_b);
            let e = range.end.min(e_b);
            if s < e {
                attrs_list.add_span((s - s_b)..(e - s_b), owned.as_attrs());
            }
        }
        let mut buf_line = BufferLine::new(
            &full_text[s_b..e_b],
            LineEnding::Lf,
            attrs_list,
            Shaping::Advanced,
        );
        buf_line.set_align(line_align);
        lines.push(buf_line);
    };
    if let Some(slices) = explicit_slices {
        for &(s_b, e_b) in slices {
            push_slice(s_b, e_b);
        }
    } else {
        let mut line_start_b = 0_usize;
        for raw_line in full_text.split('\n') {
            let line_end_b = line_start_b + raw_line.len();
            push_slice(line_start_b, line_end_b);
            line_start_b = line_end_b + 1;
        }
    }
    buffer.lines = lines;
    offsets
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TextEngine;

    #[test]
    fn selective_font_db_shapes_core_scripts_without_full_scan_and_supports_lazy_fallback() {
        let mut ctx = FontContext::new();
        for ch in ['A', '한', '🎨'] {
            let candidates =
                crate::font_presets::expand_stack_candidates(FontFamilyStack::FluentUI);
            let _ = ctx.resolve_char_face(&candidates, ch, 400, false);
        }
        #[cfg(target_os = "windows")]
        if !std::env::var("KRUI_FULL_SYSTEM_FONTS").is_ok_and(|v| matches!(v.trim(), "1" | "true"))
        {
            assert!(
                !ctx.remaining_system_fonts_loaded,
                "core Latin/Korean/Emoji scripts must not trigger full system font loading"
            );
        }
        let mut engine = TextEngine::new_isolated();
        let comic = FontFamilyStack::intern_custom(&["Comic Sans MS", "sans-serif"]);
        let shaped = engine.shape_styled_text(
            "Fallback test مرحبا",
            &krui_style::TextStyle {
                font_family: comic,
                ..krui_style::TextStyle::default()
            },
            None,
            1.0,
        );
        assert!(shaped.measured_width > 0.0 && !shaped.glyphs.is_empty());
    }
}
