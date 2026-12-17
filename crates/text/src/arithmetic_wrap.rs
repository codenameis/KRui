//! Pure arithmetic L1 -> L2 LTR/Korean/CJK line breaking, ellipsis truncation, and alignment.

use crate::font_metrics::{compute_w3c_line_box, CachedFaceMeta, LineEdgeRole};
use crate::font_stacks::is_cjk_or_hangul;
use crate::rasterize::LineLayoutConfig;
use crate::{RasterizedGlyph, ShapedTextLayout, TextLineMetrics, MIN_SHAPING_FONT_SIZE_PX};
use krui_style::{OverflowWrapMode, TextAlign, TextDirection, TextStyle, WordBreakMode};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct CachedShapedParagraph {
    pub(crate) unwrapped: ShapedTextLayout,
    pub(crate) strut_meta: CachedFaceMeta,
    pub(crate) line_meta: CachedFaceMeta,
    pub(crate) hard_line_glyph_ranges: Vec<(usize, usize)>,
}

#[derive(Clone, Copy)]
struct VisualSlice {
    hard_line_idx: usize,
    start_char: usize,
    end_char: usize,
    trimmed_end_char: usize,
    line_width: f32,
    base_x: f32,
}

fn char_is_break_ws(chars: &[char], idx: usize) -> bool {
    chars.get(idx).is_some_and(|c| c.is_whitespace())
}

fn can_break_after_char(chars: &[char], c_end: usize, word_break: WordBreakMode) -> bool {
    if c_end == 0 || c_end >= chars.len() {
        return false;
    }
    let prev = chars[c_end - 1];
    let next = chars[c_end];
    if prev.is_whitespace() || next.is_whitespace() {
        return true;
    }
    match word_break {
        WordBreakMode::KeepAll => false,
        WordBreakMode::BreakAll => true,
        WordBreakMode::Normal => {
            is_cjk_or_hangul(prev) || is_cjk_or_hangul(next) || prev == '-' || prev == '/'
        }
    }
}

fn split_hard_line_slices(
    lines: &[TextLineMetrics],
    char_x_offsets: &[f32],
    chars: &[char],
    hl_idx: usize,
    max_w: f32,
    style: &TextStyle,
) -> Vec<VisualSlice> {
    let hl = &lines[hl_idx];
    if hl.start_char >= hl.end_char || !style.white_space.allows_wrap() {
        return vec![VisualSlice {
            hard_line_idx: hl_idx,
            start_char: hl.start_char,
            end_char: hl.end_char,
            trimmed_end_char: hl.end_char,
            line_width: hl.line_width,
            base_x: char_x_offsets[hl.start_char],
        }];
    }
    let allow_emergency = matches!(
        style.overflow_wrap,
        OverflowWrapMode::BreakWord | OverflowWrapMode::Anywhere
    );
    let mut out = Vec::new();
    let mut line_s = hl.start_char;
    while line_s < hl.end_char {
        let slice = take_next_visual_slice(
            chars,
            char_x_offsets,
            (hl_idx, line_s, hl.end_char),
            max_w,
            style.word_break,
            allow_emergency,
        );
        line_s = slice.end_char.max(line_s + 1);
        out.push(slice);
    }
    out
}

fn make_break_slice(
    hl_idx: usize,
    line_s: usize,
    next_s: usize,
    trim_e: usize,
    bw: f32,
    base_x: f32,
) -> VisualSlice {
    VisualSlice {
        hard_line_idx: hl_idx,
        start_char: line_s,
        end_char: next_s,
        trimmed_end_char: trim_e,
        line_width: bw,
        base_x,
    }
}

fn compute_break_bounds(
    chars: &[char],
    xs: &[f32],
    (line_s, c, hl_end): (usize, usize, usize),
    base_x: f32,
) -> (usize, usize, f32) {
    let mut trim_e = c;
    while trim_e > line_s && char_is_break_ws(chars, trim_e - 1) {
        trim_e -= 1;
    }
    let mut next_s = c;
    while next_s < hl_end && char_is_break_ws(chars, next_s) {
        next_s += 1;
    }
    let bw = if trim_e > line_s {
        (xs[trim_e] - base_x).max(0.0)
    } else {
        0.0
    };
    (trim_e, next_s, bw)
}

fn take_next_visual_slice(
    chars: &[char],
    xs: &[f32],
    (hl_idx, line_s, hl_end): (usize, usize, usize),
    max_w: f32,
    word_break: WordBreakMode,
    allow_emergency: bool,
) -> VisualSlice {
    let base_x = xs[line_s];
    let mut last_fit_break: Option<(usize, usize, f32)> = None;
    let mut last_fit_char = line_s + 1;
    let mut c = line_s + 1;
    while c <= hl_end {
        let trimmed_w = if char_is_break_ws(chars, c - 1) {
            last_fit_break.map_or(0.0, |(_, _, w)| w)
        } else {
            (xs[c] - base_x).max(0.0)
        };
        if trimmed_w > max_w + 0.5 {
            if c > line_s + 1 {
                if let Some((trim_e, next_s, bw)) = last_fit_break {
                    return make_break_slice(hl_idx, line_s, next_s, trim_e, bw, base_x);
                }
                if allow_emergency {
                    let w = (xs[last_fit_char] - base_x).max(0.0);
                    return make_break_slice(
                        hl_idx,
                        line_s,
                        last_fit_char,
                        last_fit_char,
                        w,
                        base_x,
                    );
                }
            }
            if can_break_after_char(chars, c, word_break) {
                let (trim_e, next_s, bw) =
                    compute_break_bounds(chars, xs, (line_s, c, hl_end), base_x);
                return make_break_slice(hl_idx, line_s, next_s, trim_e, bw, base_x);
            }
        }
        if !char_is_break_ws(chars, c - 1) && trimmed_w <= max_w + 0.5 {
            last_fit_char = c;
        }
        if can_break_after_char(chars, c, word_break) && (xs[c] - base_x).max(0.0) <= max_w + 0.5 {
            last_fit_break = Some(compute_break_bounds(chars, xs, (line_s, c, hl_end), base_x));
        }
        c += 1;
    }
    make_break_slice(
        hl_idx,
        line_s,
        hl_end,
        hl_end,
        (xs[hl_end] - base_x).max(0.0),
        base_x,
    )
}

fn align_shift_for_line(cfg: LineLayoutConfig, line_w: f32) -> f32 {
    let Some(avail_w) = cfg.max_width else {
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

fn remap_slice_glyphs(
    glyphs_in: &[RasterizedGlyph],
    slice: VisualSlice,
    (baseline_dy, align_dx): (f32, f32),
    out: &mut Vec<RasterizedGlyph>,
) -> usize {
    let start_len = out.len();
    for g in glyphs_in {
        let gs = g.char_start as usize;
        let ge = g.char_end as usize;
        if gs >= slice.start_char
            && ge <= slice.trimmed_end_char
            && (ge > gs || gs < slice.trimmed_end_char)
        {
            let mut ng = g.clone();
            ng.x = ng.x - slice.base_x + align_dx;
            ng.y += baseline_dy;
            out.push(ng);
        }
    }
    start_len
}

fn apply_cached_ellipsis(
    ellipsis: &(f32, Arc<[RasterizedGlyph]>),
    avail_w: f32,
    line_glyph_start: usize,
    (baseline_y, scale): (f32, f32),
    end_char: u32,
    glyphs: &mut Vec<RasterizedGlyph>,
) -> f32 {
    let (ellip_w, ref ellip_glyphs) = *ellipsis;
    let budget = (avail_w - ellip_w).max(0.0);
    let mut keep_count = 0_usize;
    let mut prefix_end_x = 0.0_f32;
    for g in &glyphs[line_glyph_start..] {
        let right = g.x + (g.width as f32) / scale;
        if right <= budget + 0.5 {
            keep_count += 1;
            prefix_end_x = prefix_end_x.max(right);
        } else {
            break;
        }
    }
    glyphs.truncate(line_glyph_start + keep_count);
    for g in ellip_glyphs.iter() {
        let mut ng = g.clone();
        ng.x += prefix_end_x;
        ng.y += baseline_y;
        ng.char_start = end_char;
        ng.char_end = end_char;
        glyphs.push(ng);
    }
    (prefix_end_x + ellip_w).max(0.0)
}

struct WrapEmitState {
    x_offsets: Vec<f32>,
    line_indices: Vec<usize>,
    visited: Vec<bool>,
    out_lines: Vec<TextLineMetrics>,
    out_glyphs: Vec<RasterizedGlyph>,
    cur_y: f32,
    max_line_w: f32,
}

fn finalize_wrapped_slice_width(
    cfg: LineLayoutConfig,
    sl: VisualSlice,
    (line_idx, max_lines, raw_count): (usize, usize, usize),
    ellipsis: Option<&(f32, Arc<[RasterizedGlyph]>)>,
    (g_start, baseline_y, scale): (usize, f32, f32),
    out_glyphs: &mut Vec<RasterizedGlyph>,
) -> f32 {
    let clamped_more =
        cfg.line_clamp.is_some() && line_idx + 1 == max_lines && raw_count > max_lines;
    let width_ellip =
        cfg.text_overflow_ellipsis && cfg.clamp_width.is_some_and(|cw| sl.line_width > cw + 0.5);
    match (clamped_more || width_ellip, ellipsis) {
        (true, Some(el)) => apply_cached_ellipsis(
            el,
            cfg.clamp_width.unwrap_or(sl.line_width),
            g_start,
            (baseline_y, scale),
            sl.trimmed_end_char as u32,
            out_glyphs,
        ),
        _ => sl.line_width,
    }
}

fn emit_single_wrapped_slice(
    cached: &CachedShapedParagraph,
    (style, cfg): (&TextStyle, LineLayoutConfig),
    (line_idx, kept_count, raw_count, max_lines, scale, safe_fs): (
        usize,
        usize,
        usize,
        usize,
        f32,
        f32,
    ),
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
        safe_fs,
        style.line_height,
        style.text_box_trim,
        style.text_box_edge,
        LineEdgeRole::for_line(line_idx, kept_count.max(1)),
    );
    let align_dx = align_shift_for_line(cfg, sl.line_width);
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
        (baseline_y - hl.baseline_y, align_dx),
        &mut st.out_glyphs,
    );
    st.max_line_w = st.max_line_w.max(sl.line_width);
    for c in sl.start_char
        ..=sl
            .trimmed_end_char
            .min(st.x_offsets.len().saturating_sub(1))
    {
        st.x_offsets[c] = (un.char_x_offsets[c] - sl.base_x).max(0.0) + align_dx;
        st.line_indices[c] = line_idx;
        st.visited[c] = true;
    }
    let final_w = finalize_wrapped_slice_width(
        cfg,
        sl,
        (line_idx, max_lines, raw_count),
        ellipsis,
        (g_start, baseline_y, scale),
        &mut st.out_glyphs,
    );
    st.out_lines.push(TextLineMetrics {
        line_index: line_idx,
        line_top: st.cur_y,
        line_height: lbox.line_height,
        baseline_y,
        ascent: lbox.ascent,
        descent: lbox.descent,
        line_width: final_w,
        start_char: sl.start_char,
        end_char: sl.trimmed_end_char,
    });
    st.cur_y += lbox.line_height;
}

pub(crate) fn wrap_cached_paragraph(
    cached: &CachedShapedParagraph,
    style: &TextStyle,
    max_width: Option<f32>,
    eff_align: TextAlign,
    scale: f32,
    ellipsis: Option<&(f32, Arc<[RasterizedGlyph]>)>,
) -> ShapedTextLayout {
    let cfg = LineLayoutConfig::from_style(style, max_width, eff_align);
    let un = &cached.unwrapped;
    let needs_ellipsis = style.text_overflow_ellipsis && max_width.is_some();
    let needs_clamp = cfg
        .line_clamp
        .is_some_and(|n| un.lines.len() > (n as usize).max(1));
    if cfg.max_width.is_none() && !needs_ellipsis && !needs_clamp {
        return un.clone();
    }
    let chars: Vec<char> = un.sanitized_text.chars().collect();
    let max_w = max_width.unwrap_or(f32::INFINITY).max(0.0);
    let mut slices = Vec::new();
    for hl_idx in 0..un.lines.len() {
        slices.extend(split_hard_line_slices(
            &un.lines,
            &un.char_x_offsets,
            &chars,
            hl_idx,
            max_w,
            style,
        ));
    }
    if slices.is_empty() {
        return un.clone();
    }
    let max_lines = cfg.line_clamp.map_or(usize::MAX, |n| (n as usize).max(1));
    let raw_count = slices.len();
    let kept_count = raw_count.min(max_lines);
    let safe_fs = style.font_size.max(MIN_SHAPING_FONT_SIZE_PX);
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
            (style, cfg),
            (line_idx, kept_count, raw_count, max_lines, scale, safe_fs),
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

/// Computes wrapped `(width, height)` from a cached unwrapped paragraph with zero glyph allocation.
#[expect(
    clippy::too_many_arguments,
    reason = "Metrics-only helper passes borrowed slices directly to avoid wrapper allocation"
)]
pub(crate) fn measure_paragraph_metrics(
    sanitized_text: &str,
    lines: &[TextLineMetrics],
    char_x_offsets: &[f32],
    (unwrapped_w, unwrapped_h): (f32, f32),
    (strut_meta, line_meta): (&CachedFaceMeta, &CachedFaceMeta),
    style: &TextStyle,
    max_width: Option<f32>,
) -> ((f32, f32), bool) {
    let max_lines = style.line_clamp.map_or(usize::MAX, |n| (n as usize).max(1));
    let wraps =
        style.white_space.allows_wrap() && max_width.is_some_and(|mw| unwrapped_w > mw + 0.5);
    let clamps = lines.len() > max_lines;
    let ellipsizes =
        style.text_overflow_ellipsis && max_width.is_some_and(|mw| unwrapped_w > mw + 0.5);
    if !wraps && !clamps && !ellipsizes {
        return ((unwrapped_w, unwrapped_h), true);
    }
    let chars: Vec<char> = sanitized_text.chars().collect();
    let max_w = max_width.unwrap_or(f32::INFINITY).max(0.0);
    let mut slices = Vec::new();
    for hl_idx in 0..lines.len() {
        slices.extend(split_hard_line_slices(
            lines,
            char_x_offsets,
            &chars,
            hl_idx,
            max_w,
            style,
        ));
    }
    if slices.is_empty() {
        return ((unwrapped_w, unwrapped_h), false);
    }
    let kept_count = slices.len().min(max_lines);
    let safe_fs = style.font_size.max(MIN_SHAPING_FONT_SIZE_PX);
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
