//! Span-style and width-independent L1 paragraph shaping/measurement cache keys.

use super::{
    normalize_font_weight, quantize_font_size, quantize_letter_spacing, quantize_scale,
    quantize_style_line_height, quantize_variations, QuantizedLineHeight, QuantizedVariations,
};
use krui_style::{
    FontFamilyStack, TextBoxEdge, TextBoxTrim, TextDirection, TextStyle, WhiteSpaceMode,
};
use std::hash::{Hash, Hasher};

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
pub(super) struct SpanHashFields {
    pub(super) font_weight: u16,
    pub(super) italic: bool,
    pub(super) font_family: FontFamilyStack,
    pub(super) color: Option<[u8; 4]>,
    pub(super) variations: QuantizedVariations,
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
pub(super) fn hash_span_parts<H: Hasher>(h: &mut H, text: &str, fields: SpanHashFields) {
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
