//! Paragraph wrapping and zero-glyph-allocation measurement entrypoints for `arithmetic_wrap`.

use super::{
    CachedShapedParagraph, VisualSlice, WrapEmitState, WrappedSliceEmitCtx,
    emit_single_wrapped_slice, split_hard_line_slices,
};
use crate::font_metrics::{CachedFaceMeta, LineEdgeRole, compute_w3c_line_box};
use crate::line_layout::LineLayoutConfig;
use crate::{RasterizedGlyph, ShapedTextLayout, TextLineMetrics};
use krui_style::{TextAlign, TextStyle};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(crate) enum ClusterSpans<'a> {
    Glyphs(&'a [RasterizedGlyph]),
    Spans(&'a [(u32, u32)]),
}

fn collect_wrapped_slices(
    sanitized_text: &str,
    lines: &[TextLineMetrics],
    char_x_offsets: &[f32],
    clusters: ClusterSpans<'_>,
    max_w: f32,
    style: &TextStyle,
) -> Vec<VisualSlice> {
    let chars: Vec<char> = sanitized_text.chars().collect();
    let mut slices = Vec::new();
    for hl_idx in 0..lines.len() {
        slices.extend(split_hard_line_slices(
            super::HardLineSliceInput {
                lines,
                char_x_offsets,
                chars: &chars,
                clusters,
            },
            hl_idx,
            max_w,
            style,
        ));
    }
    slices
}

pub(crate) fn wrap_cached_paragraph(
    cached: &CachedShapedParagraph,
    style: &TextStyle,
    max_width: Option<f32>,
    eff_align: TextAlign,
    scale: f32,
    ellipsis: Option<&(f32, Arc<[RasterizedGlyph]>)>,
) -> ShapedTextLayout {
    let max_width = crate::cache::sanitize_max_width(max_width);
    let cfg = LineLayoutConfig::from_style(style, max_width, eff_align);
    let un = &cached.unwrapped;
    let needs_ellipsis = style.text_overflow_ellipsis && max_width.is_some();
    let needs_clamp = cfg
        .line_clamp
        .is_some_and(|n| un.lines.len() > (n as usize).max(1));
    let needs_align = cfg.clamp_width.is_some()
        && (cfg.align != TextAlign::Left || cfg.direction == krui_style::TextDirection::Rtl);
    if cfg.max_width.is_none() && !needs_ellipsis && !needs_clamp && !needs_align {
        return un.clone();
    }
    let max_w = if style.white_space.allows_wrap() {
        max_width.unwrap_or(f32::INFINITY).max(0.0)
    } else {
        f32::INFINITY
    };
    let slices = collect_wrapped_slices(
        &un.sanitized_text,
        &un.lines,
        &un.char_x_offsets,
        ClusterSpans::Glyphs(&un.glyphs),
        max_w,
        style,
    );
    if slices.is_empty() {
        return un.clone();
    }
    let max_lines = cfg.line_clamp.map_or(usize::MAX, |n| (n as usize).max(1));
    let raw_count = slices.len();
    let kept_count = raw_count.min(max_lines);
    let safe_fs = crate::cache::sanitize_font_size(style.font_size);
    let mut st = WrapEmitState {
        x_offsets: vec![0.0_f32; un.char_x_offsets.len()],
        line_indices: vec![0_usize; un.char_line_indices.len()],
        visited: vec![false; un.char_x_offsets.len()],
        out_lines: Vec::with_capacity(kept_count),
        out_glyphs: Vec::with_capacity(un.glyphs.len()),
        cur_y: 0.0,
        max_line_w: 0.0,
    };
    for (line_idx, &sl) in slices.iter().take(kept_count).enumerate() {
        emit_single_wrapped_slice(
            cached,
            WrappedSliceEmitCtx {
                style,
                cfg,
                line_idx,
                kept_count,
                raw_count,
                max_lines,
                scale,
                safe_fs,
            },
            sl,
            ellipsis,
            &mut st,
        );
    }
    for i in 1..st.visited.len() {
        if !st.visited[i] {
            st.x_offsets[i] = st.x_offsets[i - 1];
            st.line_indices[i] = st.line_indices[i - 1];
        }
    }
    ShapedTextLayout {
        sanitized_text: un.sanitized_text.clone(),
        grapheme_count: un.grapheme_count,
        has_rtl: un.has_rtl,
        has_cjk_or_hangul: un.has_cjk_or_hangul,
        measured_width: st.max_line_w,
        measured_height: st.cur_y,
        char_x_offsets: Arc::from(st.x_offsets),
        char_line_indices: Arc::from(st.line_indices),
        lines: Arc::from(st.out_lines),
        glyphs: Arc::from(st.out_glyphs),
    }
}

pub(crate) struct ParagraphMeasureInput<'a> {
    pub(crate) sanitized_text: &'a str,
    pub(crate) lines: &'a [TextLineMetrics],
    pub(crate) char_x_offsets: &'a [f32],
    pub(crate) clusters: ClusterSpans<'a>,
    pub(crate) unwrapped_dims: (f32, f32),
    pub(crate) strut_meta: &'a CachedFaceMeta,
    pub(crate) line_meta: &'a CachedFaceMeta,
    pub(crate) style: &'a TextStyle,
    pub(crate) max_width: Option<f32>,
}

/// Computes wrapped `(width, height)` from a cached unwrapped paragraph with zero glyph allocation.
pub(crate) fn measure_paragraph_metrics(input: ParagraphMeasureInput<'_>) -> ((f32, f32), bool) {
    let ParagraphMeasureInput {
        sanitized_text,
        lines,
        char_x_offsets,
        clusters,
        unwrapped_dims: (unwrapped_w, unwrapped_h),
        strut_meta,
        line_meta,
        style,
        max_width,
    } = input;
    let max_width = crate::cache::sanitize_max_width(max_width);
    let max_lines = style.line_clamp.map_or(usize::MAX, |n| (n as usize).max(1));
    let wraps =
        style.white_space.allows_wrap() && max_width.is_some_and(|mw| unwrapped_w > mw + 0.5);
    let clamps = lines.len() > max_lines;
    let ellipsizes =
        style.text_overflow_ellipsis && max_width.is_some_and(|mw| unwrapped_w > mw + 0.5);
    if !wraps && !clamps && !ellipsizes {
        return ((unwrapped_w, unwrapped_h), true);
    }
    let max_w = max_width.unwrap_or(f32::INFINITY).max(0.0);
    let slices = collect_wrapped_slices(
        sanitized_text,
        lines,
        char_x_offsets,
        clusters,
        max_w,
        style,
    );
    if slices.is_empty() {
        return ((unwrapped_w, unwrapped_h), false);
    }
    let kept_count = slices.len().min(max_lines);
    let safe_fs = crate::cache::sanitize_font_size(style.font_size);
    let mut cur_y = 0.0_f32;
    let mut max_line_w = 0.0_f32;
    for (line_idx, &sl) in slices.iter().take(kept_count).enumerate() {
        let meta = if sl.trimmed_end_char > sl.start_char {
            line_meta
        } else {
            strut_meta
        };
        let lbox = compute_w3c_line_box(
            meta,
            safe_fs,
            style.line_height,
            style.text_box_trim,
            style.text_box_edge,
            LineEdgeRole::for_line(line_idx, kept_count.max(1)),
        );
        max_line_w = max_line_w.max(sl.line_width);
        cur_y += lbox.line_height;
    }
    ((max_line_w, cur_y), false)
}
