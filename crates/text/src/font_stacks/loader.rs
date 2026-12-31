//! Platform font DB initialization, on-demand per-family loading, and `SwashCache` bounding.

use super::span_attrs::index_system_families;
use super::{FontContext, SHARED_FONT_FACE_EPOCH};
use crate::font_metrics::register_font_face_rules;
#[cfg(feature = "system-fonts")]
use crate::font_presets::load_matching_deferred_family_files;
use crate::font_presets::{purge_symbol_and_dingbat_faces, resolve_builtin_multilingual_stacks};
use cosmic_text::{FontSystem, Style, SwashCache, fontdb};
use krui_style::{FontFaceRule, FontStyleSlope};
use std::collections::{HashMap, HashSet};
#[cfg(feature = "system-fonts")]
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use swash::scale::ScaleContext;

pub(super) const MAX_MISSING_CHAR_CACHE: usize = 1_024;
pub(super) const MAX_SWASH_RASTERIZE_OPS_BEFORE_RESET: u32 = 4_096;
pub(super) const REMAINING_SYSTEM_FONTS_TOKEN: &str = "*";
pub(super) const MAX_DEFERRED_FONT_FILES_PER_STEP: usize = 4;

const FLAG_MISSING_OVERFLOWED: u8 = 1 << 0;
const FLAG_STRUT_FALLBACK: u8 = 1 << 1;
#[cfg(feature = "system-fonts")]
const FLAG_FAILED_OVERFLOWED: u8 = 1 << 2;

#[derive(Default)]
pub(crate) struct DeferredEpochTracker {
    flags: u8,
    #[cfg(feature = "system-fonts")]
    failed_families: HashSet<String>,
}

impl DeferredEpochTracker {
    pub(super) fn mark_missing_overflowed(&mut self) {
        self.flags |= FLAG_MISSING_OVERFLOWED;
    }

    pub(super) fn mark_strut_fallback(&mut self) {
        self.flags |= FLAG_STRUT_FALLBACK;
    }

    #[cfg(feature = "system-fonts")]
    fn record_failed_family(&mut self, low: String) {
        if self.failed_families.len() >= 512 {
            self.flags |= FLAG_FAILED_OVERFLOWED;
            self.failed_families.clear();
        }
        self.failed_families.insert(low);
    }

    #[cfg(feature = "system-fonts")]
    fn needs_epoch_bump(&self, new_faces: &[(cosmic_text::fontdb::ID, Vec<String>)]) -> bool {
        (self.flags != 0)
            || new_faces
                .iter()
                .any(|(_, fams)| fams.iter().any(|f| self.failed_families.contains(f)))
    }

    fn reset_flags(&mut self) {
        self.flags = 0;
    }

    #[cfg(feature = "system-fonts")]
    fn clear_all(&mut self) {
        self.flags = 0;
        self.failed_families.clear();
    }
}

fn is_cjk_or_fullwidth(ch: char) -> bool {
    crate::font_stacks::is_cjk_or_hangul(ch)
        || matches!(
            ch,
            '\u{3000}'..='\u{303F}'
                | '\u{31F0}'..='\u{31FF}'
                | '\u{3400}'..='\u{4DBF}'
                | '\u{FF00}'..='\u{FFEF}'
        )
}

pub(super) fn candidate_matches_char_script(cand: &str, ch: char) -> bool {
    let low = cand.trim().to_ascii_lowercase();
    let is_cjk_heavy = matches!(
        low.as_str(),
        "yu gothic"
            | "yu gothic ui"
            | "microsoft yahei"
            | "microsoft yahei ui"
            | "microsoft jhenghei"
            | "microsoft jhenghei ui"
            | "yu mincho"
            | "ms mincho"
            | "noto sans cjk jp"
            | "noto sans cjk kr"
            | "noto serif cjk kr"
            | "noto sans mono cjk jp"
            | "noto sans mono cjk kr"
            | "batang"
            | "바탕"
    );
    if is_cjk_heavy {
        return is_cjk_or_fullwidth(ch);
    }
    let is_emoji_heavy = matches!(
        low.as_str(),
        "segoe ui emoji" | "apple color emoji" | "noto color emoji"
    );
    if is_emoji_heavy {
        return !ch.is_ascii() && !crate::font_stacks::is_cjk_or_hangul(ch);
    }
    true
}

pub(super) fn script_fallback_families_for_char(ch: char) -> &'static [&'static str] {
    match ch {
        '\u{AC00}'..='\u{D7AF}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' => {
            &["Malgun Gothic", "Noto Sans CJK KR", "NanumGothic"]
        }
        '\u{3000}'..='\u{30FF}'
        | '\u{31F0}'..='\u{31FF}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{FF00}'..='\u{FFEF}' => &[
            "Yu Gothic UI",
            "Microsoft YaHei UI",
            "Noto Sans CJK JP",
            "Noto Sans CJK KR",
            "Malgun Gothic",
        ],
        '\u{0590}'..='\u{06FF}'
        | '\u{0750}'..='\u{077F}'
        | '\u{FB50}'..='\u{FDFF}'
        | '\u{FE70}'..='\u{FEFF}' => &["Segoe UI", "Tahoma", "Arial", "DejaVu Sans"],
        '\u{0900}'..='\u{0DFF}' => &["Nirmala UI", "Noto Sans"],
        '\u{0E00}'..='\u{0E7F}' => &["Leelawadee UI", "Tahoma", "Noto Sans Thai"],
        _ if !ch.is_ascii() => &[
            "Segoe UI Symbol",
            "Segoe UI Emoji",
            "Noto Color Emoji",
            "Segoe UI",
            "DejaVu Sans",
        ],
        _ => &[],
    }
}

impl FontContext {
    pub(crate) fn new_empty() -> Self {
        Self::from_font_system_with_flag(
            FontSystem::new_with_locale_and_db("en-US".to_owned(), fontdb::Database::new()),
            true,
            Vec::new(),
        )
    }

    pub(crate) fn new() -> Self {
        #[cfg(feature = "system-fonts")]
        {
            match crate::shared_font_policy() {
                crate::SystemFontPolicy::None => Self::new_empty(),
                crate::SystemFontPolicy::CoreSelective => Self::new_system(false),
                crate::SystemFontPolicy::FullSystem => Self::new_system(true),
            }
        }
        #[cfg(not(feature = "system-fonts"))]
        {
            Self::new_empty()
        }
    }

    #[cfg(feature = "system-fonts")]
    fn new_system(full_system: bool) -> Self {
        #[cfg(target_os = "windows")]
        {
            let (db, loaded_all, deferred_paths) =
                crate::windows_font_loader::load_core_windows_font_db(full_system);
            Self::from_font_system_with_flag(
                FontSystem::new_with_locale_and_db("en-US".to_owned(), db),
                loaded_all,
                deferred_paths,
            )
        }
        #[cfg(all(
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        {
            let (db, loaded_all, deferred_paths) =
                crate::linux_font_loader::load_core_linux_font_db(full_system);
            Self::from_font_system_with_flag(
                FontSystem::new_with_locale_and_db("en-US".to_owned(), db),
                loaded_all,
                deferred_paths,
            )
        }
        #[cfg(all(
            not(target_os = "windows"),
            not(all(
                unix,
                not(any(target_os = "macos", target_os = "ios", target_os = "android"))
            ))
        ))]
        {
            let _ = full_system;
            Self::from_font_system_with_flag(FontSystem::new(), true, Vec::new())
        }
    }

    #[cfg(feature = "system-fonts")]
    pub(crate) fn new_from_dirs(dirs: &[&Path]) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let mut db = fontdb::Database::new();
        #[cfg(target_arch = "wasm32")]
        let db = fontdb::Database::new();
        #[cfg(not(target_arch = "wasm32"))]
        for dir in dirs {
            db.load_fonts_dir(dir);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = dirs;
        Self::from_font_system_with_flag(
            FontSystem::new_with_locale_and_db("en-US".to_owned(), db),
            true,
            Vec::new(),
        )
    }

    pub(crate) fn load_font_bytes(&mut self, bytes: Arc<[u8]>) -> usize {
        let before = self.font_system.db().faces().count();
        self.font_system
            .db_mut()
            .load_font_source(fontdb::Source::Binary(Arc::new(bytes)));
        let added = self.font_system.db().faces().count().saturating_sub(before);
        if added > 0 {
            self.system_families = index_system_families(&self.font_system);
            self.missing_chars.clear();
            self.epoch_tracker.reset_flags();
            self.bump_font_face_epoch(self.is_shared);
        }
        added
    }

    pub(crate) fn from_font_system_with_flag(
        mut font_system: FontSystem,
        remaining_system_fonts_loaded: bool,
        deferred_font_paths: Vec<PathBuf>,
    ) -> Self {
        #[cfg(not(feature = "system-fonts"))]
        drop(deferred_font_paths);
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
            is_shared: false,
            remaining_system_fonts_loaded,
            #[cfg(feature = "system-fonts")]
            deferred_font_paths,
            #[cfg(feature = "system-fonts")]
            checked_deferred_families: HashSet::new(),
            #[cfg(feature = "system-fonts")]
            checked_deferred_order: std::collections::VecDeque::new(),
            pending_cold_families: Vec::new(),
            missing_chars: HashSet::new(),
            epoch_tracker: DeferredEpochTracker::default(),
            swash_rasterize_ops: 0,
            glyph_bitmap_cache: crate::cache::BoundedLruCache::with_capacity(
                super::GLYPH_BITMAP_CACHE_CAPACITY,
            ),
            glyph_metrics_cache: crate::cache::BoundedLruCache::with_capacity(
                super::GLYPH_METRICS_CACHE_CAPACITY,
            ),
        }
    }

    pub(crate) fn maybe_reset_swash_cache_cold(&mut self, _permit: &crate::ColdPermit) {
        if self.swash_rasterize_ops >= MAX_SWASH_RASTERIZE_OPS_BEFORE_RESET {
            self.swash_cache = SwashCache::new();
            self.swash_rasterize_ops = 0;
        }
    }

    pub(super) fn has_matching_face_loaded(
        &self,
        family_name: &str,
        req_weight: u16,
        italic: bool,
    ) -> bool {
        let low = family_name.to_ascii_lowercase();
        let req_w = crate::cache::normalize_font_weight(req_weight);
        if self.custom_faces.iter().any(|rf| {
            rf.family_lower == low
                && (!matches!(rf.slope, FontStyleSlope::Normal)) == italic
                && rf.weight_distance(req_w) == 0
        }) {
            return true;
        }
        self.system_families.get(&low).is_some_and(|entries| {
            entries.iter().any(|e| {
                let got_italic = e.db_style != Style::Normal;
                got_italic == italic && (e.maybe_variable || e.db_weight == req_w)
            })
        })
    }

    fn bump_font_face_epoch(&mut self, force_shared: bool) {
        self.font_face_epoch = self.font_face_epoch.wrapping_add(1);
        if self.is_shared || force_shared {
            SHARED_FONT_FACE_EPOCH.fetch_add(1, Ordering::Release);
        }
    }

    #[cfg(feature = "system-fonts")]
    fn finalize_deferred_family_load(&mut self, prev_faces: &HashSet<cosmic_text::fontdb::ID>) {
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
        if self.epoch_tracker.needs_epoch_bump(&new_faces) || resolved_missing {
            self.missing_chars.clear();
            self.epoch_tracker.reset_flags();
            for (_, fams) in &new_faces {
                for f in fams {
                    self.epoch_tracker.failed_families.remove(f);
                }
            }
            self.bump_font_face_epoch(false);
        } else if !self.remaining_system_fonts_loaded
            && !self.deferred_font_paths.is_empty()
            && missing_snapshot.iter().any(|c| !c.is_ascii())
        {
            self.queue_cold_family(REMAINING_SYSTEM_FONTS_TOKEN);
        }
    }

    pub(super) fn has_deferred_font_paths(&self) -> bool {
        #[cfg(feature = "system-fonts")]
        {
            !self.deferred_font_paths.is_empty()
        }
        #[cfg(not(feature = "system-fonts"))]
        {
            false
        }
    }

    pub(super) fn has_matching_deferred_family(&self, family_name: &str) -> bool {
        #[cfg(feature = "system-fonts")]
        {
            crate::font_presets::has_matching_deferred_family_file(
                &self.deferred_font_paths,
                family_name,
            )
        }
        #[cfg(not(feature = "system-fonts"))]
        {
            let _ = family_name;
            false
        }
    }

    pub(crate) fn try_load_deferred_family(
        &mut self,
        family_name: &str,
        _permit: &crate::ColdPermit,
    ) -> bool {
        #[cfg(not(feature = "system-fonts"))]
        {
            let _ = family_name;
            false
        }
        #[cfg(feature = "system-fonts")]
        {
            if family_name == REMAINING_SYSTEM_FONTS_TOKEN {
                return self.ensure_remaining_system_fonts(_permit);
            }
            if self.remaining_system_fonts_loaded || self.deferred_font_paths.is_empty() {
                return false;
            }
            let low = family_name.to_ascii_lowercase();
            if self.checked_deferred_families.contains(&low) {
                return false;
            }
            if self.checked_deferred_families.len() >= 512 {
                for _ in 0..256 {
                    if let Some(old) = self.checked_deferred_order.pop_front() {
                        self.checked_deferred_families.remove(&old);
                    }
                }
            }
            self.checked_deferred_families.insert(low.clone());
            self.checked_deferred_order.push_back(low.clone());
            let prev_faces: HashSet<cosmic_text::fontdb::ID> =
                self.font_system.db().faces().map(|f| f.id).collect();
            let loaded = load_matching_deferred_family_files(
                self.font_system.db_mut(),
                &mut self.deferred_font_paths,
                family_name,
            );
            if loaded {
                purge_symbol_and_dingbat_faces(&mut self.font_system);
                let added = self
                    .font_system
                    .db()
                    .faces()
                    .any(|f| !prev_faces.contains(&f.id));
                if added {
                    crate::hot_path_counters::record_font_load();
                    self.system_families = index_system_families(&self.font_system);
                    self.finalize_deferred_family_load(&prev_faces);
                    return true;
                }
            }
            self.epoch_tracker.record_failed_family(low);
            if !self.remaining_system_fonts_loaded
                && !self.deferred_font_paths.is_empty()
                && self.missing_chars.iter().any(|c| !c.is_ascii())
            {
                let _ = self.queue_cold_family(REMAINING_SYSTEM_FONTS_TOKEN);
            }
            false
        }
    }

    pub(crate) fn ensure_remaining_system_fonts(&mut self, _permit: &crate::ColdPermit) -> bool {
        #[cfg(not(feature = "system-fonts"))]
        {
            false
        }
        #[cfg(feature = "system-fonts")]
        {
            if self.remaining_system_fonts_loaded {
                return false;
            }
            if self.deferred_font_paths.is_empty() {
                self.remaining_system_fonts_loaded = true;
                self.checked_deferred_families.clear();
                self.checked_deferred_order.clear();
                self.missing_chars.clear();
                self.epoch_tracker.clear_all();
                return false;
            }
            let take = self
                .deferred_font_paths
                .len()
                .min(MAX_DEFERRED_FONT_FILES_PER_STEP);
            let batch: Vec<PathBuf> = self.deferred_font_paths.drain(..take).collect();
            let prev_faces: HashSet<cosmic_text::fontdb::ID> =
                self.font_system.db().faces().map(|f| f.id).collect();
            let before_faces = prev_faces.len();
            crate::hot_path_counters::record_font_load();
            let db = self.font_system.db_mut();
            for path in batch {
                drop(db.load_font_file(&path));
            }
            purge_symbol_and_dingbat_faces(&mut self.font_system);
            let added = self.font_system.db().faces().count() > before_faces;
            if added {
                self.system_families = index_system_families(&self.font_system);
                self.bump_font_face_epoch(false);
            }
            if self.deferred_font_paths.is_empty() {
                self.remaining_system_fonts_loaded = true;
                self.checked_deferred_families.clear();
                self.checked_deferred_order.clear();
                self.missing_chars.clear();
                self.epoch_tracker.clear_all();
            } else {
                let new_face_ids: Vec<cosmic_text::fontdb::ID> = self
                    .font_system
                    .db()
                    .faces()
                    .filter(|f| !prev_faces.contains(&f.id))
                    .map(|f| f.id)
                    .collect();
                if !new_face_ids.is_empty() && !self.missing_chars.is_empty() {
                    let missing: Vec<char> = self.missing_chars.iter().copied().collect();
                    let resolved: Vec<char> = missing
                        .into_iter()
                        .filter(|&ch| {
                            new_face_ids
                                .iter()
                                .any(|&fid| self.face_covers_char(fid, ch))
                        })
                        .collect();
                    for ch in resolved {
                        self.missing_chars.remove(&ch);
                    }
                }
                if !self.missing_chars.is_empty() {
                    let _ = self.queue_cold_family(REMAINING_SYSTEM_FONTS_TOKEN);
                }
            }
            added
        }
    }

    pub(crate) fn register_font_faces_internal(
        &mut self,
        rules: &[FontFaceRule],
        is_shared: bool,
        policy: crate::FontLoadPolicy<'_>,
    ) -> bool {
        if rules.is_empty() {
            return false;
        }
        for rule in rules {
            for src in &rule.sources {
                if let krui_style::FontFaceSource::Local(name) = src {
                    match policy {
                        crate::FontLoadPolicy::NoLoad => {
                            let _ = self.queue_cold_family(name);
                        }
                        crate::FontLoadPolicy::Load(permit) => {
                            let _ = self.try_load_deferred_family(name, permit);
                        }
                    }
                }
            }
        }
        let changed = register_font_face_rules(
            &mut self.font_system,
            &mut self.face_meta_cache,
            &mut self.custom_faces,
            rules,
        );
        if changed {
            self.missing_chars.clear();
            self.epoch_tracker.reset_flags();
            self.bump_font_face_epoch(is_shared);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    #[cfg(feature = "system-fonts")]
    #[test]
    fn resolve_char_face_caches_missing_glyph_without_loading_all_system_fonts() {
        let db = super::fontdb::Database::new();
        let mut ctx = FontContext::from_font_system_with_flag(
            FontSystem::new_with_locale_and_db("en-US".to_owned(), db),
            false,
            vec![PathBuf::from("nonexistent_custom_font.ttf")],
        );
        let candidates = crate::font_presets::expand_stack_candidates(FontFamilyStack::FluentUI);
        assert!(
            ctx.resolve_char_face(
                &candidates,
                '\u{E999}',
                400,
                false,
                crate::FontLoadPolicy::NoLoad
            )
            .is_none()
        );
        assert!(!ctx.remaining_system_fonts_loaded);
        assert_eq!(ctx.deferred_font_paths.len(), 1);
        assert!(ctx.missing_chars.contains(&'\u{E999}'));
        assert!(
            ctx.resolve_char_face(
                &candidates,
                '\u{E999}',
                400,
                false,
                crate::FontLoadPolicy::NoLoad
            )
            .is_none()
        );
    }

    #[cfg(feature = "system-fonts")]
    #[test]
    fn match_system_face_does_not_read_unused_static_weights() {
        let mut ctx = FontContext::new();
        let before = ctx.face_meta_cache.len();
        drop(ctx.match_system_face("malgun gothic", Some('한'), 400, false));
        drop(ctx.match_system_face("segoe ui", Some('A'), 400, false));
        assert_eq!(ctx.face_meta_cache.len(), before);
    }

    #[cfg(feature = "system-fonts")]
    #[test]
    fn missing_glyph_in_one_family_does_not_poison_explicit_font_stack() {
        let mut ctx = FontContext::new();
        let none_stack = ["NoSuchFontFamilyForTest"];
        assert!(
            ctx.resolve_char_face(&none_stack, 'A', 400, false, crate::FontLoadPolicy::NoLoad)
                .is_none()
        );
        assert!(ctx.missing_chars.contains(&'A'));

        let segoe_or_dejavu = [
            "Segoe UI",
            "DejaVu Sans",
            "Liberation Sans",
            "Noto Sans",
            "Arial",
        ];
        let found = ctx.resolve_char_face(
            &segoe_or_dejavu,
            'A',
            400,
            false,
            crate::FontLoadPolicy::NoLoad,
        );
        assert!(
            found.is_some(),
            "explicit candidate fonts must still resolve `'A'` even after `missing_chars` recorded it from a narrower stack"
        );
    }

    #[cfg(feature = "system-fonts")]
    #[test]
    fn ascii_shaping_does_not_materialize_cjk_or_emoji_font_bytes() {
        let mut ctx = FontContext::new();
        let span = [crate::font_stacks::SanitizedRichSpan {
            text: "Hello KRui 123".to_owned(),
            font_weight: 400,
            italic: false,
            font_family: FontFamilyStack::FluentUI,
            color: None,
            variations: krui_style::FontVariationList::EMPTY,
        }];
        let cfg = crate::line_layout::LineLayoutConfig::from_style(
            &krui_style::TextStyle::default(),
            None,
            krui_style::TextAlign::Left,
        );
        drop(crate::build_shaped_layout(
            &mut ctx,
            &span,
            span[0].text.clone(),
            cfg,
            1.0,
            true,
        ));
        let is_heavy = |fam: &str| {
            let low = fam.to_ascii_lowercase();
            low.contains("malgun")
                || low.contains("yu gothic")
                || low.contains("yahei")
                || low.contains("noto sans cjk")
                || low.contains("emoji")
                || low.contains("seguiemj")
                || low.contains("seguisym")
        };
        for &id in ctx
            .face_meta_cache
            .keys()
            .chain(ctx.cmap_cache.keys().map(|(id, _)| id))
        {
            let Some(face) = ctx.font_system.db().face(id) else {
                panic!("cached face id {id:?} missing from fontdb");
            };
            for (name, _) in &face.families {
                assert!(
                    !is_heavy(name),
                    "ASCII shaping unexpectedly materialized CJK/emoji face: {name}"
                );
            }
        }
    }

    #[test]
    fn has_matching_face_loaded_requires_exact_static_weight_and_italic() {
        let mut ctx = FontContext::from_font_system_with_flag(
            FontSystem::new_with_locale_and_db("en-US".to_owned(), super::fontdb::Database::new()),
            false,
            Vec::new(),
        );
        ctx.system_families.insert(
            "segoe ui".to_owned(),
            vec![
                SystemFaceEntry {
                    face_id: super::fontdb::ID::dummy(),
                    family_name: Arc::from("Segoe UI"),
                    db_weight: 400,
                    db_style: Style::Normal,
                    maybe_variable: false,
                },
                SystemFaceEntry {
                    face_id: super::fontdb::ID::dummy(),
                    family_name: Arc::from("Segoe UI"),
                    db_weight: 700,
                    db_style: Style::Normal,
                    maybe_variable: false,
                },
            ],
        );

        assert!(ctx.has_matching_face_loaded("Segoe UI", 400, false));
        assert!(ctx.has_matching_face_loaded("Segoe UI", 700, false));
        assert!(!ctx.has_matching_face_loaded("Segoe UI", 600, false));
        assert!(!ctx.has_matching_face_loaded("Segoe UI", 300, false));
        assert!(!ctx.has_matching_face_loaded("Segoe UI", 700, true));

        ctx.system_families.insert(
            "segoe ui variable".to_owned(),
            vec![SystemFaceEntry {
                face_id: super::fontdb::ID::dummy(),
                family_name: Arc::from("Segoe UI Variable"),
                db_weight: 400,
                db_style: Style::Normal,
                maybe_variable: true,
            }],
        );
        assert!(ctx.has_matching_face_loaded("Segoe UI Variable", 600, false));
        assert!(!ctx.has_matching_face_loaded("Segoe UI Variable", 600, true));
    }

    #[cfg(feature = "system-fonts")]
    #[test]
    fn deferred_font_load_bumps_epoch_only_when_resolving_missing_or_fallback() {
        let mut sys = FontContext::new();
        let candidates: Vec<(super::fontdb::ID, PathBuf, String)> = sys
            .font_system
            .db()
            .faces()
            .filter_map(|f| {
                let super::fontdb::Source::File(p) = &f.source else {
                    return None;
                };
                let (fam, _) = f.families.first()?;
                Some((f.id, p.clone(), fam.clone()))
            })
            .collect();
        let (_, path, fam) = candidates
            .into_iter()
            .find(|(fid, p, fam)| {
                let mut probe_db = super::fontdb::Database::new();
                let mut probe_pending = vec![p.clone()];
                super::load_matching_deferred_family_files(&mut probe_db, &mut probe_pending, fam)
                    && sys.face_covers_char(*fid, 'A')
            })
            .expect("expected a file-backed font face covering 'A'");

        let mut missing_ctx = FontContext::from_font_system_with_flag(
            FontSystem::new_with_locale_and_db("en-US".to_owned(), super::fontdb::Database::new()),
            false,
            vec![path.clone()],
        );
        assert!(
            missing_ctx
                .resolve_char_face(
                    &["NoSuchFamily"],
                    'A',
                    400,
                    false,
                    crate::FontLoadPolicy::NoLoad
                )
                .is_none()
        );
        assert!(missing_ctx.missing_chars.contains(&'A'));
        let permit = crate::ColdPermit::new_internal();
        assert!(missing_ctx.try_load_deferred_family(&fam, &permit));
        assert_eq!(missing_ctx.font_face_epoch, 1);
        assert!(missing_ctx.missing_chars.is_empty());

        let mut clean_ctx = FontContext::from_font_system_with_flag(
            FontSystem::new_with_locale_and_db("en-US".to_owned(), super::fontdb::Database::new()),
            false,
            vec![path],
        );
        assert!(clean_ctx.try_load_deferred_family(&fam, &permit));
        assert_eq!(clean_ctx.font_face_epoch, 0);
    }
}
