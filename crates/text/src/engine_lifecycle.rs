//! [`TextEngine`] constructors, cache management, shaping, measurement, and layout assembly.

use crate::cache::{BoundedLruCache, SingleTextKeyFields};
use crate::font_metrics::{LineEdgeRole, compute_w3c_line_box};
use crate::font_stacks::{FontContext, SHARED_FONT_FACE_EPOCH, SanitizedRichSpan};
use crate::line_layout::LineLayoutConfig;
use crate::shaping_cache::LayoutResolveQuery;
use crate::{
    DEFAULT_TEXT_CACHE_CAPACITY, FontBackend, ShapedTextLayout, TextEngine, TextPerfCounters,
    build_shaped_layout, text_wrap_ellipsis, with_shared_fonts,
};
use krui_style::{FontFaceRule, TextAlign, TextStyle};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEngine {
    fn compute_measure_l1_cap(cap: usize) -> usize {
        if cap >= DEFAULT_TEXT_CACHE_CAPACITY {
            cap.max(8_192)
        } else {
            cap
        }
    }

    fn build_with_backend(backend: FontBackend, capacity: usize) -> Self {
        let cap = capacity.max(1);
        let measure_l1_cap = Self::compute_measure_l1_cap(cap);
        Self {
            backend,
            shaping_cache: BoundedLruCache::with_capacity(cap),
            measure_l1_cache: BoundedLruCache::with_capacity(measure_l1_cap),
            layout_cache: BoundedLruCache::with_capacity(cap),
            measure_cache: BoundedLruCache::with_capacity(cap),
            ellipsis_cache: BoundedLruCache::with_capacity(64),
            deferred_glyph_bitmaps: false,
            perf: TextPerfCounters::default(),
        }
    }

    /// Initializes `TextEngine` backed by the process-wide shared `FontSystem` and `ScaleContext` pool.
    pub fn new() -> Self {
        Self::with_cache_capacity(DEFAULT_TEXT_CACHE_CAPACITY)
    }

    /// Initializes `TextEngine` with a custom L1/L2 cache entry capacity.
    pub fn with_cache_capacity(capacity: usize) -> Self {
        Self::build_with_backend(FontBackend::Shared, capacity)
    }

    /// Initializes `TextEngine` owning an isolated `FontSystem` and `ScaleContext` without global lock contention.
    pub fn new_isolated() -> Self {
        Self::build_with_backend(
            FontBackend::Isolated(Mutex::new(Box::new(FontContext::new()))),
            DEFAULT_TEXT_CACHE_CAPACITY,
        )
    }

    /// Initializes an isolated Sans-IO `TextEngine` with an empty font database.
    pub fn new_isolated_empty() -> Self {
        Self::build_with_backend(
            FontBackend::Isolated(Mutex::new(Box::new(FontContext::new_empty()))),
            DEFAULT_TEXT_CACHE_CAPACITY,
        )
    }

    /// Initializes an isolated `TextEngine` loading only fonts found inside `dirs` (embedded/Pi deployments).
    #[cfg(feature = "system-fonts")]
    pub fn new_isolated_with_font_dirs(dirs: &[&std::path::Path]) -> Self {
        Self::build_with_backend(
            FontBackend::Isolated(Mutex::new(Box::new(FontContext::new_from_dirs(dirs)))),
            DEFAULT_TEXT_CACHE_CAPACITY,
        )
    }

    /// Loads encoded font bytes (`TTF`/`OTF`/`TTC`) into this engine's font database
    /// and clears shaping caches when at least one new face is added.
    pub fn load_font_bytes(&mut self, bytes: Arc<[u8]>) -> usize {
        let added = self.with_font_context(|ctx| ctx.load_font_bytes(bytes));
        if added > 0 {
            self.shaping_cache.clear();
            self.measure_l1_cache.clear();
            self.layout_cache.clear();
            self.measure_cache.clear();
            self.ellipsis_cache.clear();
        }
        added
    }

    /// Resizes shaping, layout, and measurement LRU cache capacities cleanly, evicting excess entries.
    pub fn set_cache_capacity(&mut self, capacity: usize) {
        let cap = capacity.max(1);
        self.shaping_cache.set_capacity(cap);
        self.measure_l1_cache
            .set_capacity(Self::compute_measure_l1_cap(cap));
        self.layout_cache.set_capacity(cap);
        self.measure_cache.set_capacity(cap);
    }

    /// Shrinks transient caches down to a warm active floor (Invariant I13) while keeping
    /// recent shaping/layout entries ready for instant return after idle periods.
    pub fn trim_idle_caches(&mut self) {
        self.shaping_cache.trim_to_warm_floor();
        self.measure_l1_cache.trim_to_warm_floor();
        self.layout_cache.trim_to_warm_floor();
        self.measure_cache.trim_to_warm_floor();
        self.ellipsis_cache.clear_and_shrink();
        let permit = crate::ColdPermit::new_internal();
        self.with_font_context(|ctx| {
            ctx.trim_idle_caches();
            ctx.maybe_reset_swash_cache_cold(&permit);
        });
    }

    /// Drains deferred font family names queued during hot `NoLoad` shaping passes.
    pub fn drain_pending_font_loads(&mut self) -> Vec<String> {
        self.with_font_context(FontContext::drain_pending_cold_families)
    }

    /// Loads one deferred font family on the cold lane using `permit`, clearing shaping caches on success.
    pub fn load_deferred_family(&mut self, permit: &crate::ColdPermit, family: &str) -> bool {
        let loaded = self.with_font_context(|ctx| ctx.try_load_deferred_family(family, permit));
        if loaded {
            self.shaping_cache.clear();
            self.measure_l1_cache.clear();
            self.layout_cache.clear();
            self.measure_cache.clear();
            self.ellipsis_cache.clear();
        }
        loaded
    }

    /// Prewarms locale fallback font families on the cold lane using `permit`.
    pub fn prewarm_locale_fonts(&mut self, permit: &crate::ColdPermit, locale: &str) -> usize {
        let loaded = self.with_font_context(|ctx| ctx.prewarm_locale_families(permit, locale));
        if loaded > 0 {
            self.shaping_cache.clear();
            self.measure_l1_cache.clear();
            self.layout_cache.clear();
            self.measure_cache.clear();
            self.ellipsis_cache.clear();
        }
        loaded
    }

    /// Toggles geometry-only deferred glyph output (shared-font engines only).
    /// Clears shaped layout caches when toggled so deferred and eager entries never mix.
    pub fn set_deferred_glyph_bitmaps(&mut self, enabled: bool) {
        if self.deferred_glyph_bitmaps != enabled {
            self.deferred_glyph_bitmaps = enabled;
            self.shaping_cache.clear();
            self.layout_cache.clear();
            self.ellipsis_cache.clear();
        }
    }

    pub(crate) const fn uses_deferred_glyphs(&self) -> bool {
        self.deferred_glyph_bitmaps && matches!(self.backend, FontBackend::Shared)
    }

    /// Returns `true` if this `TextEngine` owns an isolated `FontSystem` (`new_isolated()`).
    pub const fn is_isolated(&self) -> bool {
        matches!(self.backend, FontBackend::Isolated(_))
    }

    /// Returns L1/L2 shaping performance counters (`shape_calls`, `wrap_calls`, hits).
    pub const fn perf_counters(&self) -> TextPerfCounters {
        self.perf
    }

    /// Resets L1/L2 shaping performance counters to zero.
    pub fn reset_perf_counters(&mut self) {
        self.perf = TextPerfCounters::default();
    }

    /// Returns the number of cached shaped text layouts in this `TextEngine`.
    pub fn cached_layout_count(&self) -> usize {
        self.layout_cache.len()
    }

    /// Returns the number of resolved font stacks currently cached in the backing `FontContext`.
    pub fn resolved_font_stack_count(&mut self) -> usize {
        self.with_font_context(|ctx| ctx.resolved_stacks.len())
    }

    /// Registers CSS `@font-face` rules idempotently into the backing font database.
    pub fn register_font_faces(&mut self, rules: &[FontFaceRule]) -> bool {
        let is_shared = matches!(self.backend, FontBackend::Shared);
        self.with_font_context(|ctx| {
            ctx.register_font_faces_internal(rules, is_shared, crate::FontLoadPolicy::NoLoad)
        })
    }

    pub(crate) fn with_font_context<R>(&mut self, f: impl FnOnce(&mut FontContext) -> R) -> R {
        self.with_font_context_ref(f)
    }

    pub(crate) fn with_font_context_and_epoch<R>(
        &mut self,
        f: impl FnOnce(&mut FontContext) -> R,
    ) -> (R, u64) {
        self.with_font_context_ref(|ctx| {
            let out = f(ctx);
            (out, ctx.font_face_epoch)
        })
    }

    pub(crate) fn with_font_context_ref<R>(&self, f: impl FnOnce(&mut FontContext) -> R) -> R {
        match &self.backend {
            FontBackend::Shared => with_shared_fonts(f),
            FontBackend::Isolated(ctx) => f(&mut ctx.lock().unwrap_or_else(|e| e.into_inner())),
        }
    }

    /// Returns the monotonic font-face epoch incremented when shared or isolated fonts load.
    #[must_use]
    pub fn font_face_epoch(&self) -> u64 {
        self.current_epoch()
    }

    /// Lock-free epoch lookup via `AtomicU64` on shared engines.
    pub(crate) fn current_epoch(&self) -> u64 {
        match &self.backend {
            FontBackend::Shared => SHARED_FONT_FACE_EPOCH.load(Ordering::Acquire),
            FontBackend::Isolated(ctx) => {
                ctx.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .font_face_epoch
            }
        }
    }

    /// Computes the exact W3C strut line-box height for an empty control (`<input>` / `<button>`)
    /// without mutating caches or performance counters.
    pub fn measure_empty_line_height_readonly(&self, style: &TextStyle) -> f32 {
        let safe_fs = crate::cache::sanitize_font_size(style.font_size);
        self.with_font_context_ref(|ctx| {
            let (_, strut_meta) = ctx.resolve_strut(
                style.font_family,
                style.font_weight,
                style.italic,
                crate::FontLoadPolicy::NoLoad,
            );
            compute_w3c_line_box(
                &strut_meta,
                safe_fs,
                style.line_height,
                style.text_box_trim,
                style.text_box_edge,
                LineEdgeRole::Single,
            )
            .line_height
            .ceil()
        })
    }

    /// Computes the exact W3C strut line-box height for an empty control (`<input>` / `<button>`).
    pub fn measure_empty_line_height(&mut self, style: &TextStyle) -> f32 {
        self.measure_empty_line_height_readonly(style)
    }

    /// Shapes `raw_text` without glyph rasterization using full [`TextStyle`] (`LineHeight`, `TextBoxTrim`, `fvar`).
    pub fn measure_styled_text(
        &mut self,
        raw_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
    ) -> (f32, f32) {
        let max_width = crate::cache::sanitize_max_width(max_width);
        let clean_text =
            text_wrap_ellipsis::sanitize_and_normalize_cow(raw_text, style.white_space);
        if clean_text.is_empty() {
            return (0.0, 0.0);
        }
        let eff_align = if max_width.is_some() {
            style.text_align
        } else {
            TextAlign::Left
        };
        let epoch = self.current_epoch();
        let fields = SingleTextKeyFields::from_text_style(style, max_width, eff_align, 1.0, epoch);
        let hash = fields.hash_single(&clean_text);
        if let Some(cached) = self
            .measure_cache
            .get_and_touch_by_hash(hash, |k| fields.matches_key(&clean_text, k))
        {
            self.perf.l2_hits += 1;
            return cached;
        }
        if let Some(w) = max_width
            && let Some(cached) = self.peek_unwrapped_measure(&clean_text, style, epoch, w)
        {
            self.perf.l1_hits += 1;
            return cached;
        }
        if let Some(shaped) = self
            .layout_cache
            .peek_by_hash(hash, |k| fields.matches_key(&clean_text, k))
        {
            self.perf.l2_hits += 1;
            return (shaped.measured_width.ceil(), shaped.measured_height.ceil());
        }
        let ((mw, mh), is_unwrapped, post_epoch) =
            self.measure_styled_metrics(&clean_text, style, max_width, epoch);
        let mut fields = fields;
        fields.font_face_epoch = post_epoch;
        let result = (mw.ceil(), mh.ceil());
        if max_width.is_none() {
            self.measure_cache
                .insert(fields.into_owned(clean_text.into_owned()), result);
        } else if is_unwrapped && result.0 > 0.0 && max_width.is_some_and(|w| result.0 <= w) {
            let un_fields =
                SingleTextKeyFields::from_text_style(style, None, TextAlign::Left, 1.0, post_epoch);
            self.measure_cache
                .insert(un_fields.into_owned(clean_text.into_owned()), result);
        } else {
            self.measure_cache
                .insert(fields.into_owned(clean_text.into_owned()), result);
        }
        result
    }

    fn peek_unwrapped_measure(
        &mut self,
        clean_text: &str,
        style: &TextStyle,
        epoch: u64,
        max_w: f32,
    ) -> Option<(f32, f32)> {
        let fields = SingleTextKeyFields::from_text_style(style, None, TextAlign::Left, 1.0, epoch);
        let hash = fields.hash_single(clean_text);
        let cached = self
            .measure_cache
            .get_and_touch_by_hash(hash, |k| fields.matches_key(clean_text, k))?;
        (cached.0 <= max_w).then_some(cached)
    }

    /// Shapes and rasterizes `raw_text` using full [`TextStyle`], returning a shared handle to the cached layout.
    pub fn shape_styled_text_shared(
        &mut self,
        raw_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        scale_factor: f32,
    ) -> Arc<ShapedTextLayout> {
        self.shape_styled_text_shared_with_epoch(raw_text, style, max_width, scale_factor)
            .0
    }

    /// Shapes and rasterizes `raw_text`, returning the cached layout together with the
    /// authoritative font-face epoch captured while holding the font context lock.
    pub fn shape_styled_text_shared_with_epoch(
        &mut self,
        raw_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        scale_factor: f32,
    ) -> (Arc<ShapedTextLayout>, u64) {
        let max_width = crate::cache::sanitize_max_width(max_width);
        let scale = crate::cache::sanitize_scale(scale_factor);
        let clean_text =
            text_wrap_ellipsis::sanitize_and_normalize_cow(raw_text, style.white_space);
        let eff_align = if max_width.is_some() {
            style.text_align
        } else {
            TextAlign::Left
        };
        let epoch = self.current_epoch();
        let fields =
            SingleTextKeyFields::from_text_style(style, max_width, eff_align, scale, epoch);
        let hash = fields.hash_single(&clean_text);
        if let Some(cached) = self
            .layout_cache
            .get_and_touch_by_hash(hash, |k| fields.matches_key(&clean_text, k))
        {
            self.perf.l2_hits += 1;
            return (cached, epoch);
        }
        let owned_text = clean_text.into_owned();
        let (layout, post_epoch) = self.resolve_styled_layout(
            &owned_text,
            style,
            LayoutResolveQuery {
                max_width,
                eff_align,
                scale,
                epoch,
            },
        );
        let result = Arc::new(layout);
        let mut fields = fields;
        fields.font_face_epoch = post_epoch;
        self.layout_cache
            .insert(fields.into_owned(owned_text), Arc::clone(&result));
        (result, post_epoch)
    }

    /// Read-only variant of [`Self::shape_styled_text_shared`] that peeks L2 cache without
    /// mutating LRU order, cache contents, or performance counters.
    pub fn shape_styled_text_readonly(
        &self,
        raw_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        scale_factor: f32,
    ) -> Arc<ShapedTextLayout> {
        let max_width = crate::cache::sanitize_max_width(max_width);
        let scale = crate::cache::sanitize_scale(scale_factor);
        let clean_text =
            text_wrap_ellipsis::sanitize_and_normalize_cow(raw_text, style.white_space);
        let eff_align = if max_width.is_some() {
            style.text_align
        } else {
            TextAlign::Left
        };
        let epoch = self.current_epoch();
        let fields =
            SingleTextKeyFields::from_text_style(style, max_width, eff_align, scale, epoch);
        let hash = fields.hash_single(&clean_text);
        if let Some(cached) = self
            .layout_cache
            .peek_by_hash(hash, |k| fields.matches_key(&clean_text, k))
        {
            return Arc::clone(cached);
        }
        let owned_text = clean_text.into_owned();
        let spans = [SanitizedRichSpan {
            text: owned_text.clone(),
            font_weight: style.font_weight,
            italic: style.italic,
            font_family: style.font_family,
            color: None,
            variations: style.variations,
        }];
        let cfg = LineLayoutConfig::from_style(style, max_width, eff_align);
        let deferred = self.uses_deferred_glyphs();
        Arc::new(self.with_font_context_ref(|ctx| {
            build_shaped_layout(ctx, &spans, owned_text, cfg, scale, deferred)
        }))
    }

    /// Shapes and rasterizes `raw_text` using full [`TextStyle`] (`LineHeight`, `TextBoxTrim`, `fvar`, `TextAlign`).
    pub fn shape_styled_text(
        &mut self,
        raw_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        scale_factor: f32,
    ) -> ShapedTextLayout {
        (*self.shape_styled_text_shared(raw_text, style, max_width, scale_factor)).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_empty_engine_rejects_bad_font_bytes_and_shapes_fallback() {
        let mut engine = TextEngine::new_isolated_empty();
        assert_eq!(
            engine.load_font_bytes(Arc::from(b"not-a-font".as_slice())),
            0
        );
        let style = TextStyle::default();
        let (mw, mh) = engine.measure_styled_text("KRui", &style, None);
        assert!(mw.is_finite() && mw > 0.0 && mh.is_finite() && mh > 0.0);
        let shaped = engine.shape_styled_text("KRui", &style, None, 1.0);
        assert!(shaped.measured_width.is_finite() && shaped.measured_width > 0.0);

        #[cfg(feature = "system-fonts")]
        {
            let sys = FontContext::new();
            let sample_path = sys.font_system.db().faces().find_map(|f| match &f.source {
                cosmic_text::fontdb::Source::File(p) => Some(p.clone()),
                _ => None,
            });
            if let Some(path) = sample_path
                && let Ok(bytes) = std::fs::read(&path)
            {
                assert!(engine.load_font_bytes(Arc::from(bytes)) >= 1);
            }
        }
    }

    #[cfg(feature = "system-fonts")]
    #[test]
    fn strut_fallback_and_symbol_purge_guard_epoch_and_return() {
        let sys = FontContext::new();
        let (path, fam) = sys
            .font_system
            .db()
            .faces()
            .find_map(|f| {
                let cosmic_text::fontdb::Source::File(p) = &f.source else {
                    return None;
                };
                let (fam, _) = f.families.first()?;
                let mut probe = cosmic_text::fontdb::Database::new();
                let mut pend = vec![p.clone()];
                crate::font_presets::load_matching_deferred_family_files(&mut probe, &mut pend, fam)
                    .then(|| (p.clone(), fam.clone()))
            })
            .expect("file-backed font");
        let mut fb_db = cosmic_text::fontdb::Database::new();
        drop(fb_db.load_font_file(&path));
        let mut ctx = FontContext::from_font_system_with_flag(
            cosmic_text::FontSystem::new_with_locale_and_db("en-US".to_owned(), fb_db),
            false,
            vec![path],
        );
        ctx.is_shared = true;
        let stack =
            krui_style::FontFamilyStack::intern_custom(&["DeferredMissingPrimary", fam.as_str()]);
        drop(ctx.resolve_strut(stack, 400, false, crate::FontLoadPolicy::NoLoad));
        let before = crate::font_stacks::SHARED_FONT_FACE_EPOCH.load(Ordering::Acquire);
        let permit = crate::ColdPermit::new_internal();
        assert!(ctx.try_load_deferred_family(&fam, &permit));
        assert_eq!(ctx.font_face_epoch, 1);
        assert!(crate::font_stacks::SHARED_FONT_FACE_EPOCH.load(Ordering::Acquire) > before);
        let sym = sys.font_system.db().faces().find_map(|f| {
            let cosmic_text::fontdb::Source::File(p) = &f.source else {
                return None;
            };
            let s = p.file_stem()?.to_string_lossy().to_ascii_lowercase();
            ((s == "segoeuisymbol" || s == "wingding") && !f.families.is_empty())
                .then(|| (p.clone(), f.families[0].0.clone()))
        });
        if let Some((sp, sf)) = sym {
            let mut sctx = FontContext::from_font_system_with_flag(
                cosmic_text::FontSystem::new_with_locale_and_db(
                    "en-US".to_owned(),
                    cosmic_text::fontdb::Database::new(),
                ),
                false,
                vec![sp],
            );
            assert!(!sctx.try_load_deferred_family(&sf, &permit));
            assert_eq!(sctx.font_face_epoch, 0);
        }
    }
}
