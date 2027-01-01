mod ellipsis;
mod glyph_decode;

use self::ellipsis::{LineEllipsisSpec, maybe_apply_line_ellipsis};
pub(crate) use self::glyph_decode::{
    CosmicGlyphRange, CosmicGlyphStyle, rasterize_deferred_desc, rasterize_single_cosmic_glyph,
};
use crate::TextLineMetrics;
use crate::font_metrics::{CachedFaceMeta, LineBoxMetrics, LineEdgeRole, compute_w3c_line_box};
use crate::font_stacks::{FontContext, SanitizedRichSpan, shape_rich_cosmic_buffer};
pub use crate::font_var_raster::{DecodedGlyphBitmap, decode_swash_image};
use crate::font_var_raster::{resolve_active_fvar_settings, varied_glyph_advance_px};
use crate::line_layout::{LineLayoutConfig, ShapedRunsOutput};
use krui_style::{FontFamilyStack, FontVariationList};

pub(crate) fn measure_with_cosmic(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    sanitized_text: &str,
    cfg: LineLayoutConfig,
) -> (f32, f32, bool) {
    let ((buffer, line_offsets), strut_meta) =
        shape_rich_cosmic_buffer(ctx, spans, sanitized_text, cfg);
    let max_lines = cfg.line_clamp.map_or(usize::MAX, |n| (n as usize).max(1));
    let runs_count = buffer.layout_runs().count();
    let kept_runs = runs_count.min(max_lines);
    let trailing_nl = is_trailing_nl_needed(
        &buffer,
        &line_offsets,
        sanitized_text,
        max_lines,
        runs_count,
    );
    let total_lines = (kept_runs + usize::from(trailing_nl)).max(1);
    let (mut mw, mut mh, mut glyph_count, mut kept_non_ws) = (0.0_f32, 0.0_f32, 0_usize, false);
    for (idx, run) in buffer.layout_runs().take(max_lines).enumerate() {
        let line_meta = merge_run_face_meta(ctx, &strut_meta, &run);
        let lbox = compute_w3c_line_box(
            &line_meta,
            cfg.font_size,
            cfg.line_height,
            cfg.text_box_trim,
            cfg.text_box_edge,
            LineEdgeRole::for_line(idx, total_lines),
        );
        mw = mw.max(compute_run_varied_width(
            ctx,
            spans,
            &run,
            cfg.letter_spacing_px,
        ));
        mh += lbox.line_height;
        glyph_count += run.glyphs.len();
        kept_non_ws |= run.text.chars().any(|c| !c.is_whitespace());
    }
    if trailing_nl || runs_count == 0 {
        let lbox = compute_w3c_line_box(
            &strut_meta,
            cfg.font_size,
            cfg.line_height,
            cfg.text_box_trim,
            cfg.text_box_edge,
            if runs_count == 0 {
                LineEdgeRole::Single
            } else {
                LineEdgeRole::Last
            },
        );
        mh += lbox.line_height;
    }
    let needs_fallback =
        glyph_count == 0 && (kept_runs == 0 || kept_non_ws) && !sanitized_text.trim().is_empty();
    (mw, mh, needs_fallback)
}

fn compute_run_varied_width(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    run: &cosmic_text::LayoutRun<'_>,
    letter_spacing_px: f32,
) -> f32 {
    let mut delta = 0.0_f32;
    for g in run.glyphs.iter() {
        let (w, vars) = span_weight_and_vars(spans, g.metadata);
        let meta = ctx.ensure_face_meta(g.font_id);
        let active = resolve_active_fvar_settings(&meta, g.font_size, w, vars);
        let mut gw = g.w;
        if !active.is_empty()
            && !g.level.is_rtl()
            && let Some(font) = ctx.font_system.get_font(g.font_id)
            && let Some(new_adv) = varied_glyph_advance_px(&font, g.glyph_id, g.font_size, &active)
        {
            gw = new_adv;
        }
        delta += (gw + letter_spacing_px).max(0.0) - g.w;
    }
    (run.line_w + delta).max(0.0)
}

fn span_weight_and_vars(spans: &[SanitizedRichSpan], meta_idx: usize) -> (u16, FontVariationList) {
    spans
        .get(meta_idx)
        .map_or((400, FontVariationList::EMPTY), |s| {
            (s.font_weight, s.variations)
        })
}

pub(crate) fn build_byte_to_char_table(sanitized_text: &str) -> (Vec<usize>, usize) {
    let mut byte_to_char = vec![0_usize; sanitized_text.len() + 1];
    let mut char_count = 0_usize;
    for (b_idx, ch) in sanitized_text.char_indices() {
        let next_b = b_idx + ch.len_utf8();
        for slot in &mut byte_to_char[b_idx..next_b] {
            *slot = char_count;
        }
        char_count += 1;
    }
    if let Some(last) = byte_to_char.last_mut() {
        *last = char_count;
    }
    (byte_to_char, char_count)
}

#[derive(Clone, Copy)]
pub(crate) struct PreparedShapingInput<'a> {
    pub(crate) spans: &'a [SanitizedRichSpan],
    pub(crate) text: &'a str,
    pub(crate) byte_to_char: &'a [usize],
    pub(crate) char_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GlyphOutputMode {
    MeasureOnly,
    EagerBitmap,
    Deferred,
}

pub(crate) struct CosmicShapeRuns {
    pub(crate) out: ShapedRunsOutput,
    pub(crate) strut_meta: CachedFaceMeta,
    pub(crate) line_meta: CachedFaceMeta,
    pub(crate) glyph_count: usize,
    pub(crate) had_no_runs: bool,
}

pub(crate) fn shape_cosmic_runs_inner(
    ctx: &mut FontContext,
    input: PreparedShapingInput<'_>,
    cfg: LineLayoutConfig,
    scale: f32,
    mode: GlyphOutputMode,
) -> CosmicShapeRuns {
    let (spans, sanitized_text, char_count) = (input.spans, input.text, input.char_count);
    let mut out = ShapedRunsOutput {
        char_x_offsets: vec![0.0; char_count + 1],
        char_line_indices: vec![0; char_count + 1],
        lines: Vec::new(),
        glyphs: Vec::new(),
        cluster_spans: Vec::new(),
        measured_width: 0.0,
        measured_height: 0.0,
    };
    let mut visited = vec![0_u8; char_count + 1];
    let ((buffer, line_offsets), strut_meta) =
        shape_rich_cosmic_buffer(ctx, spans, sanitized_text, cfg);
    let mut merged_line_meta = strut_meta.clone();
    let mut glyph_count = 0_usize;
    let max_lines = cfg.line_clamp.map_or(usize::MAX, |n| (n as usize).max(1));
    let runs_count = buffer.layout_runs().count();
    let trailing_nl = is_trailing_nl_needed(
        &buffer,
        &line_offsets,
        sanitized_text,
        max_lines,
        runs_count,
    );
    let total_lines = (runs_count.min(max_lines) + usize::from(trailing_nl)).max(1);
    let base_fam = spans
        .first()
        .map_or(FontFamilyStack::FluentUI, |s| s.font_family);
    let mut cur_y = 0.0_f32;
    for (line_idx, run) in buffer.layout_runs().take(max_lines).enumerate() {
        let base_b = line_offsets.get(run.line_i).copied().unwrap_or(0);
        let line_meta = merge_run_face_meta(ctx, &strut_meta, &run);
        merged_line_meta.ascent_em = merged_line_meta.ascent_em.max(line_meta.ascent_em);
        merged_line_meta.descent_em = merged_line_meta.descent_em.max(line_meta.descent_em);
        merged_line_meta.line_gap_em = merged_line_meta.line_gap_em.max(line_meta.line_gap_em);
        let lbox = compute_w3c_line_box(
            &line_meta,
            cfg.font_size,
            cfg.line_height,
            cfg.text_box_trim,
            cfg.text_box_edge,
            LineEdgeRole::for_line(line_idx, total_lines),
        );
        glyph_count += run.glyphs.len();
        cur_y = layout_and_ellipsis_run(
            ctx,
            input,
            &run,
            RunLayoutInput {
                line_idx,
                base_b,
                max_lines,
                runs_count,
                cur_y,
                lbox,
                cfg,
                scale,
                base_fam,
                mode,
            },
            &mut visited,
            &mut out,
        );
    }
    finalize_cosmic_runs(
        char_count,
        FinalizeRunsInput {
            strut_meta: &strut_meta,
            cfg,
            cur_y,
            was_empty: runs_count == 0,
            trailing_nl,
        },
        &mut visited,
        &mut out,
    );
    CosmicShapeRuns {
        out,
        strut_meta,
        line_meta: merged_line_meta,
        glyph_count,
        had_no_runs: runs_count == 0,
    }
}

#[derive(Clone, Copy)]
struct RunLayoutInput {
    line_idx: usize,
    base_b: usize,
    max_lines: usize,
    runs_count: usize,
    cur_y: f32,
    lbox: LineBoxMetrics,
    cfg: LineLayoutConfig,
    scale: f32,
    base_fam: FontFamilyStack,
    mode: GlyphOutputMode,
}

fn layout_and_ellipsis_run(
    ctx: &mut FontContext,
    input: PreparedShapingInput<'_>,
    run: &cosmic_text::LayoutRun<'_>,
    req: RunLayoutInput,
    visited: &mut [u8],
    out: &mut ShapedRunsOutput,
) -> f32 {
    let rasterize_glyphs = req.mode != GlyphOutputMode::MeasureOnly;
    let deferred = req.mode == GlyphOutputMode::Deferred;
    let glyph_start = out.glyphs.len();
    let (line_origin_x, glyph_advances) = rasterize_single_cosmic_run(
        ctx,
        input,
        RunSpanMeta {
            line_idx: req.line_idx,
            base_b: req.base_b,
            line_top: req.cur_y,
            lbox: req.lbox,
            cfg: req.cfg,
            scale: req.scale,
            default_family: req.base_fam,
            rasterize_glyphs,
            deferred,
        },
        run,
        visited,
        out,
    );
    if rasterize_glyphs {
        let para_slice = input.text.get(req.base_b..).unwrap_or(input.text);
        let is_rtl = paragraph_base_is_rtl(para_slice, req.cfg.direction);
        maybe_apply_line_ellipsis(
            ctx,
            input.spans,
            req.cfg,
            LineEllipsisSpec {
                line_idx: req.line_idx,
                max_lines: req.max_lines,
                runs_count: req.runs_count,
                glyph_start,
                baseline_y: req.cur_y + req.lbox.baseline_offset,
                scale: req.scale,
                default_family: req.base_fam,
                deferred,
                is_rtl,
                line_origin_x,
                glyph_advances: &glyph_advances,
            },
            out,
        );
    }
    req.cur_y + req.lbox.line_height
}

#[derive(Clone, Copy)]
struct FinalizeRunsInput<'a> {
    strut_meta: &'a CachedFaceMeta,
    cfg: LineLayoutConfig,
    cur_y: f32,
    was_empty: bool,
    trailing_nl: bool,
}

fn finalize_cosmic_runs(
    char_count: usize,
    req: FinalizeRunsInput<'_>,
    visited: &mut [u8],
    out: &mut ShapedRunsOutput,
) {
    let need_trailing = req.was_empty
        || (req.trailing_nl && out.lines.last().is_none_or(|l| l.start_char < char_count));
    if need_trailing {
        let idx = out.lines.len();
        let lbox = compute_w3c_line_box(
            req.strut_meta,
            req.cfg.font_size,
            req.cfg.line_height,
            req.cfg.text_box_trim,
            req.cfg.text_box_edge,
            if idx == 0 {
                LineEdgeRole::Single
            } else {
                LineEdgeRole::Last
            },
        );
        out.lines.push(TextLineMetrics {
            line_index: idx,
            line_top: req.cur_y,
            line_height: lbox.line_height,
            baseline_y: req.cur_y + lbox.baseline_offset,
            ascent: lbox.ascent,
            descent: lbox.descent,
            line_width: 0.0,
            start_char: char_count,
            end_char: char_count,
            is_rtl: req.cfg.direction == krui_style::TextDirection::Rtl,
        });
        out.measured_height = out.measured_height.max(req.cur_y + lbox.line_height);
        if char_count < out.char_x_offsets.len() {
            out.char_x_offsets[char_count] = 0.0;
            out.char_line_indices[char_count] = idx;
            visited[char_count] = 1;
        }
    }
    for (i, &vis) in visited.iter().enumerate().take(char_count + 1).skip(1) {
        if vis == 0 {
            out.char_x_offsets[i] = out.char_x_offsets[i - 1];
            out.char_line_indices[i] = out.char_line_indices[i - 1];
        }
    }
}

mod runs;
pub(crate) use self::runs::detect_has_rtl;
use self::runs::{
    RunSpanMeta, is_trailing_nl_needed, merge_run_face_meta, paragraph_base_is_rtl,
    rasterize_single_cosmic_run,
};

pub(crate) fn build_shaped_layout(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    sanitized_text: String,
    cfg: LineLayoutConfig,
    scale: f32,
    deferred: bool,
) -> crate::ShapedTextLayout {
    build_shaped_layout_with_meta(ctx, spans, sanitized_text, cfg, scale, deferred).0
}

pub(crate) fn build_shaped_layout_with_meta(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    sanitized_text: String,
    cfg: LineLayoutConfig,
    scale: f32,
    deferred: bool,
) -> (crate::ShapedTextLayout, CachedFaceMeta, CachedFaceMeta) {
    use crate::fallback::{FallbackGlyphOpts, populate_fallback_glyphs};
    use crate::font_stacks::is_cjk_or_hangul;
    use std::sync::Arc;
    use unicode_segmentation::UnicodeSegmentation;
    let grapheme_count = sanitized_text.graphemes(true).count();
    let has_rtl = detect_has_rtl(&sanitized_text, cfg.direction);
    let has_cjk_or_hangul = sanitized_text.chars().any(is_cjk_or_hangul);
    let (byte_to_char, char_count) = build_byte_to_char_table(&sanitized_text);
    let mode = if deferred {
        GlyphOutputMode::Deferred
    } else {
        GlyphOutputMode::EagerBitmap
    };
    let input = PreparedShapingInput {
        spans,
        text: &sanitized_text,
        byte_to_char: &byte_to_char,
        char_count,
    };
    let CosmicShapeRuns {
        out: mut runs_out,
        strut_meta,
        line_meta,
        glyph_count,
        had_no_runs,
    } = shape_cosmic_runs_inner(ctx, input, cfg, scale, mode);
    let base_fam = spans
        .first()
        .map_or(FontFamilyStack::FluentUI, |s| s.font_family);
    let kept_non_ws = runs_out.lines.iter().any(|l| {
        sanitized_text
            .chars()
            .skip(l.start_char)
            .take(l.end_char.saturating_sub(l.start_char))
            .any(|c| !c.is_whitespace())
    });
    if glyph_count == 0 && (had_no_runs || kept_non_ws) && !sanitized_text.trim().is_empty() {
        let fallback_lh = crate::cache::sanitize_line_height(cfg.line_height, cfg.font_size)
            .resolve_px(cfg.font_size, cfg.font_size * 1.2);
        populate_fallback_glyphs(
            &sanitized_text,
            FallbackGlyphOpts {
                font_size: cfg.font_size,
                line_height_px: fallback_lh,
                scale,
                font_family: base_fam,
                has_rtl,
                max_width: cfg.max_width,
            },
            &mut runs_out,
        );
    }
    (
        crate::ShapedTextLayout {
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
        },
        strut_meta,
        line_meta,
    )
}

#[cfg(all(test, feature = "system-fonts"))]
mod tests {
    use crate::TextEngine;
    use krui_style::TextStyle;
    use std::sync::Arc;

    #[test]
    fn glyph_bitmap_interning_shares_arc_across_paragraphs() {
        let mut engine = TextEngine::new_isolated();
        let style = TextStyle::default();
        let a = engine.shape_styled_text("Hello KRui", &style, None, 1.0);
        let b = engine.shape_styled_text("Hello World", &style, None, 1.0);
        let ga = a.glyphs.first().expect("first glyph A");
        let gb = b.glyphs.first().expect("first glyph B");
        assert!(Arc::ptr_eq(&ga.alpha_mask, &gb.alpha_mask));
        assert!(engine.with_font_context(|ctx| ctx.glyph_bitmap_cache.len() > 0));
    }
}
