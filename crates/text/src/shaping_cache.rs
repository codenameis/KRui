//! Width-independent L1 paragraph shaping cache and per-style ellipsis cache helpers.

pub(crate) use crate::arithmetic_wrap::CachedShapedParagraph;
use crate::arithmetic_wrap::wrap_cached_paragraph;
use crate::cache::{L1MeasureKeyFields, L1ShapingKey, L1ShapingKeyFields};
use crate::fallback::populate_fallback_unwrapped_metrics;
use crate::font_stacks::SanitizedRichSpan;
use crate::line_layout::LineLayoutConfig;
use crate::rasterize::{
    CosmicShapeRuns, GlyphOutputMode, PreparedShapingInput, build_byte_to_char_table,
    measure_with_cosmic, shape_cosmic_runs_inner,
};
use crate::{
    RasterizedGlyph, ShapedTextLayout, TextEngine, build_shaped_layout,
    build_shaped_layout_with_meta, detect_has_rtl,
};
use krui_style::{TextAlign, TextStyle};
use std::sync::Arc;

mod paragraph;
pub(crate) use self::paragraph::{
    CachedMeasuredParagraph, EllipsisStyleKey, LayoutResolveQuery, compute_hard_line_glyph_ranges,
    shape_ellipsis,
};
use self::paragraph::{L1ParaMetrics, eval_l1_para_or_none, needs_bidi_direct};

type EllipsisResult = (Option<(f32, Arc<[RasterizedGlyph]>)>, u64);

impl TextEngine {
    pub(crate) fn resolve_styled_layout(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
        query: LayoutResolveQuery,
    ) -> (ShapedTextLayout, u64) {
        let LayoutResolveQuery {
            max_width,
            eff_align,
            scale,
            epoch,
        } = query;
        let has_rtl = detect_has_rtl(sanitized_text, style.direction);
        if needs_bidi_direct(has_rtl, 0.0, style, max_width) {
            return self.shape_cosmic_direct(sanitized_text, style, max_width, eff_align, scale);
        }
        let mut l1_key =
            L1ShapingKey::from_text_style(sanitized_text.to_owned(), style, scale, epoch);
        if let Some(l1) = self.shaping_cache.get_and_touch(&l1_key) {
            if !needs_bidi_direct(
                l1.unwrapped.has_rtl,
                l1.unwrapped.measured_width,
                style,
                max_width,
            ) {
                self.perf.l1_hits += 1;
                self.perf.wrap_calls += 1;
                let (ellipsis, ell_epoch) =
                    self.resolve_ellipsis_if_needed(style, max_width, scale, epoch);
                if ell_epoch != epoch {
                    return self.shape_cosmic_direct(
                        sanitized_text,
                        style,
                        max_width,
                        eff_align,
                        scale,
                    );
                }
                return (
                    wrap_cached_paragraph(
                        &l1,
                        style,
                        max_width,
                        eff_align,
                        scale,
                        ellipsis.as_ref(),
                    ),
                    epoch,
                );
            }
            return self.shape_cosmic_direct(sanitized_text, style, max_width, eff_align, scale);
        }
        let (l1, post_epoch) = self.populate_l1_paragraph(sanitized_text, style, scale);
        l1_key.font_face_epoch = post_epoch;
        self.shaping_cache.insert(l1_key, l1.clone());
        if needs_bidi_direct(
            l1.unwrapped.has_rtl,
            l1.unwrapped.measured_width,
            style,
            max_width,
        ) {
            return self.shape_cosmic_direct(sanitized_text, style, max_width, eff_align, scale);
        }
        self.perf.wrap_calls += 1;
        let (ellipsis, ell_epoch) =
            self.resolve_ellipsis_if_needed(style, max_width, scale, post_epoch);
        if ell_epoch != post_epoch {
            return self.shape_cosmic_direct(sanitized_text, style, max_width, eff_align, scale);
        }
        (
            wrap_cached_paragraph(&l1, style, max_width, eff_align, scale, ellipsis.as_ref()),
            post_epoch,
        )
    }

    fn resolve_ellipsis_if_needed(
        &mut self,
        style: &TextStyle,
        max_width: Option<f32>,
        scale: f32,
        epoch: u64,
    ) -> EllipsisResult {
        let needed =
            (style.text_overflow_ellipsis && max_width.is_some()) || style.line_clamp.is_some();
        if !needed {
            return (None, epoch);
        }
        let mut ek = EllipsisStyleKey::from_style(style, scale, epoch);
        if let Some(hit) = self.ellipsis_cache.get_and_touch(&ek) {
            return (Some(hit), epoch);
        }
        let deferred = self.uses_deferred_glyphs();
        let (val, post_epoch) =
            self.with_font_context_and_epoch(|ctx| shape_ellipsis(ctx, style, scale, deferred));
        ek.font_face_epoch = post_epoch;
        self.ellipsis_cache.insert(ek, val.clone());
        (Some(val), post_epoch)
    }

    fn populate_l1_paragraph(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
        scale: f32,
    ) -> (CachedShapedParagraph, u64) {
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
        let deferred = self.uses_deferred_glyphs();
        let ((unwrapped, strut_meta, line_meta), post_epoch) =
            self.with_font_context_and_epoch(|ctx| {
                build_shaped_layout_with_meta(
                    ctx,
                    &spans,
                    sanitized_text.to_owned(),
                    cfg,
                    scale,
                    deferred,
                )
            });
        let hard_line_glyph_ranges = compute_hard_line_glyph_ranges(&unwrapped);
        (
            CachedShapedParagraph {
                unwrapped,
                strut_meta,
                line_meta,
                hard_line_glyph_ranges,
            },
            post_epoch,
        )
    }

    fn shape_cosmic_direct(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        eff_align: TextAlign,
        scale: f32,
    ) -> (ShapedTextLayout, u64) {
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
        let deferred = self.uses_deferred_glyphs();
        self.with_font_context_and_epoch(|ctx| {
            build_shaped_layout(ctx, &spans, sanitized_text.to_owned(), cfg, scale, deferred)
        })
    }

    pub(crate) fn measure_styled_metrics(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        epoch: u64,
    ) -> ((f32, f32), bool, u64) {
        let has_rtl = detect_has_rtl(sanitized_text, style.direction);
        if needs_bidi_direct(has_rtl, 0.0, style, max_width) {
            let (dims, bidi_epoch) =
                self.measure_bidi_cosmic_direct(sanitized_text, style, max_width);
            return (dims, false, bidi_epoch);
        }
        let mut l1_m = L1MeasureKeyFields::from_text_style(style, epoch);
        if let Some(hit) = self.try_cached_l1_measure(sanitized_text, style, max_width, l1_m) {
            return hit;
        }
        let (entry, post_epoch) = self.populate_l1_measure_paragraph(sanitized_text, style);
        l1_m.meta.font_face_epoch = post_epoch;
        let (out, out_epoch) = eval_l1_para_or_none(
            L1ParaMetrics {
                sanitized_text: &entry.sanitized_text,
                lines: &entry.lines,
                char_x_offsets: &entry.char_x_offsets,
                clusters: crate::arithmetic_wrap::ClusterSpans::Spans(&entry.cluster_spans),
                dims: (entry.measured_width, entry.measured_height),
                meta: (&entry.strut_meta, &entry.line_meta),
                has_rtl: entry.has_rtl,
            },
            style,
            max_width,
        )
        .map_or_else(
            || {
                let (dims, bidi_epoch) =
                    self.measure_bidi_cosmic_direct(sanitized_text, style, max_width);
                ((dims, false), bidi_epoch)
            },
            |res| (res, post_epoch),
        );
        self.measure_l1_cache
            .insert(l1_m.into_owned(sanitized_text.to_owned()), entry);
        (out.0, out.1, out_epoch)
    }

    fn try_cached_l1_measure(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
        l1_m: L1MeasureKeyFields,
    ) -> Option<((f32, f32), bool, u64)> {
        let l1_m_hash = l1_m.hash_single(sanitized_text);
        let mut needs_bidi = false;
        if let Some(m) = self
            .measure_l1_cache
            .touch_by_hash_ref(l1_m_hash, |k| l1_m.matches_key(sanitized_text, k))
        {
            if let Some(res) = eval_l1_para_or_none(
                L1ParaMetrics {
                    sanitized_text: &m.sanitized_text,
                    lines: &m.lines,
                    char_x_offsets: &m.char_x_offsets,
                    clusters: crate::arithmetic_wrap::ClusterSpans::Spans(&m.cluster_spans),
                    dims: (m.measured_width, m.measured_height),
                    meta: (&m.strut_meta, &m.line_meta),
                    has_rtl: m.has_rtl,
                },
                style,
                max_width,
            ) {
                self.perf.l1_hits += 1;
                return Some((res.0, res.1, l1_m.meta.font_face_epoch));
            }
            needs_bidi = true;
        }
        if needs_bidi {
            let (dims, bidi_epoch) =
                self.measure_bidi_cosmic_direct(sanitized_text, style, max_width);
            return Some((dims, false, bidi_epoch));
        }
        let l1_s = L1ShapingKeyFields::from_text_style(style, 1.0, l1_m.meta.font_face_epoch);
        let l1_s_hash = l1_s.hash_single(sanitized_text);
        if let Some(l1) = self
            .shaping_cache
            .touch_by_hash_ref(l1_s_hash, |k| l1_s.matches_key(sanitized_text, k))
        {
            if let Some(res) = eval_l1_para_or_none(
                L1ParaMetrics {
                    sanitized_text: &l1.unwrapped.sanitized_text,
                    lines: &l1.unwrapped.lines,
                    char_x_offsets: &l1.unwrapped.char_x_offsets,
                    clusters: crate::arithmetic_wrap::ClusterSpans::Glyphs(&l1.unwrapped.glyphs),
                    dims: (l1.unwrapped.measured_width, l1.unwrapped.measured_height),
                    meta: (&l1.strut_meta, &l1.line_meta),
                    has_rtl: l1.unwrapped.has_rtl,
                },
                style,
                max_width,
            ) {
                self.perf.l1_hits += 1;
                return Some((res.0, res.1, l1_m.meta.font_face_epoch));
            }
            needs_bidi = true;
        }
        needs_bidi.then(|| {
            let (dims, bidi_epoch) =
                self.measure_bidi_cosmic_direct(sanitized_text, style, max_width);
            (dims, false, bidi_epoch)
        })
    }

    fn populate_l1_measure_paragraph(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
    ) -> (CachedMeasuredParagraph, u64) {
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
        let (
            CosmicShapeRuns {
                out: mut runs_out,
                strut_meta,
                line_meta,
                glyph_count,
                ..
            },
            post_epoch,
        ) = self.with_font_context_and_epoch(|ctx| {
            shape_cosmic_runs_inner(
                ctx,
                PreparedShapingInput {
                    spans: &spans,
                    text: sanitized_text,
                    byte_to_char: &byte_to_char,
                    char_count,
                },
                cfg,
                1.0,
                GlyphOutputMode::MeasureOnly,
            )
        });
        if glyph_count == 0 && !sanitized_text.trim().is_empty() {
            let fallback_lh = crate::cache::sanitize_line_height(cfg.line_height, cfg.font_size)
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
        (
            CachedMeasuredParagraph {
                sanitized_text: sanitized_text.to_owned(),
                has_rtl,
                measured_width: runs_out.measured_width,
                measured_height: runs_out.measured_height,
                char_x_offsets: Arc::from(runs_out.char_x_offsets),
                cluster_spans: Arc::from(runs_out.cluster_spans),
                lines: Arc::from(runs_out.lines),
                strut_meta,
                line_meta,
            },
            post_epoch,
        )
    }

    fn measure_bidi_cosmic_direct(
        &mut self,
        sanitized_text: &str,
        style: &TextStyle,
        max_width: Option<f32>,
    ) -> ((f32, f32), u64) {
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
        self.with_font_context_and_epoch(|ctx| {
            let (mw, mh, needs_fallback) = measure_with_cosmic(ctx, &spans, sanitized_text, cfg);
            if needs_fallback {
                let fallback_lh =
                    crate::cache::sanitize_line_height(cfg.line_height, cfg.font_size)
                        .resolve_px(cfg.font_size, cfg.font_size * 1.2);
                crate::fallback::measure_fallback_dimensions(
                    sanitized_text,
                    cfg.font_size,
                    fallback_lh,
                    cfg.max_width,
                )
            } else {
                (mw, mh)
            }
        })
    }
}
