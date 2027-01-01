//! Wrapped slice alignment, glyph remapping, cached ellipsis placement, and line emission.

use super::{CachedShapedParagraph, VisualSlice};
use crate::font_metrics::{CachedFaceMeta, LineEdgeRole, compute_w3c_line_box};
use crate::line_layout::LineLayoutConfig;
use crate::{RasterizedGlyph, TextLineMetrics};
use krui_style::{TextAlign, TextDirection, TextStyle};
use std::sync::Arc;

fn align_shift_for_line(cfg: LineLayoutConfig, line_w: f32) -> f32 {
    let Some(avail_w) = cfg.clamp_width else {
        return 0.0;
    };
    match cfg.align {
        TextAlign::Left => {
            if cfg.direction == TextDirection::Rtl {
                avail_w - line_w
            } else {
                0.0
            }
        }
        TextAlign::Center => (avail_w - line_w) * 0.5,
        TextAlign::Right => avail_w - line_w,
    }
}

fn snap_to_phys_step(val: f32, scale: f32) -> f32 {
    (val * scale).round() / scale
}

fn remap_slice_glyphs(
    glyphs_in: &[RasterizedGlyph],
    slice: VisualSlice,
    baseline_dy: f32,
    scale: f32,
    out: &mut Vec<RasterizedGlyph>,
) -> usize {
    let start_len = out.len();
    let dx = snap_to_phys_step(slice.base_x, scale);
    let dy = snap_to_phys_step(baseline_dy, scale);
    for g in glyphs_in {
        let gs = g.char_start as usize;
        let ge = g.char_end as usize;
        if gs >= slice.start_char
            && ge <= slice.trimmed_end_char
            && (ge > gs || gs < slice.trimmed_end_char)
        {
            let mut ng = g.clone();
            ng.x -= dx;
            ng.y += dy;
            out.push(ng);
        }
    }
    start_len
}

#[derive(Clone, Copy)]
struct CachedEllipsisPlace<'a> {
    avail_w: f32,
    line_glyph_start: usize,
    baseline_y: f32,
    scale: f32,
    end_char: u32,
    char_x_offsets: &'a [f32],
    base_x: f32,
}

fn apply_cached_ellipsis(
    ellipsis: &(f32, Arc<[RasterizedGlyph]>),
    place: CachedEllipsisPlace<'_>,
    glyphs: &mut Vec<RasterizedGlyph>,
) -> f32 {
    let (ellip_w, ref ellip_glyphs) = *ellipsis;
    let budget = (place.avail_w - ellip_w).max(0.0);
    let mut keep_count = 0_usize;
    let mut prefix_end_x = 0.0_f32;
    for g in &glyphs[place.line_glyph_start..] {
        let right = place
            .char_x_offsets
            .get(g.char_end as usize)
            .map_or(g.x + (g.width as f32) / place.scale, |&cx| {
                (cx - place.base_x).max(0.0)
            })
            .max(g.x);
        if right <= budget + 0.5 {
            keep_count += 1;
            prefix_end_x = prefix_end_x.max(right);
        } else {
            break;
        }
    }
    glyphs.truncate(place.line_glyph_start + keep_count);
    let ellip_dx = snap_to_phys_step(prefix_end_x, place.scale);
    let ellip_dy = snap_to_phys_step(place.baseline_y, place.scale);
    for g in ellip_glyphs.iter() {
        let mut ng = g.clone();
        ng.x += ellip_dx;
        ng.y += ellip_dy;
        ng.char_start = place.end_char;
        ng.char_end = place.end_char;
        glyphs.push(ng);
    }
    (prefix_end_x + ellip_w).max(0.0)
}

pub(super) struct WrapEmitState {
    pub(super) x_offsets: Vec<f32>,
    pub(super) line_indices: Vec<usize>,
    pub(super) visited: Vec<bool>,
    pub(super) out_lines: Vec<TextLineMetrics>,
    pub(super) out_glyphs: Vec<RasterizedGlyph>,
    pub(super) cur_y: f32,
    pub(super) max_line_w: f32,
}

#[derive(Clone, Copy)]
struct WrappedSliceFinalizeInput<'a> {
    line_idx: usize,
    max_lines: usize,
    raw_count: usize,
    g_start: usize,
    baseline_y: f32,
    scale: f32,
    char_x_offsets: &'a [f32],
}

fn finalize_wrapped_slice_width(
    cfg: LineLayoutConfig,
    sl: VisualSlice,
    req: WrappedSliceFinalizeInput<'_>,
    ellipsis: Option<&(f32, Arc<[RasterizedGlyph]>)>,
    out_glyphs: &mut Vec<RasterizedGlyph>,
) -> f32 {
    let clamped_more = cfg.line_clamp.is_some()
        && req.line_idx + 1 == req.max_lines
        && req.raw_count > req.max_lines;
    let width_ellip =
        cfg.text_overflow_ellipsis && cfg.clamp_width.is_some_and(|cw| sl.line_width > cw + 0.5);
    match (clamped_more || width_ellip, ellipsis) {
        (true, Some(el)) => apply_cached_ellipsis(
            el,
            CachedEllipsisPlace {
                avail_w: cfg.clamp_width.unwrap_or(sl.line_width),
                line_glyph_start: req.g_start,
                baseline_y: req.baseline_y,
                scale: req.scale,
                end_char: sl.trimmed_end_char as u32,
                char_x_offsets: req.char_x_offsets,
                base_x: sl.base_x,
            },
            out_glyphs,
        ),
        _ => sl.line_width,
    }
}

#[derive(Clone, Copy)]
pub(super) struct WrappedSliceEmitCtx<'a> {
    pub(super) style: &'a TextStyle,
    pub(super) cfg: LineLayoutConfig,
    pub(super) line_idx: usize,
    pub(super) kept_count: usize,
    pub(super) raw_count: usize,
    pub(super) max_lines: usize,
    pub(super) scale: f32,
    pub(super) safe_fs: f32,
}

pub(super) fn emit_single_wrapped_slice(
    cached: &CachedShapedParagraph,
    ctx: WrappedSliceEmitCtx<'_>,
    sl: VisualSlice,
    ellipsis: Option<&(f32, Arc<[RasterizedGlyph]>)>,
    st: &mut WrapEmitState,
) {
    let un = &cached.unwrapped;
    let meta: &CachedFaceMeta = if sl.trimmed_end_char > sl.start_char {
        &cached.line_meta
    } else {
        &cached.strut_meta
    };
    let lbox = compute_w3c_line_box(
        meta,
        ctx.safe_fs,
        ctx.style.line_height,
        ctx.style.text_box_trim,
        ctx.style.text_box_edge,
        LineEdgeRole::for_line(ctx.line_idx, ctx.kept_count.max(1)),
    );
    let hl = &un.lines[sl.hard_line_idx];
    let baseline_y = st.cur_y + lbox.baseline_offset;
    let (gs, ge) = cached
        .hard_line_glyph_ranges
        .get(sl.hard_line_idx)
        .copied()
        .unwrap_or((0, un.glyphs.len()));
    let g_start = remap_slice_glyphs(
        &un.glyphs[gs..ge],
        sl,
        baseline_y - hl.baseline_y,
        ctx.scale,
        &mut st.out_glyphs,
    );
    let final_w = finalize_wrapped_slice_width(
        ctx.cfg,
        sl,
        WrappedSliceFinalizeInput {
            line_idx: ctx.line_idx,
            max_lines: ctx.max_lines,
            raw_count: ctx.raw_count,
            g_start,
            baseline_y,
            scale: ctx.scale,
            char_x_offsets: &un.char_x_offsets,
        },
        ellipsis,
        &mut st.out_glyphs,
    );
    let align_dx = align_shift_for_line(ctx.cfg, final_w);
    let glyph_align_dx = snap_to_phys_step(align_dx, ctx.scale);
    for g in &mut st.out_glyphs[g_start..] {
        g.x += glyph_align_dx;
    }
    // [Domain Why]: CSS paint-time ellipsis preserves intrinsic layout width parity with zero-glyph `measure_styled_text`.
    st.max_line_w = st.max_line_w.max(sl.line_width);
    for c in sl.start_char
        ..=sl
            .trimmed_end_char
            .min(st.x_offsets.len().saturating_sub(1))
    {
        st.x_offsets[c] = (un.char_x_offsets[c] - sl.base_x).max(0.0) + align_dx;
        st.line_indices[c] = ctx.line_idx;
        st.visited[c] = true;
    }
    st.out_lines.push(TextLineMetrics {
        line_index: ctx.line_idx,
        line_top: st.cur_y,
        line_height: lbox.line_height,
        baseline_y,
        ascent: lbox.ascent,
        descent: lbox.descent,
        line_width: final_w,
        start_char: sl.start_char,
        end_char: sl.trimmed_end_char,
        is_rtl: hl.is_rtl,
    });
    st.cur_y += lbox.line_height;
}
