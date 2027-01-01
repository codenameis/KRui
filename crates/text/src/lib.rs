//! # `krui-text`
//! Full CJK (Korean 한글), RTL, Color Emoji (`RGBA8`), OpenType `fvar` variable axes,
//! `@font-face` rules, W3C `line-height` + `text-box-trim`, and grapheme-aware IME geometry.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

mod arithmetic_wrap;
mod cache;
/// Reusable grapheme-aware single-line and multiline editing buffer and IME visual geometry.
mod editor;
mod fallback;
mod font_metrics;
mod font_presets;
mod font_stacks;
mod font_var_raster;
mod grapheme_nav;
mod hot_path_counters;
mod ime_geometry;
mod line_layout;
#[cfg(all(
    feature = "system-fonts",
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
mod linux_font_loader;
mod lru;
mod rasterize;
mod rich_paragraph;
mod shaping_cache;
mod text_wrap_ellipsis;
#[cfg(all(feature = "system-fonts", target_os = "windows"))]
mod windows_font_loader;

use cache::{BoundedLruCache, L1MeasureKey, L1ShapingKey, TextCacheKey};
pub use cache::{
    DEFAULT_TEXT_CACHE_CAPACITY, MAX_FONT_WEIGHT, MAX_TEXT_CACHE_ENTRIES, MIN_FONT_WEIGHT,
    TextPerfCounters, notdef_warning_count, record_notdef_glyph_warning,
};
pub use editor::{
    DEFAULT_CANDIDATE_CARET_WIDTH_PX, ImeUnderlineSegment, ImeVisualGeometry,
    MAX_EDIT_UNDO_HISTORY, MIN_IME_SEGMENT_WIDTH_PX, TextEditBuffer, compute_ime_visuals,
    next_grapheme_char_idx, prev_grapheme_char_idx, snap_char_to_grapheme_boundary,
};
use font_stacks::FontContext;
pub use font_stacks::is_cjk_or_hangul;
pub use hot_path_counters::{
    TextHotPathSnapshot, reset_text_hot_path_counters, text_hot_path_counters,
};
pub use line_layout::{
    DeferredGlyphDesc, RasterizedGlyph, RichTextSpan, ShapedTextLayout, TextLineMetrics,
    build_hollow_notdef_mask, empty_alpha_mask,
};
use rasterize::rasterize_deferred_desc;
pub use rasterize::{DecodedGlyphBitmap, decode_swash_image};
use shaping_cache::{CachedMeasuredParagraph, CachedShapedParagraph, EllipsisStyleKey};
use std::sync::{Arc, Mutex, OnceLock};

/// Returns the decoded bitmap for `glyph`, rasterizing on demand from `raster_desc` for deferred glyphs.
pub fn rasterize_deferred_glyph(glyph: &RasterizedGlyph) -> Option<DecodedGlyphBitmap> {
    if !glyph.alpha_mask.is_empty() || glyph.color_rgba.is_some() {
        return Some(DecodedGlyphBitmap {
            alpha_mask: Arc::clone(&glyph.alpha_mask),
            color_rgba: glyph.color_rgba.clone(),
            is_color: glyph.is_color,
        });
    }
    let desc = glyph.raster_desc.as_ref()?;
    with_shared_fonts(|ctx| rasterize_deferred_desc(ctx, desc))
}

/// Minimum font size (logical px) used during text shaping and measurement.
pub const MIN_SHAPING_FONT_SIZE_PX: f32 = 8.0;
/// Fallback character advance ratio relative to `font_size` when no system fonts are installed.
pub const FALLBACK_LATIN_ADVANCE_RATIO: f32 = 0.6;
/// Wide CJK / Hangul advance multiplier relative to `FALLBACK_LATIN_ADVANCE_RATIO`.
pub const FALLBACK_CJK_ADVANCE_MULTIPLIER: f32 = 1.6;

/// Controls whether `krui-text` scans OS font directories when initializing a font context.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SystemFontPolicy {
    /// Load zero OS fonts; callers inject font bytes explicitly.
    None,
    /// Load a minimal core subset of OS fonts and lazily expand matching families on demand.
    #[default]
    CoreSelective,
    /// Load all installed OS fonts upfront.
    FullSystem,
}

static SHARED_FONT_POLICY: OnceLock<SystemFontPolicy> = OnceLock::new();
static SHARED_FONT_CONTEXT: OnceLock<Mutex<FontContext>> = OnceLock::new();

/// Sets the process-wide [`SystemFontPolicy`] before the first shared font initialization.
/// Returns `false` if a policy was already configured.
#[must_use]
pub fn init_shared_font_policy(policy: SystemFontPolicy) -> bool {
    if SHARED_FONT_CONTEXT.get().is_some() {
        return false;
    }
    if cfg!(not(feature = "system-fonts")) {
        return policy == SystemFontPolicy::None && SHARED_FONT_POLICY.set(policy).is_ok();
    }
    SHARED_FONT_POLICY.set(policy).is_ok()
}

pub(crate) fn shared_font_policy() -> SystemFontPolicy {
    if cfg!(feature = "system-fonts") {
        SHARED_FONT_POLICY.get().copied().unwrap_or_default()
    } else {
        SystemFontPolicy::None
    }
}

/// Capability token required at compile time to perform deferred font file I/O.
///
/// Hot layout/shaping code must pass [`FontLoadPolicy::NoLoad`]; only cold-lane workers
/// and startup prewarm paths may construct a `ColdPermit`.
#[derive(Debug)]
pub struct ColdPermit(());

impl ColdPermit {
    /// Issues a cold-lane font-loading capability token strictly for `krui-core`'s cold lane.
    #[doc(hidden)]
    #[must_use]
    pub const fn issue_for_cold_lane() -> Self {
        Self(())
    }

    pub(crate) const fn new_internal() -> Self {
        Self(())
    }
}

/// Compile-time enforcement policy controlling whether font resolution may touch disk.
#[derive(Clone, Copy, Debug)]
pub enum FontLoadPolicy<'p> {
    /// Hot path: never load font files; queue missed families for the cold lane.
    NoLoad,
    /// Cold lane: authorized to load deferred font files from disk.
    Load(&'p ColdPermit),
}

/// Prewarms locale-appropriate fallback font families on the shared font context.
pub fn prewarm_shared_fonts(permit: &ColdPermit, locale: &str) -> usize {
    with_shared_fonts(|ctx| ctx.prewarm_locale_families(permit, locale))
}

/// Loads encoded SFNT font bytes (`TTF`/`OTF`/`TTC`) into the shared font database
/// and returns the number of newly added font faces.
pub fn load_shared_font_bytes(bytes: Arc<[u8]>) -> usize {
    with_shared_fonts(|ctx| ctx.load_font_bytes(bytes))
}

pub(crate) fn with_shared_fonts<R>(f: impl FnOnce(&mut FontContext) -> R) -> R {
    let mutex = SHARED_FONT_CONTEXT.get_or_init(|| {
        SHARED_FONT_POLICY.get_or_init(shared_font_policy);
        let mut ctx = FontContext::new();
        ctx.is_shared = true;
        Mutex::new(ctx)
    });
    f(&mut mutex.lock().unwrap_or_else(|e| e.into_inner()))
}

enum FontBackend {
    Shared,
    Isolated(Mutex<Box<FontContext>>),
}

/// BiDi-, CJK-, Color-Emoji-, `@font-face`-, and OpenType-`fvar`-aware text shaper and rasterizer.
pub struct TextEngine {
    backend: FontBackend,
    shaping_cache: BoundedLruCache<L1ShapingKey, CachedShapedParagraph>,
    measure_l1_cache: BoundedLruCache<L1MeasureKey, CachedMeasuredParagraph>,
    layout_cache: BoundedLruCache<TextCacheKey, Arc<ShapedTextLayout>>,
    pub(crate) measure_cache: BoundedLruCache<TextCacheKey, (f32, f32)>,
    ellipsis_cache: BoundedLruCache<EllipsisStyleKey, (f32, Arc<[RasterizedGlyph]>)>,
    deferred_glyph_bitmaps: bool,
    perf: TextPerfCounters,
}

mod engine_lifecycle;
pub(crate) use self::rasterize::{
    build_shaped_layout, build_shaped_layout_with_meta, detect_has_rtl,
};

#[cfg(test)]
mod policy_tests {
    use super::*;

    #[test]
    fn init_shared_font_policy_rejects_changes_after_context_initialization() {
        with_shared_fonts(|_| ());
        let locked_policy = shared_font_policy();
        assert!(!init_shared_font_policy(SystemFontPolicy::FullSystem));
        assert!(!init_shared_font_policy(SystemFontPolicy::None));
        assert_eq!(shared_font_policy(), locked_policy);
    }
}
