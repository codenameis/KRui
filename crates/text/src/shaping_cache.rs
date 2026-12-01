//! Width-independent L1 paragraph shaping cache and per-style ellipsis cache helpers.

use crate::arithmetic_wrap::wrap_cached_paragraph;
use crate::cache::{
    quantize_font_size, quantize_scale, quantize_variations, BoundedLruCache, L1ShapingKey,
    QuantizedVariations,
};
use crate::font_metrics::CachedFaceMeta;
use crate::font_stacks::{shape_rich_cosmic_buffer, FontContext, SanitizedRichSpan};
use crate::rasterize::{rasterize_single_cosmic_glyph, LineLayoutConfig};
use crate::{build_shaped_layout, RasterizedGlyph, ShapedTextLayout, TextEngine};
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

#[derive(Clone)]
pub(crate) struct CachedShapedParagraph {
    pub(crate) unwrapped: ShapedTextLayout,
    pub(crate) strut_meta: CachedFaceMeta,
    pub(crate) line_meta: CachedFaceMeta,
    pub(crate) hard_line_glyph_ranges: Vec<(usize, usize)>,
}

pub(crate) fn compute_hard_line_glyph_ranges(unwrapped: &ShapedTextLayout) -> Vec<(usize, usize)> {
    let mut ranges = Vec::with_capacity(unwrapped.lines.len().max(1));
    let glyphs = &unwrapped.glyphs;
    let mut g_cursor = 0_usize;
    for line in unwrapped.lines.iter() {
        let start = g_cursor;
        while g_cursor < glyphs.len() {
            let g = &glyphs[g_cursor];
            let gs = g.char_start as usize;
            let ge = g.char_end as usize;
            let in_range = (gs >= line.start_char && gs < line.end_char)
                || (gs == ge && gs >= line.start_char && gs <= line.end_char);
            if !in_range && g_cursor > start && gs >= line.end_char {
                break;
            }
            if gs >= line.end_char && line.end_char > line.start_char {
                break;
            }
            if gs < line.start_char {
                g_cursor += 1;
                continue;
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
                (width, g.w, 0, ellip_str.len(), 0, 0),
                (
                    ecfg.font_size,
                    0.0,
                    scale,
                    style.font_family,
                    style.font_weight,
                    style.variations,
                ),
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

impl TextEngine {
    pub(crate) fn resolve_styled_layout(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        eff_align: TextAlign,
        scale: f32,
        epoch: u64,
    ) -> ShapedTextLayout {
        let l1_key = L1ShapingKey::from_text_style(sanitized_text.to_owned(), style, scale, epoch);
        if let Some(l1) = self.shaping_cache.get_and_touch(&l1_key) {
            let needs_bidi = l1.unwrapped.has_rtl
                && style.white_space.allows_wrap()
                && max_width.is_some_and(|w| l1.unwrapped.measured_width > w + 0.5);
            if !needs_bidi {
                self.perf.l1_hits += 1;
                self.perf.wrap_calls += 1;
                let ellipsis = self.resolve_ellipsis_if_needed(style, max_width, scale, epoch);
                return wrap_cached_paragraph(
                    &l1,
                    style,
                    max_width,
                    eff_align,
                    scale,
                    ellipsis.as_ref(),
                );
            }
            return self.shape_cosmic_direct(sanitized_text, style, max_width, eff_align, scale);
        }
        let l1 = self.populate_l1_paragraph(sanitized_text, style, scale);
        self.shaping_cache.insert(l1_key, l1.clone());
        let needs_bidi = l1.unwrapped.has_rtl
            && style.white_space.allows_wrap()
            && max_width.is_some_and(|w| l1.unwrapped.measured_width > w + 0.5);
        if needs_bidi {
            return self.shape_cosmic_direct(sanitized_text, style, max_width, eff_align, scale);
        }
        self.perf.wrap_calls += 1;
        let ellipsis = self.resolve_ellipsis_if_needed(style, max_width, scale, epoch);
        wrap_cached_paragraph(&l1, style, max_width, eff_align, scale, ellipsis.as_ref())
    }

    fn resolve_ellipsis_if_needed(
        &mut self,
        style: &TextStyle,
        max_width: Option<f32>,
        scale: f32,
        epoch: u64,
    ) -> Option<(f32, Arc<[RasterizedGlyph]>)> {
        let needed =
            (style.text_overflow_ellipsis && max_width.is_some()) || style.line_clamp.is_some();
        if !needed {
            return None;
        }
        let ek = EllipsisStyleKey::from_style(style, scale, epoch);
        if let Some(hit) = self.ellipsis_cache.get_and_touch(&ek) {
            return Some(hit);
        }
        let mut cache = BoundedLruCache::with_capacity(1);
        let val = self.with_font_context(|ctx| {
            shape_ellipsis_cached(ctx, style, scale, ek.clone(), &mut cache)
        });
        self.ellipsis_cache.insert(ek, val.clone());
        Some(val)
    }

    fn populate_l1_paragraph(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
        scale: f32,
    ) -> CachedShapedParagraph {
        self.perf.shape_calls += 1;
        let spans = [SanitizedRichSpan {
            text: sanitized_text.to_owned(),
            font_weight: style.font_weight,
            italic: style.italic,
            font_family: style.font_family,
            color: None,
            variations: style.variations,
        }];
        let mut un_style = *style;
        un_style.text_align = TextAlign::Left;
        un_style.text_overflow_ellipsis = false;
        un_style.line_clamp = None;
        let cfg = LineLayoutConfig::from_style(&un_style, None, TextAlign::Left);
        let (unwrapped, strut_meta, line_meta) = self.with_font_context(|ctx| {
            let layout = build_shaped_layout(ctx, &spans, sanitized_text.to_owned(), cfg, scale);
            let (s_meta, m_meta) = extract_merged_face_meta(ctx, style, sanitized_text);
            (layout, s_meta, m_meta)
        });
        let hard_line_glyph_ranges = compute_hard_line_glyph_ranges(&unwrapped);
        CachedShapedParagraph {
            unwrapped,
            strut_meta,
            line_meta,
            hard_line_glyph_ranges,
        }
    }

    fn shape_cosmic_direct(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        eff_align: TextAlign,
        scale: f32,
    ) -> ShapedTextLayout {
        self.perf.shape_calls += 1;
        let spans = [SanitizedRichSpan {
            text: sanitized_text.to_owned(),
            font_weight: style.font_weight,
            italic: style.italic,
            font_family: style.font_family,
            color: None,
            variations: style.variations,
        }];
        let cfg = LineLayoutConfig::from_style(style, max_width, eff_align);
        self.with_font_context(|ctx| {
            build_shaped_layout(ctx, &spans, sanitized_text.to_owned(), cfg, scale)
        })
    }
}
