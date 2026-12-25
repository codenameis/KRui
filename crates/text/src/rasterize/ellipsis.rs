//! Single-line `text-overflow: ellipsis` and final-line `line-clamp` glyph truncation.

use super::{rasterize_single_cosmic_glyph, CosmicGlyphRange, CosmicGlyphStyle};
use crate::font_stacks::{shape_rich_cosmic_buffer, FontContext, SanitizedRichSpan};
use crate::line_layout::{LineLayoutConfig, ShapedRunsOutput};
use crate::RasterizedGlyph;
use krui_style::{FontFamilyStack, TextAlign, TextDirection, WhiteSpaceMode};

#[derive(Clone, Copy)]
pub(super) struct LineEllipsisSpec {
    pub(super) line_idx: usize,
    pub(super) max_lines: usize,
    pub(super) runs_count: usize,
    pub(super) glyph_start: usize,
    pub(super) baseline_y: f32,
    pub(super) scale: f32,
    pub(super) default_family: FontFamilyStack,
    pub(super) deferred: bool,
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
struct EllipsisTruncateSpec {
    shape: EllipsisShapeSpec,
    avail_w: f32,
    line_glyph_start: usize,
}

/// Applies single-line `text-overflow: ellipsis` or final-line `line-clamp` ellipsis if triggered.
pub(super) fn maybe_apply_line_ellipsis(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    cfg: LineLayoutConfig,
    spec: LineEllipsisSpec,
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
            },
            &mut out.glyphs,
        );
        if let Some(last) = out.lines.last_mut() {
            last.line_width = new_w;
        }
    }
}

/// Truncates `glyphs[line_glyph_start..]` to fit `"…"` within `avail_w` and appends `"…"`.
fn truncate_line_and_append_ellipsis(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    cfg: LineLayoutConfig,
    req: EllipsisTruncateSpec,
    glyphs: &mut Vec<RasterizedGlyph>,
) -> f32 {
    let (ellip_w, mut ellip_glyphs) = shape_ellipsis_glyphs(ctx, spans, cfg, req.shape);
    let budget = (req.avail_w - ellip_w).max(0.0);
    let slice = &mut glyphs[req.line_glyph_start..];
    let min_x = slice
        .iter()
        .map(|g| g.x)
        .filter(|x| x.is_finite())
        .fold(f32::INFINITY, f32::min);
    if min_x.is_finite() && min_x != 0.0 {
        for g in slice.iter_mut() {
            g.x -= min_x;
        }
    }
    let is_rtl = cfg.direction == TextDirection::Rtl;
    let new_w = if is_rtl {
        let max_r = slice
            .iter()
            .map(|g| g.x + (g.width as f32) / req.shape.scale)
            .fold(0.0_f32, f32::max);
        let cutoff = (max_r - budget).max(0.0);
        let mut kept: Vec<RasterizedGlyph> = slice
            .iter()
            .filter(|g| g.x >= cutoff - 0.5)
            .cloned()
            .collect();
        let shift = ellip_w - kept.iter().map(|g| g.x).fold(f32::INFINITY, f32::min);
        let shift = if shift.is_finite() { shift } else { ellip_w };
        for g in &mut kept {
            g.x += shift;
        }
        glyphs.truncate(req.line_glyph_start);
        glyphs.append(&mut ellip_glyphs);
        let end_x = kept
            .iter()
            .map(|g| g.x + (g.width as f32) / req.shape.scale)
            .fold(ellip_w, f32::max);
        glyphs.extend(kept);
        end_x.max(0.0)
    } else {
        let mut keep_count = 0_usize;
        let mut prefix_end_x = 0.0_f32;
        for g in slice.iter() {
            let right = g.x + (g.width as f32) / req.shape.scale;
            if right <= budget + 0.5 {
                keep_count += 1;
                prefix_end_x = prefix_end_x.max(right);
            } else {
                break;
            }
        }
        glyphs.truncate(req.line_glyph_start + keep_count);
        for mut eg in ellip_glyphs.drain(..) {
            eg.x += prefix_end_x;
            glyphs.push(eg);
        }
        (prefix_end_x + ellip_w).max(0.0)
    };
    let align_dx = match cfg.align {
        TextAlign::Left if is_rtl => (req.avail_w - new_w).max(0.0),
        TextAlign::Left => 0.0,
        TextAlign::Center => ((req.avail_w - new_w) * 0.5).max(0.0),
        TextAlign::Right => (req.avail_w - new_w).max(0.0),
    };
    if align_dx != 0.0 {
        for g in &mut glyphs[req.line_glyph_start..] {
            g.x += align_dx;
        }
    }
    new_w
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
