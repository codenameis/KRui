mod ellipsis;
mod glyph_decode;

use self::ellipsis::{maybe_apply_line_ellipsis, LineEllipsisSpec};
pub(crate) use self::glyph_decode::{
    rasterize_deferred_desc, rasterize_single_cosmic_glyph, CosmicGlyphRange, CosmicGlyphStyle,
};
use crate::font_metrics::{compute_w3c_line_box, CachedFaceMeta, LineBoxMetrics, LineEdgeRole};
use crate::font_stacks::{shape_rich_cosmic_buffer, FontContext, SanitizedRichSpan};
pub use crate::font_var_raster::{decode_swash_image, DecodedGlyphBitmap};
use crate::font_var_raster::{resolve_active_fvar_settings, varied_glyph_advance_px};
use crate::line_layout::{LineLayoutConfig, ShapedRunsOutput};
use crate::TextLineMetrics;
use krui_style::{FontFamilyStack, FontVariationList};

pub(crate) fn measure_with_cosmic(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    sanitized_text: &str,
    cfg: LineLayoutConfig,
) -> (f32, f32) {
    let ((buffer, _), strut_meta) = shape_rich_cosmic_buffer(ctx, spans, sanitized_text, cfg);
    let max_lines = cfg.line_clamp.map_or(usize::MAX, |n| (n as usize).max(1));
    let runs_count = buffer.layout_runs().count();
    let kept_runs = runs_count.min(max_lines);
    let trailing_nl = sanitized_text.ends_with('\n') && runs_count < max_lines;
    let total_lines = (kept_runs + usize::from(trailing_nl)).max(1);
    let (mut mw, mut mh) = (0.0_f32, 0.0_f32);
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
        let line_w = compute_run_varied_width(ctx, spans, &run, cfg.letter_spacing_px);
        mw = mw.max(line_w);
        mh += lbox.line_height;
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
    (mw, mh)
}

fn merge_run_face_meta(
    ctx: &mut FontContext,
    strut: &CachedFaceMeta,
    run: &cosmic_text::LayoutRun<'_>,
) -> CachedFaceMeta {
    let mut out = strut.clone();
    for g in run.glyphs.iter() {
        let gm = ctx.ensure_face_meta(g.font_id);
        out.ascent_em = out.ascent_em.max(gm.ascent_em);
        out.descent_em = out.descent_em.max(gm.descent_em);
        out.line_gap_em = out.line_gap_em.max(gm.line_gap_em);
    }
    out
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
        if !active.is_empty() && !g.level.is_rtl() {
            if let Some(font) = ctx.font_system.get_font(g.font_id) {
                if let Some(new_adv) =
                    varied_glyph_advance_px(&font, g.glyph_id, g.font_size, &active)
                {
                    delta += new_adv - g.w;
                }
            }
        }
        delta += letter_spacing_px;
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

pub(crate) fn rasterize_cosmic_runs(
    ctx: &mut FontContext,
    input: PreparedShapingInput<'_>,
    cfg: LineLayoutConfig,
    scale: f32,
    deferred: bool,
) -> ShapedRunsOutput {
    let mode = if deferred {
        GlyphOutputMode::Deferred
    } else {
        GlyphOutputMode::EagerBitmap
    };
    shape_cosmic_runs_inner(ctx, input, cfg, scale, mode).0
}

pub(crate) fn shape_cosmic_runs_inner(
    ctx: &mut FontContext,
    input: PreparedShapingInput<'_>,
    cfg: LineLayoutConfig,
    scale: f32,
    mode: GlyphOutputMode,
) -> (ShapedRunsOutput, CachedFaceMeta, CachedFaceMeta, usize) {
    let PreparedShapingInput {
        spans,
        text: sanitized_text,
        byte_to_char: _,
        char_count,
    } = input;
    let mut out = ShapedRunsOutput {
        char_x_offsets: vec![0.0; char_count + 1],
        char_line_indices: vec![0; char_count + 1],
        lines: Vec::new(),
        glyphs: Vec::new(),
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
    let trailing_nl = sanitized_text.ends_with('\n') && runs_count < max_lines;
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
    ctx.maybe_reset_swash_cache();
    (out, strut_meta, merged_line_meta, glyph_count)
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
    rasterize_single_cosmic_run(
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
use self::runs::{rasterize_single_cosmic_run, RunSpanMeta};

#[cfg(test)]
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
