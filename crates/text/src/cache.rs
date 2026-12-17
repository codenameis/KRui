//! Bounded O(1) LRU cache, quantized cache keys, perf counters, and `.notdef` deduplication for `krui-text`.

pub(crate) use crate::lru::BoundedLruCache;
use crate::MIN_SHAPING_FONT_SIZE_PX;
use krui_style::{
    FontFamilyStack, FontVariationList, LineHeight, OverflowWrapMode, TextAlign, TextBoxEdge,
    TextBoxTrim, TextDirection, TextStyle, WhiteSpaceMode, WordBreakMode, MAX_FONT_VARIATIONS,
};
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock};

/// Default L1/L2 cache capacity in [`TextEngine`](crate::TextEngine) (4,096 entries).
pub const DEFAULT_TEXT_CACHE_CAPACITY: usize = 4_096;

/// Maximum number of shaped text layouts retained in default [`TextEngine`](crate::TextEngine) caches.
pub const MAX_TEXT_CACHE_ENTRIES: usize = DEFAULT_TEXT_CACHE_CAPACITY;

/// Minimum CSS Fonts 4 numeric font weight (`1`).
pub const MIN_FONT_WEIGHT: u16 = 1;
/// Maximum CSS Fonts 4 numeric font weight (`1000`).
pub const MAX_FONT_WEIGHT: u16 = 1000;

const FONT_SIZE_QUANT_SCALE: f32 = 100.0;
const LINE_HEIGHT_QUANT_SCALE: f32 = 1000.0;
const MAX_WIDTH_QUANT_SCALE: f32 = 4.0;
const SCALE_FACTOR_QUANT_SCALE: f32 = 100.0;

static NOTDEF_WARNED_CODEPOINTS: OnceLock<Mutex<HashSet<(FontFamilyStack, char)>>> =
    OnceLock::new();

/// Text shaping and L1/L2 cache telemetry counters exposed on [`TextEngine`](crate::TextEngine).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextPerfCounters {
    pub shape_calls: u64,
    pub wrap_calls: u64,
    pub l1_hits: u64,
    pub l2_hits: u64,
}

/// Records a missing glyph (`.notdef`) for `(font_family, ch)` and emits a diagnostic warning
/// to `stderr` at most **once** per unique `(font_family, ch)` pair across the process lifetime.
pub fn record_notdef_glyph_warning(font_family: FontFamilyStack, ch: char) -> bool {
    let set_mutex = NOTDEF_WARNED_CODEPOINTS.get_or_init(|| Mutex::new(HashSet::new()));
    let mut guard = set_mutex.lock().unwrap_or_else(|e| e.into_inner());
    if guard.insert((font_family, ch)) {
        eprintln!(
            "[krui-text] missing glyph (.notdef) for U+{:04X} ({:?}) in font stack {:?}",
            ch as u32, ch, font_family
        );
        true
    } else {
        false
    }
}

/// Returns the total number of unique `(FontFamilyStack, char)` pairs that have triggered a `.notdef` warning.
pub fn notdef_warning_count() -> usize {
    let set_mutex = NOTDEF_WARNED_CODEPOINTS.get_or_init(|| Mutex::new(HashSet::new()));
    set_mutex.lock().unwrap_or_else(|e| e.into_inner()).len()
}

pub(crate) const fn normalize_font_weight(weight: u16) -> u16 {
    if weight < MIN_FONT_WEIGHT {
        MIN_FONT_WEIGHT
    } else if weight > MAX_FONT_WEIGHT {
        MAX_FONT_WEIGHT
    } else {
        weight
    }
}

pub(crate) fn quantize_font_size(font_size: f32) -> u32 {
    (font_size.max(MIN_SHAPING_FONT_SIZE_PX) * FONT_SIZE_QUANT_SCALE).round() as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum QuantizedLineHeight {
    Normal,
    FactorMilli(u32),
    PxCenti(u32),
}

pub(crate) fn quantize_style_line_height(lh: LineHeight, font_size: f32) -> QuantizedLineHeight {
    match lh {
        LineHeight::Normal => QuantizedLineHeight::Normal,
        LineHeight::Factor(f) => {
            QuantizedLineHeight::FactorMilli((f.max(0.0) * LINE_HEIGHT_QUANT_SCALE).round() as u32)
        }
        LineHeight::Px(px) => {
            QuantizedLineHeight::PxCenti((px.max(0.0) * FONT_SIZE_QUANT_SCALE).round() as u32)
        }
        LineHeight::FontRelative {
            em_factor,
            px_offset,
        } => {
            let px = (font_size.max(0.0) * em_factor + px_offset).max(0.0);
            QuantizedLineHeight::PxCenti((px * FONT_SIZE_QUANT_SCALE).round() as u32)
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct QuantizedVariations {
    axes: [([u8; 4], i32); MAX_FONT_VARIATIONS],
    len: u8,
}

impl QuantizedVariations {
    #[inline]
    fn as_slice(&self) -> &[([u8; 4], i32)] {
        &self.axes[..self.len as usize]
    }
}

impl PartialEq for QuantizedVariations {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for QuantizedVariations {}

impl Hash for QuantizedVariations {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_slice().hash(state);
    }
}

pub(crate) fn quantize_variations(vars: FontVariationList) -> QuantizedVariations {
    let mut axes = [([0_u8; 4], 0_i32); MAX_FONT_VARIATIONS];
    let slice = vars.as_slice();
    let count = slice.len().min(MAX_FONT_VARIATIONS);
    for i in 0..count {
        axes[i] = (slice[i].tag, (slice[i].value * 100.0).round() as i32);
    }
    QuantizedVariations {
        axes,
        len: count as u8,
    }
}

pub(crate) fn quantize_max_width(max_width: Option<f32>) -> Option<u32> {
    max_width.map(|w| (w.max(1.0) * MAX_WIDTH_QUANT_SCALE).round() as u32)
}

pub(crate) fn quantize_scale(scale_factor: f32) -> u32 {
    (scale_factor.clamp(1.0, 4.0) * SCALE_FACTOR_QUANT_SCALE).round() as u32
}

pub(crate) fn quantize_letter_spacing(px: f32) -> i32 {
    if px.is_finite() {
        (px.clamp(-512.0, 512.0) * FONT_SIZE_QUANT_SCALE).round() as i32
    } else {
        0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SpanStyleKey {
    pub(crate) text: String,
    pub(crate) font_weight: u16,
    pub(crate) italic: bool,
    pub(crate) font_family: FontFamilyStack,
    pub(crate) color: Option<[u8; 4]>,
    pub(crate) variations: QuantizedVariations,
}

#[derive(Clone, Copy)]
struct SpanHashFields {
    font_weight: u16,
    italic: bool,
    font_family: FontFamilyStack,
    color: Option<[u8; 4]>,
    variations: QuantizedVariations,
}

impl Hash for SpanStyleKey {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        hash_span_parts(
            state,
            &self.text,
            SpanHashFields {
                font_weight: self.font_weight,
                italic: self.italic,
                font_family: self.font_family,
                color: self.color,
                variations: self.variations,
            },
        );
    }
}

#[inline]
fn hash_span_parts<H: Hasher>(h: &mut H, text: &str, fields: SpanHashFields) {
    text.hash(h);
    fields.font_weight.hash(h);
    fields.italic.hash(h);
    fields.font_family.hash(h);
    fields.color.hash(h);
    fields.variations.hash(h);
}

/// Width- and alignment-independent L1 paragraph shaping cache key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct L1ShapingKey {
    pub(crate) text: String,
    pub(crate) norm_flavor: u8,
    pub(crate) font_weight: u16,
    pub(crate) italic: bool,
    pub(crate) font_family: FontFamilyStack,
    pub(crate) variations: QuantizedVariations,
    pub(crate) font_size_q: u32,
    pub(crate) line_height_q: QuantizedLineHeight,
    pub(crate) letter_spacing_q: i32,
    pub(crate) text_box_trim: TextBoxTrim,
    pub(crate) text_box_edge: TextBoxEdge,
    pub(crate) direction: TextDirection,
    pub(crate) scale_pct: u32,
    pub(crate) font_face_epoch: u64,
}

impl L1ShapingKey {
    pub(crate) fn from_text_style(
        sanitized_text: String,
        style: &TextStyle,
        scale_factor: f32,
        font_face_epoch: u64,
    ) -> Self {
        let meta = L1MeasureMeta::from_text_style(style, font_face_epoch);
        Self {
            text: sanitized_text,
            norm_flavor: meta.norm_flavor,
            font_weight: meta.font_weight,
            italic: meta.italic,
            font_family: meta.font_family,
            variations: meta.variations,
            font_size_q: meta.font_size_q,
            line_height_q: meta.line_height_q,
            letter_spacing_q: meta.letter_spacing_q,
            text_box_trim: meta.text_box_trim,
            text_box_edge: meta.text_box_edge,
            direction: meta.direction,
            scale_pct: quantize_scale(scale_factor),
            font_face_epoch: meta.font_face_epoch,
        }
    }
}

/// Borrowed lookup fields matching [`L1ShapingKey`] hashes and equality with zero allocations.
#[derive(Clone, Copy)]
pub(crate) struct L1ShapingKeyFields {
    pub(crate) meta: L1MeasureMeta,
    pub(crate) scale_pct: u32,
}

impl L1ShapingKeyFields {
    pub(crate) fn from_text_style(
        style: &TextStyle,
        scale_factor: f32,
        font_face_epoch: u64,
    ) -> Self {
        Self {
            meta: L1MeasureMeta::from_text_style(style, font_face_epoch),
            scale_pct: quantize_scale(scale_factor),
        }
    }

    #[inline]
    pub(crate) fn hash_single(&self, text: &str) -> u64 {
        let mut h = crate::lru::Fnv1a64Hasher::default();
        text.hash(&mut h);
        self.meta.hash_before_scale(&mut h);
        self.scale_pct.hash(&mut h);
        self.meta.font_face_epoch.hash(&mut h);
        h.finish()
    }

    #[inline]
    pub(crate) fn matches_key(&self, text: &str, key: &L1ShapingKey) -> bool {
        let m = &self.meta;
        m.norm_flavor == key.norm_flavor
            && m.font_weight == key.font_weight
            && m.italic == key.italic
            && m.font_family == key.font_family
            && m.variations == key.variations
            && m.font_size_q == key.font_size_q
            && m.line_height_q == key.line_height_q
            && m.letter_spacing_q == key.letter_spacing_q
            && m.text_box_trim == key.text_box_trim
            && m.text_box_edge == key.text_box_edge
            && m.direction == key.direction
            && self.scale_pct == key.scale_pct
            && m.font_face_epoch == key.font_face_epoch
            && key.text == text
    }
}

/// Scale-, width-, and alignment-independent typography key shared by metrics-only L1 caching.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct L1MeasureMeta {
    pub(crate) norm_flavor: u8,
    pub(crate) font_weight: u16,
    pub(crate) italic: bool,
    pub(crate) font_family: FontFamilyStack,
    pub(crate) variations: QuantizedVariations,
    pub(crate) font_size_q: u32,
    pub(crate) line_height_q: QuantizedLineHeight,
    pub(crate) letter_spacing_q: i32,
    pub(crate) text_box_trim: TextBoxTrim,
    pub(crate) text_box_edge: TextBoxEdge,
    pub(crate) direction: TextDirection,
    pub(crate) font_face_epoch: u64,
}

impl L1MeasureMeta {
    pub(crate) fn from_text_style(style: &TextStyle, font_face_epoch: u64) -> Self {
        let norm_flavor = if style.white_space == WhiteSpaceMode::PreLine {
            1
        } else if style.white_space.collapses_spaces() {
            0
        } else {
            2
        };
        Self {
            norm_flavor,
            font_weight: normalize_font_weight(style.font_weight),
            italic: style.italic,
            font_family: style.font_family,
            variations: quantize_variations(style.variations),
            font_size_q: quantize_font_size(style.font_size),
            line_height_q: quantize_style_line_height(style.line_height, style.font_size),
            letter_spacing_q: quantize_letter_spacing(style.letter_spacing_px),
            text_box_trim: style.text_box_trim,
            text_box_edge: style.text_box_edge,
            direction: style.direction,
            font_face_epoch,
        }
    }

    #[inline]
    fn hash_before_scale<H: Hasher>(&self, h: &mut H) {
        self.norm_flavor.hash(h);
        self.font_weight.hash(h);
        self.italic.hash(h);
        self.font_family.hash(h);
        self.variations.hash(h);
        self.font_size_q.hash(h);
        self.line_height_q.hash(h);
        self.letter_spacing_q.hash(h);
        self.text_box_trim.hash(h);
        self.text_box_edge.hash(h);
        self.direction.hash(h);
    }
}

/// Owned key for metrics-only unwrapped L1 paragraph cache (`measure_l1_cache`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct L1MeasureKey {
    pub(crate) text: String,
    pub(crate) meta: L1MeasureMeta,
}

/// Borrowed lookup fields for [`L1MeasureKey`] performing zero allocations on hit.
#[derive(Clone, Copy)]
pub(crate) struct L1MeasureKeyFields {
    pub(crate) meta: L1MeasureMeta,
}

impl L1MeasureKeyFields {
    pub(crate) fn from_text_style(style: &TextStyle, font_face_epoch: u64) -> Self {
        Self {
            meta: L1MeasureMeta::from_text_style(style, font_face_epoch),
        }
    }

    #[inline]
    pub(crate) fn hash_single(&self, text: &str) -> u64 {
        let mut h = crate::lru::Fnv1a64Hasher::default();
        text.hash(&mut h);
        self.meta.hash(&mut h);
        h.finish()
    }

    #[inline]
    pub(crate) fn matches_key(&self, text: &str, key: &L1MeasureKey) -> bool {
        self.meta == key.meta && key.text == text
    }

    pub(crate) fn into_owned(self, sanitized_text: String) -> L1MeasureKey {
        L1MeasureKey {
            text: sanitized_text,
            meta: self.meta,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TextCacheKey {
    pub(crate) spans: Vec<SpanStyleKey>,
    pub(crate) font_size_q: u32,
    pub(crate) line_height_q: QuantizedLineHeight,
    pub(crate) letter_spacing_q: i32,
    pub(crate) text_box_trim: TextBoxTrim,
    pub(crate) text_box_edge: TextBoxEdge,
    pub(crate) white_space: WhiteSpaceMode,
    pub(crate) word_break: WordBreakMode,
    pub(crate) overflow_wrap: OverflowWrapMode,
    pub(crate) text_overflow_ellipsis: bool,
    pub(crate) line_clamp: Option<u16>,
    pub(crate) max_width_q: Option<u32>,
    pub(crate) text_align: TextAlign,
    pub(crate) direction: TextDirection,
    pub(crate) scale_pct: u32,
    pub(crate) font_face_epoch: u64,
}

impl Hash for TextCacheKey {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.spans.len().hash(state);
        for span in &self.spans {
            span.hash(state);
        }
        hash_text_cache_meta(state, self);
    }
}

#[inline]
fn hash_text_cache_meta<H: Hasher>(h: &mut H, k: &TextCacheKey) {
    k.font_size_q.hash(h);
    k.line_height_q.hash(h);
    k.letter_spacing_q.hash(h);
    k.text_box_trim.hash(h);
    k.text_box_edge.hash(h);
    k.white_space.hash(h);
    k.word_break.hash(h);
    k.overflow_wrap.hash(h);
    k.text_overflow_ellipsis.hash(h);
    k.line_clamp.hash(h);
    k.max_width_q.hash(h);
    k.text_align.hash(h);
    k.direction.hash(h);
    k.scale_pct.hash(h);
    k.font_face_epoch.hash(h);
}

#[derive(Clone, Copy)]
pub(crate) struct SingleTextKeyFields {
    pub(crate) font_weight: u16,
    pub(crate) italic: bool,
    pub(crate) font_family: FontFamilyStack,
    pub(crate) variations: QuantizedVariations,
    pub(crate) font_size_q: u32,
    pub(crate) line_height_q: QuantizedLineHeight,
    pub(crate) letter_spacing_q: i32,
    pub(crate) text_box_trim: TextBoxTrim,
    pub(crate) text_box_edge: TextBoxEdge,
    pub(crate) white_space: WhiteSpaceMode,
    pub(crate) word_break: WordBreakMode,
    pub(crate) overflow_wrap: OverflowWrapMode,
    pub(crate) text_overflow_ellipsis: bool,
    pub(crate) line_clamp: Option<u16>,
    pub(crate) max_width_q: Option<u32>,
    pub(crate) text_align: TextAlign,
    pub(crate) direction: TextDirection,
    pub(crate) scale_pct: u32,
    pub(crate) font_face_epoch: u64,
}

impl SingleTextKeyFields {
    pub(crate) fn from_text_style(
        style: &TextStyle,
        max_width: Option<f32>,
        effective_align: TextAlign,
        scale_factor: f32,
        font_face_epoch: u64,
    ) -> Self {
        Self {
            font_weight: normalize_font_weight(style.font_weight),
            italic: style.italic,
            font_family: style.font_family,
            variations: quantize_variations(style.variations),
            font_size_q: quantize_font_size(style.font_size),
            line_height_q: quantize_style_line_height(style.line_height, style.font_size),
            letter_spacing_q: quantize_letter_spacing(style.letter_spacing_px),
            text_box_trim: style.text_box_trim,
            text_box_edge: style.text_box_edge,
            white_space: style.white_space,
            word_break: style.word_break,
            overflow_wrap: style.overflow_wrap,
            text_overflow_ellipsis: style.text_overflow_ellipsis,
            line_clamp: style.line_clamp,
            max_width_q: quantize_max_width(max_width),
            text_align: effective_align,
            direction: style.direction,
            scale_pct: quantize_scale(scale_factor),
            font_face_epoch,
        }
    }

    pub(crate) fn into_owned(self, sanitized_text: String) -> TextCacheKey {
        TextCacheKey {
            spans: vec![SpanStyleKey {
                text: sanitized_text,
                font_weight: self.font_weight,
                italic: self.italic,
                font_family: self.font_family,
                color: None,
                variations: self.variations,
            }],
            font_size_q: self.font_size_q,
            line_height_q: self.line_height_q,
            letter_spacing_q: self.letter_spacing_q,
            text_box_trim: self.text_box_trim,
            text_box_edge: self.text_box_edge,
            white_space: self.white_space,
            word_break: self.word_break,
            overflow_wrap: self.overflow_wrap,
            text_overflow_ellipsis: self.text_overflow_ellipsis,
            line_clamp: self.line_clamp,
            max_width_q: self.max_width_q,
            text_align: self.text_align,
            direction: self.direction,
            scale_pct: self.scale_pct,
            font_face_epoch: self.font_face_epoch,
        }
    }

    #[inline]
    pub(crate) fn matches_key(&self, text: &str, key: &TextCacheKey) -> bool {
        if key.spans.len() != 1
            || self.font_size_q != key.font_size_q
            || self.line_height_q != key.line_height_q
            || self.letter_spacing_q != key.letter_spacing_q
            || self.text_box_trim != key.text_box_trim
            || self.text_box_edge != key.text_box_edge
            || self.white_space != key.white_space
            || self.word_break != key.word_break
            || self.overflow_wrap != key.overflow_wrap
            || self.text_overflow_ellipsis != key.text_overflow_ellipsis
            || self.line_clamp != key.line_clamp
            || self.max_width_q != key.max_width_q
            || self.text_align != key.text_align
            || self.direction != key.direction
            || self.scale_pct != key.scale_pct
            || self.font_face_epoch != key.font_face_epoch
        {
            return false;
        }
        let s = &key.spans[0];
        s.text == text
            && s.font_weight == self.font_weight
            && s.italic == self.italic
            && s.font_family == self.font_family
            && s.color.is_none()
            && s.variations == self.variations
    }

    #[inline]
    pub(crate) fn hash_single(&self, text: &str) -> u64 {
        let mut h = crate::lru::Fnv1a64Hasher::default();
        1_usize.hash(&mut h);
        hash_span_parts(
            &mut h,
            text,
            SpanHashFields {
                font_weight: self.font_weight,
                italic: self.italic,
                font_family: self.font_family,
                color: None,
                variations: self.variations,
            },
        );
        self.font_size_q.hash(&mut h);
        self.line_height_q.hash(&mut h);
        self.letter_spacing_q.hash(&mut h);
        self.text_box_trim.hash(&mut h);
        self.text_box_edge.hash(&mut h);
        self.white_space.hash(&mut h);
        self.word_break.hash(&mut h);
        self.overflow_wrap.hash(&mut h);
        self.text_overflow_ellipsis.hash(&mut h);
        self.line_clamp.hash(&mut h);
        self.max_width_q.hash(&mut h);
        self.text_align.hash(&mut h);
        self.direction.hash(&mut h);
        self.scale_pct.hash(&mut h);
        self.font_face_epoch.hash(&mut h);
        h.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lru::hash_value;
    use crate::text_wrap_ellipsis::{normalize_white_space, sanitize_and_normalize_cow};
    use krui_style::sanitize_untrusted_text;

    #[test]
    fn single_text_key_fields_match_owned_hash_and_equality() {
        let style = TextStyle {
            font_size: 13.5,
            font_weight: 600,
            line_height: LineHeight::Factor(1.4),
            ..TextStyle::default()
        };
        let fields =
            SingleTextKeyFields::from_text_style(&style, Some(120.0), TextAlign::Center, 1.5, 9);
        let h_borrowed = fields.hash_single("한국어 ABC 123");
        let owned = fields.into_owned("한국어 ABC 123".to_owned());
        assert_eq!(h_borrowed, hash_value(&owned));
        assert!(fields.matches_key("한국어 ABC 123", &owned));
        assert!(!fields.matches_key("다른 텍스트", &owned));
    }

    #[test]
    fn sanitize_and_normalize_cow_matches_slow_path_across_modes() {
        let samples = [
            "",
            "plain ascii 123",
            "Item #0042",
            "한국어 레이아웃 항목 9",
            "two  spaces",
            "leading  and\ttabs\nand\rnewlines",
            "bidi\u{202E}override\u{2066}iso\u{200E}null\0ctrl\x07",
            "multi\r\nline  spaces\tkept",
            " ",
        ];
        let modes = [
            WhiteSpaceMode::Normal,
            WhiteSpaceMode::NoWrap,
            WhiteSpaceMode::Pre,
            WhiteSpaceMode::PreWrap,
            WhiteSpaceMode::PreLine,
        ];
        for mode in modes {
            for &raw in &samples {
                let expected = normalize_white_space(&sanitize_untrusted_text(raw), mode);
                let actual = sanitize_and_normalize_cow(raw, mode);
                assert_eq!(actual.as_ref(), expected, "mode={mode:?}, raw={raw:?}");
            }
        }
        assert!(matches!(
            sanitize_and_normalize_cow("한국어 Item #0042", WhiteSpaceMode::Normal),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    #[test]
    fn l1_key_fields_match_owned_hash_and_equality() {
        let style = TextStyle {
            font_size: 14.0,
            font_weight: 700,
            line_height: LineHeight::Factor(1.3),
            letter_spacing_px: 0.5,
            ..TextStyle::default()
        };
        let text = "Card #0042 한국어";
        let m_fields = L1MeasureKeyFields::from_text_style(&style, 7);
        let m_owned = m_fields.into_owned(text.to_owned());
        assert_eq!(m_fields.hash_single(text), hash_value(&m_owned));
        assert!(m_fields.matches_key(text, &m_owned));
        assert!(!m_fields.matches_key("Other", &m_owned));

        let s_fields = L1ShapingKeyFields::from_text_style(&style, 1.0, 7);
        let s_owned = L1ShapingKey::from_text_style(text.to_owned(), &style, 1.0, 7);
        assert_eq!(s_fields.hash_single(text), hash_value(&s_owned));
        assert!(s_fields.matches_key(text, &s_owned));
        assert!(!s_fields.matches_key("Other", &s_owned));
    }
}
