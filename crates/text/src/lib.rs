//! # `krui-text`
//! Full CJK (Korean 한글), RTL, Color Emoji (`RGBA8`), OpenType `fvar` variable axes,
//! `@font-face` rules, W3C `line-height` + `text-box-trim`, and grapheme-aware IME geometry.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod arithmetic_wrap;
mod cache;
/// Reusable grapheme-aware single-line and multiline editing buffer and IME visual geometry.
pub mod editor;
mod fallback;
mod font_metrics;
mod font_presets;
mod font_stacks;
mod font_var_raster;
mod grapheme_nav;
mod ime_geometry;
mod layout_types;
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
mod linux_font_loader;
mod lru;
mod rasterize;
mod rich_paragraph;
mod shaping_cache;
mod text_wrap_ellipsis;
#[cfg(target_os = "windows")]
mod windows_font_loader;

pub use cache::{
    notdef_warning_count, record_notdef_glyph_warning, TextPerfCounters,
    DEFAULT_TEXT_CACHE_CAPACITY, MAX_FONT_WEIGHT, MAX_TEXT_CACHE_ENTRIES, MIN_FONT_WEIGHT,
};
use cache::{BoundedLruCache, L1MeasureKey, L1ShapingKey, SingleTextKeyFields, TextCacheKey};
pub use editor::{
    compute_ime_visuals, next_grapheme_char_idx, prev_grapheme_char_idx,
    snap_char_to_grapheme_boundary, ImeUnderlineSegment, ImeVisualGeometry, TextEditBuffer,
    DEFAULT_CANDIDATE_CARET_WIDTH_PX, MAX_EDIT_UNDO_HISTORY, MIN_IME_SEGMENT_WIDTH_PX,
};
use fallback::populate_fallback_glyphs;
use font_metrics::{compute_w3c_line_box, LineEdgeRole};
pub use font_stacks::is_cjk_or_hangul;
use font_stacks::{FontContext, SanitizedRichSpan, SHARED_FONT_FACE_EPOCH};
use krui_style::{
    Color, FontFaceRule, FontFamilyStack, LineHeight, TextAlign, TextDirection, TextStyle,
};
pub use layout_types::{
    build_hollow_notdef_mask, RasterizedGlyph, RichTextSpan, ShapedTextLayout, TextLineMetrics,
};
use rasterize::{
    build_byte_to_char_table, rasterize_cosmic_runs, LineLayoutConfig, PreparedShapingInput,
};
pub use rasterize::{decode_swash_image, DecodedGlyphBitmap};
use shaping_cache::{
    CachedMeasuredParagraph, CachedShapedParagraph, EllipsisStyleKey, LayoutResolveQuery,
};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use unicode_bidi::{BidiInfo, Level};
use unicode_segmentation::UnicodeSegmentation;

/// Minimum font size (logical px) used during text shaping and measurement.
pub const MIN_SHAPING_FONT_SIZE_PX: f32 = 8.0;
/// Fallback character advance ratio relative to `font_size` when no system fonts are installed.
pub const FALLBACK_LATIN_ADVANCE_RATIO: f32 = 0.6;
/// Wide CJK / Hangul advance multiplier relative to `FALLBACK_LATIN_ADVANCE_RATIO`.
pub const FALLBACK_CJK_ADVANCE_MULTIPLIER: f32 = 1.6;

static SHARED_FONT_CONTEXT: OnceLock<Mutex<FontContext>> = OnceLock::new();

pub(crate) fn with_shared_fonts<R>(f: impl FnOnce(&mut FontContext) -> R) -> R {
    let mutex = SHARED_FONT_CONTEXT.get_or_init(|| Mutex::new(FontContext::new()));
    f(&mut mutex.lock().unwrap_or_else(|e| e.into_inner()))
}

enum FontBackend {
    Shared,
    Isolated(Box<FontContext>),
}

/// BiDi-, CJK-, Color-Emoji-, `@font-face`-, and OpenType-`fvar`-aware text shaper and rasterizer.
pub struct TextEngine {
    backend: FontBackend,
    shaping_cache: BoundedLruCache<L1ShapingKey, CachedShapedParagraph>,
    measure_l1_cache: BoundedLruCache<L1MeasureKey, CachedMeasuredParagraph>,
    layout_cache: BoundedLruCache<TextCacheKey, Arc<ShapedTextLayout>>,
    pub(crate) measure_cache: BoundedLruCache<TextCacheKey, (f32, f32)>,
    ellipsis_cache: BoundedLruCache<EllipsisStyleKey, (f32, Arc<[RasterizedGlyph]>)>,
    perf: TextPerfCounters,
}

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
            FontBackend::Isolated(Box::new(FontContext::new())),
            DEFAULT_TEXT_CACHE_CAPACITY,
        )
    }

    /// Initializes an isolated `TextEngine` loading only fonts found inside `dirs` (embedded/Pi deployments).
    pub fn new_isolated_with_font_dirs(dirs: &[&std::path::Path]) -> Self {
        Self::build_with_backend(
            FontBackend::Isolated(Box::new(FontContext::new_from_dirs(dirs))),
            DEFAULT_TEXT_CACHE_CAPACITY,
        )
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
        self.with_font_context(|ctx| ctx.register_font_faces_internal(rules, is_shared))
    }

    pub(crate) fn with_font_context<R>(&mut self, f: impl FnOnce(&mut FontContext) -> R) -> R {
        match &mut self.backend {
            FontBackend::Shared => with_shared_fonts(f),
            FontBackend::Isolated(ctx) => f(ctx),
        }
    }

    /// Lock-free epoch lookup via `AtomicU64` on shared engines.
    pub(crate) fn current_epoch(&self) -> u64 {
        match &self.backend {
            FontBackend::Shared => SHARED_FONT_FACE_EPOCH.load(Ordering::Acquire),
            FontBackend::Isolated(ctx) => ctx.font_face_epoch,
        }
    }

    /// Computes the exact W3C strut line-box height for an empty control (`<input>` / `<button>`).
    pub fn measure_empty_line_height(&mut self, style: &TextStyle) -> f32 {
        let safe_fs = style.font_size.max(MIN_SHAPING_FONT_SIZE_PX);
        self.with_font_context(|ctx| {
            let (_, strut_meta) =
                ctx.resolve_strut(style.font_family, style.font_weight, style.italic);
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

    /// Shapes `raw_text` without glyph rasterization using full [`TextStyle`] (`LineHeight`, `TextBoxTrim`, `fvar`).
    pub fn measure_styled_text(
        &mut self,
        raw_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
    ) -> (f32, f32) {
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
        if let Some(w) = max_width {
            if let Some(cached) = self.peek_unwrapped_measure(&clean_text, style, epoch, w) {
                self.perf.l1_hits += 1;
                return cached;
            }
        }
        if let Some(shaped) = self
            .layout_cache
            .peek_by_hash(hash, |k| fields.matches_key(&clean_text, k))
        {
            self.perf.l2_hits += 1;
            return (shaped.measured_width.ceil(), shaped.measured_height.ceil());
        }
        let ((mw, mh), is_unwrapped) =
            self.measure_styled_metrics(&clean_text, style, max_width, epoch);
        let result = (mw.ceil(), mh.ceil());
        if max_width.is_none() {
            self.measure_cache
                .insert(fields.into_owned(clean_text.into_owned()), result);
        } else if is_unwrapped && result.0 > 0.0 && max_width.is_some_and(|w| result.0 <= w) {
            let un_fields =
                SingleTextKeyFields::from_text_style(style, None, TextAlign::Left, 1.0, epoch);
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

    /// Shapes `raw_text` without glyph rasterization using a unitless `line_height_multiplier`.
    #[expect(
        clippy::too_many_arguments,
        reason = "Legacy convenience wrapper forwarding to TextStyle-based shaping API"
    )]
    pub fn measure_text(
        &mut self,
        raw_text: &str,
        font_size: f32,
        line_height_multiplier: f32,
        font_weight: u16,
        font_family: FontFamilyStack,
        max_width: Option<f32>,
    ) -> (f32, f32) {
        let style = TextStyle {
            font_size,
            font_weight,
            line_height: LineHeight::Factor(line_height_multiplier),
            font_family,
            ..TextStyle::default()
        };
        self.measure_styled_text(raw_text, &style, max_width)
    }

    /// Shapes and rasterizes `raw_text` using full [`TextStyle`], returning a shared handle to the cached layout.
    pub fn shape_styled_text_shared(
        &mut self,
        raw_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        scale_factor: f32,
    ) -> Arc<ShapedTextLayout> {
        let scale = scale_factor.clamp(1.0, 4.0);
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
            return cached;
        }
        let owned_text = clean_text.into_owned();
        let result = Arc::new(self.resolve_styled_layout(
            &owned_text,
            style,
            LayoutResolveQuery {
                max_width,
                eff_align,
                scale,
                epoch,
            },
        ));
        self.layout_cache
            .insert(fields.into_owned(owned_text), Arc::clone(&result));
        result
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

    /// Shapes, BiDi-analyzes, and rasterizes `raw_text` using the default `FluentUI` font stack.
    #[expect(
        clippy::too_many_arguments,
        reason = "Legacy convenience wrapper forwarding to TextStyle-based shaping API"
    )]
    pub fn shape_and_rasterize(
        &mut self,
        raw_text: &str,
        font_size: f32,
        line_height_multiplier: f32,
        font_weight: u16,
        color: Color,
        max_width: Option<f32>,
    ) -> ShapedTextLayout {
        self.shape_and_rasterize_with_scale(
            raw_text,
            font_size,
            line_height_multiplier,
            font_weight,
            FontFamilyStack::FluentUI,
            color,
            max_width,
            1.0,
        )
    }

    /// Shapes, BiDi-analyzes, and rasterizes `raw_text` using the specified `FontFamilyStack`.
    #[expect(
        clippy::too_many_arguments,
        reason = "Internal helper takes explicit parameters without wrapper struct"
    )]
    pub fn shape_and_rasterize_with_family(
        &mut self,
        raw_text: &str,
        font_size: f32,
        line_height_multiplier: f32,
        font_weight: u16,
        font_family: FontFamilyStack,
        color: Color,
        max_width: Option<f32>,
    ) -> ShapedTextLayout {
        self.shape_and_rasterize_with_scale(
            raw_text,
            font_size,
            line_height_multiplier,
            font_weight,
            font_family,
            color,
            max_width,
            1.0,
        )
    }

    /// Shapes, BiDi-analyzes, and rasterizes `raw_text` at the given HiDPI `scale_factor` (`1.0..=4.0`).
    #[expect(
        clippy::too_many_arguments,
        reason = "Internal helper takes explicit parameters without wrapper struct"
    )]
    pub fn shape_and_rasterize_with_scale(
        &mut self,
        raw_text: &str,
        font_size: f32,
        line_height_multiplier: f32,
        font_weight: u16,
        font_family: FontFamilyStack,
        _color: Color,
        max_width: Option<f32>,
        scale_factor: f32,
    ) -> ShapedTextLayout {
        self.shape_text(
            raw_text,
            font_size,
            line_height_multiplier,
            font_weight,
            font_family,
            max_width,
            TextAlign::Left,
            TextDirection::Auto,
            scale_factor,
        )
    }

    /// Shapes and rasterizes a single-span paragraph with explicit alignment, direction, and HiDPI `scale_factor`.
    #[expect(
        clippy::too_many_arguments,
        reason = "Internal helper takes explicit parameters without wrapper struct"
    )]
    pub fn shape_text(
        &mut self,
        raw_text: &str,
        font_size: f32,
        line_height: f32,
        font_weight: u16,
        font_family: FontFamilyStack,
        max_width: Option<f32>,
        align: TextAlign,
        direction: TextDirection,
        scale_factor: f32,
    ) -> ShapedTextLayout {
        let style = TextStyle {
            font_size,
            font_weight,
            line_height: LineHeight::Factor(line_height),
            font_family,
            text_align: align,
            direction,
            ..TextStyle::default()
        };
        self.shape_styled_text(raw_text, &style, max_width, scale_factor)
    }
}

pub(crate) fn detect_has_rtl(sanitized_text: &str, direction: TextDirection) -> bool {
    let default_level = match direction {
        TextDirection::Auto => None,
        TextDirection::Ltr => Some(Level::ltr()),
        TextDirection::Rtl => Some(Level::rtl()),
    };
    direction == TextDirection::Rtl || BidiInfo::new(sanitized_text, default_level).has_rtl()
}

pub(crate) fn build_shaped_layout(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    sanitized_text: String,
    cfg: LineLayoutConfig,
    scale: f32,
) -> ShapedTextLayout {
    let grapheme_count = sanitized_text.graphemes(true).count();
    let has_rtl = detect_has_rtl(&sanitized_text, cfg.direction);
    let has_cjk_or_hangul = sanitized_text.chars().any(is_cjk_or_hangul);
    let (byte_to_char, char_count) = build_byte_to_char_table(&sanitized_text);
    let mut runs_out = rasterize_cosmic_runs(
        ctx,
        PreparedShapingInput {
            spans,
            text: &sanitized_text,
            byte_to_char: &byte_to_char,
            char_count,
        },
        cfg,
        scale,
    );
    let base_fam = spans
        .first()
        .map_or(FontFamilyStack::FluentUI, |s| s.font_family);
    if runs_out.glyphs.is_empty() && !sanitized_text.trim().is_empty() {
        let fallback_lh = cfg
            .line_height
            .resolve_px(cfg.font_size, cfg.font_size * 1.2);
        populate_fallback_glyphs(
            &sanitized_text,
            cfg.font_size,
            fallback_lh,
            scale,
            base_fam,
            has_rtl,
            cfg.max_width,
            &mut runs_out,
        );
    }
    ShapedTextLayout {
        sanitized_text,
        grapheme_count,
        has_rtl,
        has_cjk_or_hangul,
        measured_width: runs_out.measured_width,
        measured_height: runs_out.measured_height,
        char_x_offsets: Arc::from(runs_out.char_x_offsets),
        char_line_indices: Arc::from(runs_out.char_line_indices),
        lines: Arc::from(runs_out.lines),
        glyphs: Arc::from(runs_out.glyphs),
    }
}
