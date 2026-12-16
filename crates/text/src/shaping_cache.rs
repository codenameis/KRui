//! Width-independent L1 paragraph shaping cache and per-style ellipsis cache helpers.

use crate::arithmetic_wrap::{measure_paragraph_metrics, wrap_cached_paragraph};
use crate::cache::{
    quantize_font_size, quantize_scale, quantize_variations, BoundedLruCache, L1MeasureKeyFields,
    L1ShapingKey, L1ShapingKeyFields, QuantizedVariations,
};
use crate::fallback::populate_fallback_unwrapped_metrics;
use crate::font_metrics::CachedFaceMeta;
use crate::font_stacks::{shape_rich_cosmic_buffer, FontContext, SanitizedRichSpan};
use crate::rasterize::{
    build_byte_to_char_table, measure_with_cosmic, rasterize_single_cosmic_glyph,
    shape_cosmic_runs_inner, LineLayoutConfig,
};
use crate::{
    build_shaped_layout, detect_has_rtl, RasterizedGlyph, ShapedTextLayout, TextEngine,
    TextLineMetrics,
};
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

    pub(crate) fn measure_styled_metrics(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        epoch: u64,
    ) -> (f32, f32) {
        let l1_m = L1MeasureKeyFields::from_text_style(style, epoch);
        let l1_m_hash = l1_m.hash_single(sanitized_text);
        let Self {
            measure_l1_cache,
            shaping_cache,
            perf,
            ..
        } = self;
        let mut needs_bidi = false;
        if let Some(m) =
            measure_l1_cache.touch_by_hash_ref(l1_m_hash, |k| l1_m.matches_key(sanitized_text, k))
        {
            if m.has_rtl
                && style.white_space.allows_wrap()
                && max_width.is_some_and(|w| m.measured_width > w + 0.5)
            {
                needs_bidi = true;
            } else {
                perf.l1_hits += 1;
                return measure_paragraph_metrics(
                    &m.sanitized_text,
                    &m.lines,
                    &m.char_x_offsets,
                    (m.measured_width, m.measured_height),
                    (&m.strut_meta, &m.line_meta),
                    style,
                    max_width,
                );
            }
        }
        if needs_bidi {
            return self.measure_bidi_cosmic_direct(sanitized_text, style, max_width);
        }
        let l1_s = L1ShapingKeyFields::from_text_style(style, 1.0, epoch);
        let l1_s_hash = l1_s.hash_single(sanitized_text);
        if let Some(l1) =
            shaping_cache.touch_by_hash_ref(l1_s_hash, |k| l1_s.matches_key(sanitized_text, k))
        {
            if l1.unwrapped.has_rtl
                && style.white_space.allows_wrap()
                && max_width.is_some_and(|w| l1.unwrapped.measured_width > w + 0.5)
            {
                needs_bidi = true;
            } else {
                perf.l1_hits += 1;
                return measure_paragraph_metrics(
                    &l1.unwrapped.sanitized_text,
                    &l1.unwrapped.lines,
                    &l1.unwrapped.char_x_offsets,
                    (l1.unwrapped.measured_width, l1.unwrapped.measured_height),
                    (&l1.strut_meta, &l1.line_meta),
                    style,
                    max_width,
                );
            }
        }
        if needs_bidi {
            return self.measure_bidi_cosmic_direct(sanitized_text, style, max_width);
        }
        let entry = self.populate_l1_measure_paragraph(sanitized_text, style);
        let out = if entry.has_rtl
            && style.white_space.allows_wrap()
            && max_width.is_some_and(|w| entry.measured_width > w + 0.5)
        {
            self.measure_bidi_cosmic_direct(sanitized_text, style, max_width)
        } else {
            measure_paragraph_metrics(
                &entry.sanitized_text,
                &entry.lines,
                &entry.char_x_offsets,
                (entry.measured_width, entry.measured_height),
                (&entry.strut_meta, &entry.line_meta),
                style,
                max_width,
            )
        };
        self.measure_l1_cache
            .insert(l1_m.into_owned(sanitized_text.to_owned()), entry);
        out
    }

    fn populate_l1_measure_paragraph(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
    ) -> CachedMeasuredParagraph {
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
        let has_rtl = detect_has_rtl(sanitized_text, style.direction);
        let (byte_to_char, char_count) = build_byte_to_char_table(sanitized_text);
        let (mut runs_out, strut_meta, line_meta, glyph_count) = self.with_font_context(|ctx| {
            shape_cosmic_runs_inner(
                ctx,
                &spans,
                sanitized_text,
                &byte_to_char,
                char_count,
                cfg,
                1.0,
                false,
            )
        });
        if glyph_count == 0 && !sanitized_text.trim().is_empty() {
            let fallback_lh = cfg
                .line_height
                .resolve_px(cfg.font_size, cfg.font_size * 1.2);
            let (mw, mh) = populate_fallback_unwrapped_metrics(
                sanitized_text,
                cfg.font_size,
                fallback_lh,
                has_rtl,
                &mut runs_out.char_x_offsets,
                &mut runs_out.lines,
            );
            runs_out.measured_width = mw;
            runs_out.measured_height = mh;
        }
        CachedMeasuredParagraph {
            sanitized_text: sanitized_text.to_owned(),
            has_rtl,
            measured_width: runs_out.measured_width,
            measured_height: runs_out.measured_height,
            char_x_offsets: Arc::from(runs_out.char_x_offsets),
            lines: Arc::from(runs_out.lines),
            strut_meta,
            line_meta,
        }
    }

    fn measure_bidi_cosmic_direct(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
    ) -> (f32, f32) {
        self.perf.shape_calls += 1;
        let spans = [SanitizedRichSpan {
            text: sanitized_text.to_owned(),
            font_weight: style.font_weight,
            italic: style.italic,
            font_family: style.font_family,
            color: None,
            variations: style.variations,
        }];
        let eff_align = if max_width.is_some() {
            style.text_align
        } else {
            TextAlign::Left
        };
        let cfg = LineLayoutConfig::from_style(style, max_width, eff_align);
        self.with_font_context(|ctx| measure_with_cosmic(ctx, &spans, sanitized_text, cfg))
    }
}
