//! Single-line `text-overflow: ellipsis` and final-line `line-clamp` glyph truncation.

use super::{CosmicGlyphRange, CosmicGlyphStyle, rasterize_single_cosmic_glyph};
use crate::RasterizedGlyph;
use crate::font_stacks::{FontContext, SanitizedRichSpan, shape_rich_cosmic_buffer};
use crate::line_layout::{LineLayoutConfig, ShapedRunsOutput};
use krui_style::{FontFamilyStack, TextAlign, TextDirection, WhiteSpaceMode};

#[derive(Clone, Copy)]
pub(super) struct LineEllipsisSpec<'a> {
    pub(super) line_idx: usize,
    pub(super) max_lines: usize,
    pub(super) runs_count: usize,
    pub(super) glyph_start: usize,
    pub(super) baseline_y: f32,
    pub(super) scale: f32,
    pub(super) default_family: FontFamilyStack,
    pub(super) deferred: bool,
    pub(super) is_rtl: bool,
    pub(super) line_origin_x: f32,
    pub(super) glyph_advances: &'a [(f32, f32)],
}

#[derive(Clone, Copy)]
struct EllipsisShapeSpec {
    baseline_y: f32,
    scale: f32,
    default_family: FontFamilyStack,
    end_char: u32,
    deferred: bool,
}

#[derive(Clone, Copy)]
struct EllipsisTruncateSpec<'a> {
    shape: EllipsisShapeSpec,
    avail_w: f32,
    line_glyph_start: usize,
    is_rtl: bool,
    line_origin_x: f32,
    glyph_advances: &'a [(f32, f32)],
}

/// Applies single-line `text-overflow: ellipsis` or final-line `line-clamp` ellipsis if triggered.
pub(super) fn maybe_apply_line_ellipsis(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    cfg: LineLayoutConfig,
    spec: LineEllipsisSpec<'_>,
    out: &mut ShapedRunsOutput,
) {
    let (line_w, end_c) = out
        .lines
        .last()
        .map_or((0.0, 0), |l| (l.line_width, l.end_char as u32));
    let clamped_more = cfg.line_clamp.is_some()
        && spec.line_idx + 1 == spec.max_lines
        && spec.runs_count > spec.max_lines;
    let width_ellip =
        cfg.text_overflow_ellipsis && cfg.clamp_width.is_some_and(|cw| line_w > cw + 0.5);
    if clamped_more || width_ellip {
        let shape = EllipsisShapeSpec {
            baseline_y: spec.baseline_y,
            scale: spec.scale,
            default_family: spec.default_family,
            end_char: end_c,
            deferred: spec.deferred,
        };
        let new_w = truncate_line_and_append_ellipsis(
            ctx,
            spans,
            cfg,
            EllipsisTruncateSpec {
                shape,
                avail_w: cfg.clamp_width.unwrap_or(line_w),
                line_glyph_start: spec.glyph_start,
                is_rtl: spec.is_rtl,
                line_origin_x: spec.line_origin_x,
                glyph_advances: spec.glyph_advances,
            },
            &mut out.glyphs,
        );
        if let Some(last) = out.lines.last_mut() {
            last.line_width = new_w;
        }
    }
}

fn snap_to_phys_step(val: f32, scale: f32) -> f32 {
    (val * scale).round() / scale
}

/// Truncates `glyphs[line_glyph_start..]` to fit `"…"` within `avail_w` and appends `"…"`.
fn truncate_line_and_append_ellipsis(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    cfg: LineLayoutConfig,
    req: EllipsisTruncateSpec<'_>,
    glyphs: &mut Vec<RasterizedGlyph>,
) -> f32 {
    let scale = req.shape.scale;
    let (ellip_w, mut ellip_glyphs) = shape_ellipsis_glyphs(ctx, spans, cfg, req.shape);
    let budget = (req.avail_w - ellip_w).max(0.0);
    let origin = if req.line_origin_x.is_finite() {
        req.line_origin_x
    } else {
        0.0
    };
    let origin_snapped = snap_to_phys_step(origin, scale);
    if origin_snapped != 0.0 {
        for g in &mut glyphs[req.line_glyph_start..] {
            g.x -= origin_snapped;
        }
    }
    let adv_spans = compute_adv_spans(
        &glyphs[req.line_glyph_start..],
        origin,
        req.glyph_advances,
        scale,
    );
    let is_rtl = req.is_rtl;
    let new_w = if is_rtl {
        truncate_rtl_slice(
            &adv_spans,
            budget,
            ellip_w,
            scale,
            req.line_glyph_start,
            (&mut ellip_glyphs, glyphs),
        )
    } else {
        truncate_ltr_slice(
            &adv_spans,
            budget,
            ellip_w,
            scale,
            req.line_glyph_start,
            (&mut ellip_glyphs, glyphs),
        )
    };
    let align_dx = match cfg.align {
        TextAlign::Left if is_rtl => (req.avail_w - new_w).max(0.0),
        TextAlign::Left => 0.0,
        TextAlign::Center => ((req.avail_w - new_w) * 0.5).max(0.0),
        TextAlign::Right => (req.avail_w - new_w).max(0.0),
    };
    let align_snapped = snap_to_phys_step(align_dx, scale);
    if align_snapped != 0.0 {
        for g in &mut glyphs[req.line_glyph_start..] {
            g.x += align_snapped;
        }
    }
    new_w
}

fn compute_adv_spans(
    slice: &[RasterizedGlyph],
    origin: f32,
    glyph_advances: &[(f32, f32)],
    scale: f32,
) -> Vec<(f32, f32)> {
    slice
        .iter()
        .enumerate()
        .map(|(i, g)| {
            glyph_advances.get(i).map_or_else(
                || (g.x, g.x + (g.width as f32) / scale),
                |&(l, r)| (l - origin, r - origin),
            )
        })
        .collect()
}

fn truncate_rtl_slice(
    adv_spans: &[(f32, f32)],
    budget: f32,
    ellip_w: f32,
    scale: f32,
    start: usize,
    (ellip_glyphs, glyphs): (&mut Vec<RasterizedGlyph>, &mut Vec<RasterizedGlyph>),
) -> f32 {
    let max_r = adv_spans.iter().map(|&(_, r)| r).fold(0.0_f32, f32::max);
    let cutoff = (max_r - budget).max(0.0);
    let mut kept = Vec::new();
    let mut min_l = f32::INFINITY;
    for (g, &(l, r)) in glyphs[start..].iter().zip(adv_spans.iter()) {
        if l >= cutoff - 0.5 {
            min_l = min_l.min(l);
            kept.push((g.clone(), r));
        }
    }
    let shift = if min_l.is_finite() {
        ellip_w - min_l
    } else {
        ellip_w
    };
    let shift_snapped = snap_to_phys_step(shift, scale);
    glyphs.truncate(start);
    glyphs.append(ellip_glyphs);
    let mut end_x = ellip_w;
    for (mut g, r) in kept {
        g.x += shift_snapped;
        end_x = end_x.max(r + shift);
        glyphs.push(g);
    }
    end_x.max(0.0)
}

fn truncate_ltr_slice(
    adv_spans: &[(f32, f32)],
    budget: f32,
    ellip_w: f32,
    scale: f32,
    start: usize,
    (ellip_glyphs, glyphs): (&mut Vec<RasterizedGlyph>, &mut Vec<RasterizedGlyph>),
) -> f32 {
    let mut keep_count = 0_usize;
    let mut prefix_end_x = 0.0_f32;
    for &(_, r) in adv_spans {
        if r <= budget + 0.5 {
            keep_count += 1;
            prefix_end_x = prefix_end_x.max(r);
        } else {
            break;
        }
    }
    let prefix_snapped = snap_to_phys_step(prefix_end_x, scale);
    glyphs.truncate(start + keep_count);
    for mut eg in ellip_glyphs.drain(..) {
        eg.x += prefix_snapped;
        glyphs.push(eg);
    }
    (prefix_end_x + ellip_w).max(0.0)
}

fn shape_ellipsis_glyphs(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    cfg: LineLayoutConfig,
    shape: EllipsisShapeSpec,
) -> (f32, Vec<RasterizedGlyph>) {
    let ellip_str = "…";
    let ref_span = spans.last().or_else(|| spans.first());
    let ellip_span = [SanitizedRichSpan {
        text: ellip_str.to_owned(),
        font_weight: ref_span.map_or(400, |s| s.font_weight),
        italic: ref_span.is_some_and(|s| s.italic),
        font_family: ref_span.map_or(shape.default_family, |s| s.font_family),
        color: ref_span.and_then(|s| s.color),
        variations: ref_span.map_or_default(|s| s.variations),
    }];
    let mut ecfg = cfg;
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
                    cs: shape.end_char,
                    ce: shape.end_char,
                },
                CosmicGlyphStyle {
                    safe_font_size: cfg.font_size,
                    baseline_y: shape.baseline_y,
                    scale: shape.scale,
                    font_family: ellip_span[0].font_family,
                    req_w: ellip_span[0].font_weight,
                    span_vars: ellip_span[0].variations,
                },
                shape.deferred,
            ) {
                out.push(rg);
            }
            width += g.w;
        }
    }
    (width.max(cfg.font_size * 0.5), out)
}
