//! Copy-able glyph placement records and run-scoped deferred glyph bitmap resolution.

use krui_style::Color;
use std::sync::Arc;

/// Pure value geometry and styling metadata for a single positioned glyph within a text run.
///
/// Kept `Copy` with zero heap handles so per-glyph slices avoid allocations and atomic refcount churn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionedGlyph {
    /// Horizontal offset in logical pixels relative to paragraph origin.
    pub x: f32,
    /// Vertical offset in logical pixels relative to paragraph origin.
    pub y: f32,
    /// Rasterized bitmap width in physical pixels.
    pub width: u32,
    /// Rasterized bitmap height in physical pixels.
    pub height: u32,
    /// Stable 64-bit glyph atlas cache key.
    pub cache_key: u64,
    /// True when `glyph_id == 0` (`.notdef` missing glyph box).
    pub is_notdef: bool,
    /// True when this glyph carries a full-color RGBA8 bitmap.
    pub is_color: bool,
    /// Source rich-text span index (`0` for single-span paragraphs).
    pub span_index: u16,
    /// Inclusive starting `char` index covered by this glyph cluster.
    pub char_start: u32,
    /// Exclusive ending `char` index covered by this glyph cluster.
    pub char_end: u32,
    /// Optional per-span or selection foreground color override.
    pub glyph_color: Option<Color>,
}

const _: () = {
    const fn assert_copy<T: Copy>() {}
    assert_copy::<PositionedGlyph>();
};

/// Decoded bitmap payload returned on demand by a [`DeferredGlyphSource`] on atlas cache miss.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedGlyphBitmap {
    /// Monochrome 8-bit coverage mask (`width * height` bytes), always populated.
    pub alpha_mask: Arc<[u8]>,
    /// Straight-alpha `RGBA8` bitmap (`width * height * 4` bytes) when `is_color` is `true`.
    pub color_rgba: Option<Arc<[u8]>>,
    /// `true` when the source glyph carries full-color emoji/bitmap data.
    pub is_color: bool,
}

/// Default maximum uncached glyphs rasterized per compose frame (Invariant I1).
pub const DEFAULT_GLYPH_RASTER_BUDGET: u32 = 256;

/// Three-state glyph resolution distinguishing budget/async deferral from permanent absence (I1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GlyphResolve {
    /// Decoded bitmap is ready for atlas packing / blitting.
    Ready(DecodedGlyphBitmap),
    /// Deferred until a subsequent compose pass (retry on next vsync without a UI turn).
    Pending,
    /// Glyph does not exist in the source and must not trigger retries.
    Missing,
}

/// Run-scoped on-demand glyph bitmap provider attached once per `DrawPrimitive::TextGlyphs`.
pub trait DeferredGlyphSource: Send + Sync + std::fmt::Debug {
    /// Resolves the decoded bitmap for glyph `glyph_index` matching `cache_key`.
    fn resolve_glyph(&self, glyph_index: usize, cache_key: u64) -> GlyphResolve;
}

/// In-memory [`DeferredGlyphSource`] backed by a shared slice of `(cache_key, bitmap)` entries.
#[derive(Clone, Debug, Default)]
pub struct InlineGlyphSource {
    entries: Arc<[(u64, DecodedGlyphBitmap)]>,
}

impl InlineGlyphSource {
    /// Constructs a source from pre-decoded `(cache_key, bitmap)` pairs.
    #[must_use]
    pub fn from_entries(entries: impl Into<Arc<[(u64, DecodedGlyphBitmap)]>>) -> Self {
        Self {
            entries: entries.into(),
        }
    }

    /// Constructs a single-glyph source entry.
    #[must_use]
    pub fn single(cache_key: u64, bitmap: DecodedGlyphBitmap) -> Self {
        Self {
            entries: Arc::from([(cache_key, bitmap)]),
        }
    }
}

impl DeferredGlyphSource for InlineGlyphSource {
    fn resolve_glyph(&self, glyph_index: usize, cache_key: u64) -> GlyphResolve {
        self.entries
            .get(glyph_index)
            .filter(|(k, _)| *k == cache_key)
            .or_else(|| self.entries.iter().find(|(k, _)| *k == cache_key))
            .map_or(GlyphResolve::Missing, |(_, bitmap)| {
                GlyphResolve::Ready(bitmap.clone())
            })
    }
}
