//! Per-line cosmic run rasterization, varied advance collection, and char offset recording.

use super::glyph_decode::{rasterize_single_cosmic_glyph, CosmicGlyphRange, CosmicGlyphStyle};
use super::{span_weight_and_vars, PreparedShapingInput};
use crate::font_metrics::LineBoxMetrics;
use crate::font_stacks::{FontContext, SanitizedRichSpan};
use crate::font_var_raster::{resolve_active_fvar_settings, varied_glyph_advance_px};
use crate::line_layout::{LineLayoutConfig, ShapedRunsOutput};
use crate::TextLineMetrics;
use krui_style::{FontFamilyStack, TextAlign, TextDirection};

#[derive(Clone, Copy)]
pub(super) struct RunSpanMeta {
    pub(super) line_idx: usize,
    pub(super) base_b: usize,
    pub(super) line_top: f32,
    pub(super) lbox: LineBoxMetrics,
    pub(super) cfg: LineLayoutConfig,
    pub(super) scale: f32,
    pub(super) default_family: FontFamilyStack,
    pub(super) rasterize_glyphs: bool,
    pub(super) deferred: bool,
}

pub(super) fn rasterize_single_cosmic_run(
    ctx: &mut FontContext,
    input: PreparedShapingInput<'_>,
    meta: RunSpanMeta,
    run: &cosmic_text::LayoutRun<'_>,
    visited: &mut [u8],
    out: &mut ShapedRunsOutput,
) {
    let PreparedShapingInput {
        spans,
        text,
        byte_to_char,
        char_count,
    } = input;
    let RunSpanMeta {
        line_idx,
        base_b,
        line_top,
        lbox,
        cfg,
        rasterize_glyphs,
        ..
    } = meta;
    let baseline_y = line_top + lbox.baseline_offset;
    let varied_advances = collect_varied_glyph_boxes(ctx, spans, run, cfg);
    let line_w = (run.line_w + varied_advances.1).max(0.0);
    out.measured_width = out.measured_width.max(line_w);
    out.measured_height = out.measured_height.max(line_top + lbox.line_height);
    let (mut sc, mut ec) = (char_count, 0_usize);
    for (g, &(adj_x, adj_w)) in run.glyphs.iter().zip(varied_advances.0.iter()) {
        let sb = (base_b + g.start).min(text.len());
        let eb = (base_b + g.end).min(text.len());
        let (cs, ce) = (byte_to_char[sb], byte_to_char[eb]);
        (sc, ec) = (sc.min(cs), ec.max(ce));
        let span = GlyphCharOffsetSpan {
            gx: adj_x,
            gw: adj_w,
            is_rtl: g.level.is_rtl(),
            c_start: cs,
            c_end: ce,
            line_idx,
        };
        record_glyph_char_offsets(span, out, visited);
        if rasterize_glyphs {
            let range = CosmicGlyphRange {
                adj_x,
                adj_w,
                start_b: sb,
                end_b: eb,
                cs: cs as u32,
                ce: ce as u32,
            };
            push_run_glyph(ctx, input, meta, g, range, out);
        }
    }
    if sc > ec {
        let c0 = byte_to_char[base_b.min(text.len())];
        (sc, ec) = (c0, c0);
        if visited[sc] == 0 || out.char_line_indices[sc] < line_idx {
            (
                out.char_x_offsets[sc],
                out.char_line_indices[sc],
                visited[sc],
            ) = (0.0, line_idx, 1);
        }
    }
    out.lines.push(TextLineMetrics {
        line_index: line_idx,
        line_top,
        line_height: lbox.line_height,
        baseline_y,
        ascent: lbox.ascent,
        descent: lbox.descent,
        line_width: line_w,
        start_char: sc,
        end_char: ec,
    });
}

fn push_run_glyph(
    ctx: &mut FontContext,
    input: PreparedShapingInput<'_>,
    meta: RunSpanMeta,
    g: &cosmic_text::LayoutGlyph,
    range: CosmicGlyphRange,
    out: &mut ShapedRunsOutput,
) {
    let span_fam = input
        .spans
        .get(g.metadata)
        .map_or(meta.default_family, |sp| sp.font_family);
    let (req_w, span_vars) = span_weight_and_vars(input.spans, g.metadata);
    let style = CosmicGlyphStyle {
        safe_font_size: meta.cfg.font_size,
        baseline_y: meta.line_top + meta.lbox.baseline_offset,
        scale: meta.scale,
        font_family: span_fam,
        req_w,
        span_vars,
    };
    if let Some(rg) = rasterize_single_cosmic_glyph(ctx, input.text, g, range, style, meta.deferred)
    {
        out.glyphs.push(rg);
    }
}

fn collect_varied_glyph_boxes(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    run: &cosmic_text::LayoutRun<'_>,
    cfg: LineLayoutConfig,
) -> (Vec<(f32, f32)>, f32) {
    let mut raw = Vec::with_capacity(run.glyphs.len());
    let mut shift = 0.0_f32;
    for g in run.glyphs.iter() {
        let (w, vars) = span_weight_and_vars(spans, g.metadata);
        let meta = ctx.ensure_face_meta(g.font_id);
        let active = resolve_active_fvar_settings(&meta, g.font_size, w, vars);
        let mut gw = g.w;
        if !active.is_empty() && !g.level.is_rtl() {
            if let Some(font) = ctx.font_system.get_font(g.font_id) {
                if let Some(new_adv) =
                    varied_glyph_advance_px(&font, g.glyph_id, g.font_size, &active)
                {
                    gw = new_adv;
                }
            }
        }
        gw = (gw + cfg.letter_spacing_px).max(0.0);
        raw.push((g.x + shift, gw));
        shift += gw - g.w;
    }
    if cfg.max_width.is_some() && shift.abs() > 1e-3 {
        let align_fix = match cfg.align {
            TextAlign::Center => -0.5 * shift,
            TextAlign::Right => -shift,
            TextAlign::Left if cfg.direction == TextDirection::Rtl => -shift,
            TextAlign::Left => 0.0,
        };
        if align_fix != 0.0 {
            for (x, _) in &mut raw {
                *x += align_fix;
            }
        }
    }
    (raw, shift)
}

#[derive(Clone, Copy)]
struct GlyphCharOffsetSpan {
    gx: f32,
    gw: f32,
    is_rtl: bool,
    c_start: usize,
    c_end: usize,
    line_idx: usize,
}

fn record_glyph_char_offsets(
    span: GlyphCharOffsetSpan,
    out: &mut ShapedRunsOutput,
    char_state: &mut [u8],
) {
    let GlyphCharOffsetSpan {
        gx,
        gw,
        is_rtl,
        c_start,
        c_end,
        line_idx,
    } = span;
    let char_x_offsets = &mut out.char_x_offsets;
    let char_line_indices = &mut out.char_line_indices;
    let span_len = c_end.saturating_sub(c_start).max(1);
    let step_w = gw / span_len as f32;
    let glyph_right = gx + gw;
    let new_wrapped_line = char_state[c_start] != 0 && char_line_indices[c_start] < line_idx;
    if !is_rtl && (char_state[c_start] < 3 || new_wrapped_line) {
        char_x_offsets[c_start] = gx;
        char_line_indices[c_start] = line_idx;
        char_state[c_start] = 3;
    }
    for (k, c_idx) in (c_start..c_end).enumerate() {
        let kf = k as f32;
        if is_rtl {
            if char_state[c_idx] < 2 || char_line_indices[c_idx] < line_idx {
                char_x_offsets[c_idx] = glyph_right - kf * step_w;
                char_line_indices[c_idx] = line_idx;
                char_state[c_idx] = char_state[c_idx].max(2);
            }
            if char_state[c_idx + 1] < 2 || char_line_indices[c_idx + 1] < line_idx {
                char_x_offsets[c_idx + 1] = glyph_right - (kf + 1.0) * step_w;
                char_line_indices[c_idx + 1] = line_idx;
                char_state[c_idx + 1] = char_state[c_idx + 1].max(1);
            }
        } else {
            if k > 0 {
                char_x_offsets[c_idx] = gx + kf * step_w;
                char_line_indices[c_idx] = line_idx;
                char_state[c_idx] = 3;
            }
            if char_state[c_idx + 1] < 3 || char_line_indices[c_idx + 1] < line_idx {
                char_x_offsets[c_idx + 1] = gx + (kf + 1.0) * step_w;
                char_line_indices[c_idx + 1] = line_idx;
                char_state[c_idx + 1] = char_state[c_idx + 1].max(1);
            }
        }
    }
}
