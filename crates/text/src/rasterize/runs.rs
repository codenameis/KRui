//! Per-line cosmic run rasterization, varied advance collection, and char offset recording.

use super::glyph_decode::{CosmicGlyphRange, CosmicGlyphStyle, rasterize_single_cosmic_glyph};
use super::{PreparedShapingInput, span_weight_and_vars};
use crate::TextLineMetrics;
use crate::font_metrics::LineBoxMetrics;
use crate::font_stacks::{FontContext, SanitizedRichSpan};
use crate::font_var_raster::{resolve_active_fvar_settings, varied_glyph_advance_px};
use crate::line_layout::{LineLayoutConfig, ShapedRunsOutput};
use krui_style::{FontFamilyStack, TextAlign, TextDirection};

pub(super) fn is_trailing_nl_needed(
    buffer: &cosmic_text::Buffer,
    line_offsets: &[usize],
    text: &str,
    max_lines: usize,
    runs_count: usize,
) -> bool {
    let last_at_end = buffer
        .layout_runs()
        .take(max_lines)
        .last()
        .is_some_and(|r| line_offsets.get(r.line_i).copied().unwrap_or(0) >= text.len());
    text.ends_with('\n') && runs_count < max_lines && !last_at_end
}

pub(super) fn merge_run_face_meta(
    ctx: &mut FontContext,
    strut: &crate::font_metrics::CachedFaceMeta,
    run: &cosmic_text::LayoutRun<'_>,
) -> crate::font_metrics::CachedFaceMeta {
    let mut out = strut.clone();
    for g in run.glyphs.iter() {
        let gm = ctx.ensure_face_meta(g.font_id);
        out.ascent_em = out.ascent_em.max(gm.ascent_em);
        out.descent_em = out.descent_em.max(gm.descent_em);
        out.line_gap_em = out.line_gap_em.max(gm.line_gap_em);
    }
    out
}

pub(super) fn paragraph_base_is_rtl(text: &str, direction: TextDirection) -> bool {
    match direction {
        TextDirection::Rtl => true,
        TextDirection::Ltr => false,
        TextDirection::Auto => unicode_bidi::BidiInfo::new(text, None)
            .paragraphs
            .first()
            .is_some_and(|p| p.level.is_rtl()),
    }
}

pub(crate) fn detect_has_rtl(sanitized_text: &str, direction: TextDirection) -> bool {
    let default_level = match direction {
        TextDirection::Auto => None,
        TextDirection::Ltr => Some(unicode_bidi::Level::ltr()),
        TextDirection::Rtl => Some(unicode_bidi::Level::rtl()),
    };
    direction == TextDirection::Rtl
        || unicode_bidi::BidiInfo::new(sanitized_text, default_level).has_rtl()
}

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
) -> (f32, Vec<(f32, f32)>) {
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
    let line_origin_x = compute_line_origin_x(&varied_advances.0);
    let mut glyph_advances = if rasterize_glyphs {
        Vec::with_capacity(run.glyphs.len())
    } else {
        Vec::new()
    };
    let line_w = (run.line_w + varied_advances.1).max(0.0);
    // [Domain Why]: `measured_width` records pre-ellipsis intrinsic width to match
    // `measure_styled_text` parity; post-ellipsis line width lives in `lines[i].line_width`.
    out.measured_width = out.measured_width.max(line_w);
    out.measured_height = out.measured_height.max(line_top + lbox.line_height);
    let (mut sc, mut ec) = (char_count, 0_usize);
    for (g, &(adj_x, adj_w)) in run.glyphs.iter().zip(varied_advances.0.iter()) {
        let sb = (base_b + g.start).min(text.len());
        let eb = (base_b + g.end).min(text.len());
        let (cs, ce) = (byte_to_char[sb], byte_to_char[eb]);
        (sc, ec) = (sc.min(cs), ec.max(ce));
        if ce > cs + 1 {
            out.cluster_spans.push((cs as u32, ce as u32));
        }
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
            if push_run_glyph(ctx, input, meta, g, range, out) {
                glyph_advances.push((adj_x, adj_x + adj_w));
            }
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
        is_rtl: paragraph_base_is_rtl(text.get(base_b..).unwrap_or(text), cfg.direction),
    });
    (line_origin_x, glyph_advances)
}

fn compute_line_origin_x(boxes: &[(f32, f32)]) -> f32 {
    let raw = boxes
        .iter()
        .map(|&(ax, _)| ax)
        .filter(|x| x.is_finite())
        .fold(f32::INFINITY, f32::min);
    if raw.is_finite() { raw } else { 0.0 }
}

fn push_run_glyph(
    ctx: &mut FontContext,
    input: PreparedShapingInput<'_>,
    meta: RunSpanMeta,
    g: &cosmic_text::LayoutGlyph,
    range: CosmicGlyphRange,
    out: &mut ShapedRunsOutput,
) -> bool {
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
        return true;
    }
    false
}

fn collect_varied_glyph_boxes(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    run: &cosmic_text::LayoutRun<'_>,
    cfg: LineLayoutConfig,
) -> (Vec<(f32, f32)>, f32) {
    let mut raw = Vec::with_capacity(run.glyphs.len());
    let mut shift = 0.0_f32;
    let mut cached_key: Option<(cosmic_text::fontdb::ID, usize, u32)> = None;
    let mut cached_active = Vec::new();
    let mut cached_font: Option<std::sync::Arc<cosmic_text::Font>> = None;
    for g in run.glyphs.iter() {
        let key = (g.font_id, g.metadata, g.font_size.to_bits());
        if cached_key != Some(key) {
            let (w, vars) = span_weight_and_vars(spans, g.metadata);
            let meta = ctx.ensure_face_meta(g.font_id);
            cached_active = resolve_active_fvar_settings(&meta, g.font_size, w, vars);
            cached_font = if !cached_active.is_empty() {
                ctx.font_system.get_font(g.font_id)
            } else {
                None
            };
            cached_key = Some(key);
        }
        let mut gw = g.w;
        if !cached_active.is_empty()
            && !g.level.is_rtl()
            && let Some(ref font) = cached_font
            && let Some(new_adv) =
                varied_glyph_advance_px(font, g.glyph_id, g.font_size, &cached_active)
        {
            gw = new_adv;
        }
        gw = (gw + cfg.letter_spacing_px).max(0.0);
        raw.push((g.x + shift, gw));
        shift += gw - g.w;
    }
    if (cfg.max_width.is_some() || cfg.clamp_width.is_some()) && shift.abs() > 1e-3 {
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
