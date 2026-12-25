//! Paragraph-level L1 shaping metadata, glyph range indexing, and cached ellipsis shaping.

use crate::arithmetic_wrap::{measure_paragraph_metrics, ParagraphMeasureInput};
use crate::cache::{
    quantize_font_size, quantize_scale, quantize_variations, BoundedLruCache, QuantizedVariations,
};
use crate::font_metrics::CachedFaceMeta;
use crate::font_stacks::{shape_rich_cosmic_buffer, FontContext, SanitizedRichSpan};
use crate::line_layout::LineLayoutConfig;
use crate::rasterize::{rasterize_single_cosmic_glyph, CosmicGlyphRange, CosmicGlyphStyle};
use crate::{RasterizedGlyph, ShapedTextLayout, TextLineMetrics};
use krui_style::{FontFamilyStack, TextAlign, TextDirection, TextStyle, WhiteSpaceMode};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct EllipsisStyleKey {
    pub(crate) font_family: FontFamilyStack,
    pub(crate) font_weight: u16,
    pub(crate) italic: bool,
    pub(crate) variations: QuantizedVariations,
    pub(crate) font_size_q: u32,
    pub(crate) scale_pct: u32,
    pub(crate) font_face_epoch: u64,
}

pub(super) struct L1ParaMetrics<'a> {
    pub(super) sanitized_text: &'a str,
    pub(super) lines: &'a [TextLineMetrics],
    pub(super) char_x_offsets: &'a [f32],
    pub(super) dims: (f32, f32),
    pub(super) meta: (&'a CachedFaceMeta, &'a CachedFaceMeta),
    pub(super) has_rtl: bool,
}

pub(super) fn eval_l1_para_or_none(
    para: L1ParaMetrics<'_>,
    style: &TextStyle,
    max_width: Option<f32>,
) -> Option<((f32, f32), bool)> {
    if para.has_rtl
        && style.white_space.allows_wrap()
        && max_width.is_some_and(|w| para.dims.0 > w + 0.5)
    {
        return None;
    }
    Some(measure_paragraph_metrics(ParagraphMeasureInput {
        sanitized_text: para.sanitized_text,
        lines: para.lines,
        char_x_offsets: para.char_x_offsets,
        unwrapped_dims: para.dims,
        strut_meta: para.meta.0,
        line_meta: para.meta.1,
        style,
        max_width,
    }))
}

impl EllipsisStyleKey {
    pub(crate) fn from_style(style: &TextStyle, scale: f32, epoch: u64) -> Self {
        Self {
            font_family: style.font_family,
            font_weight: style.font_weight,
            italic: style.italic,
            variations: quantize_variations(style.variations),
            font_size_q: quantize_font_size(style.font_size),
            scale_pct: quantize_scale(scale),
            font_face_epoch: epoch,
        }
    }
}

/// Metrics-only unwrapped paragraph cache entry (stores zero glyph bitmaps).
#[derive(Clone)]
pub(crate) struct CachedMeasuredParagraph {
    pub(crate) sanitized_text: String,
    pub(crate) has_rtl: bool,
    pub(crate) measured_width: f32,
    pub(crate) measured_height: f32,
    pub(crate) char_x_offsets: Arc<[f32]>,
    pub(crate) lines: Arc<[TextLineMetrics]>,
    pub(crate) strut_meta: CachedFaceMeta,
    pub(crate) line_meta: CachedFaceMeta,
}

pub(crate) fn compute_hard_line_glyph_ranges(unwrapped: &ShapedTextLayout) -> Vec<(usize, usize)> {
    let mut ranges = Vec::with_capacity(unwrapped.lines.len().max(1));
    let glyphs = &unwrapped.glyphs;
    let mut g_cursor = 0_usize;
    for line in unwrapped.lines.iter() {
        let start = g_cursor;
        if line.end_char <= line.start_char {
            ranges.push((start, start));
            continue;
        }
        while g_cursor < glyphs.len() {
            let gs = glyphs[g_cursor].char_start as usize;
            if gs >= line.end_char {
                break;
            }
            g_cursor += 1;
        }
        ranges.push((start, g_cursor));
    }
    ranges
}

pub(crate) fn extract_merged_face_meta(
    ctx: &mut FontContext,
    style: &TextStyle,
    sanitized_text: &str,
) -> (CachedFaceMeta, CachedFaceMeta) {
    let (_, strut_meta) = ctx.resolve_strut(style.font_family, style.font_weight, style.italic);
    let mut merged = strut_meta.clone();
    ctx.ensure_stack_resolved(style.font_family);
    let candidates = ctx
        .resolved_stacks
        .get(&style.font_family)
        .map(|s| s.candidates.clone())
        .unwrap_or_default();
    let mut seen_chars = 0_usize;
    for ch in sanitized_text.chars() {
        if ch.is_control() || seen_chars > 64 {
            continue;
        }
        seen_chars += 1;
        if let Some(fm) =
            ctx.merged_face_meta_for_char(&candidates, ch, style.font_weight, style.italic)
        {
            merged.ascent_em = merged.ascent_em.max(fm.ascent_em);
            merged.descent_em = merged.descent_em.max(fm.descent_em);
            merged.line_gap_em = merged.line_gap_em.max(fm.line_gap_em);
        }
    }
    (strut_meta, merged)
}

pub(crate) fn shape_ellipsis_cached(
    ctx: &mut FontContext,
    style: &TextStyle,
    scale: f32,
    deferred: bool,
    key: EllipsisStyleKey,
    cache: &mut BoundedLruCache<EllipsisStyleKey, (f32, Arc<[RasterizedGlyph]>)>,
) -> (f32, Arc<[RasterizedGlyph]>) {
    if let Some(hit) = cache.get_and_touch(&key) {
        return hit;
    }
    let ellip_str = "…";
    let ellip_span = [SanitizedRichSpan {
        text: ellip_str.to_owned(),
        font_weight: style.font_weight,
        italic: style.italic,
        font_family: style.font_family,
        color: None,
        variations: style.variations,
    }];
    let mut ecfg = LineLayoutConfig::from_style(style, None, TextAlign::Left);
    ecfg.max_width = None;
    ecfg.clamp_width = None;
    ecfg.align = TextAlign::Left;
    ecfg.direction = TextDirection::Ltr;
    ecfg.white_space = WhiteSpaceMode::NoWrap;
    let (buf, _) = shape_rich_cosmic_buffer(ctx, &ellip_span, ellip_str, ecfg);
    let mut out = Vec::new();
    let mut width = 0.0_f32;
    if let Some(run) = buf.0.layout_runs().next() {
        for g in run.glyphs.iter() {
            if let Some(rg) = rasterize_single_cosmic_glyph(
                ctx,
                ellip_str,
                g,
                CosmicGlyphRange {
                    adj_x: width,
                    adj_w: g.w,
                    start_b: 0,
                    end_b: ellip_str.len(),
                    cs: 0,
                    ce: 0,
                },
                CosmicGlyphStyle {
                    safe_font_size: ecfg.font_size,
                    baseline_y: 0.0,
                    scale,
                    font_family: style.font_family,
                    req_w: style.font_weight,
                    span_vars: style.variations,
                },
                deferred,
            ) {
                out.push(rg);
            }
            width += g.w;
        }
    }
    let val = (width.max(ecfg.font_size * 0.5), Arc::from(out));
    cache.insert(key, val.clone());
    val
}

#[derive(Clone, Copy)]
pub(crate) struct LayoutResolveQuery {
    pub(crate) max_width: Option<f32>,
    pub(crate) eff_align: TextAlign,
    pub(crate) scale: f32,
    pub(crate) epoch: u64,
}
