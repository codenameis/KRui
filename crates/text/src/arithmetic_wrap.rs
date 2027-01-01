//! Pure arithmetic L1 -> L2 LTR/Korean/CJK line breaking, ellipsis truncation, and alignment.

mod measure;

pub(crate) use measure::{
    ClusterSpans, ParagraphMeasureInput, measure_paragraph_metrics, wrap_cached_paragraph,
};

use crate::font_metrics::CachedFaceMeta;
use crate::font_stacks::is_cjk_or_hangul;
use crate::{ShapedTextLayout, TextLineMetrics};
use krui_style::{OverflowWrapMode, TextStyle, WordBreakMode};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone)]
pub(crate) struct CachedShapedParagraph {
    pub(crate) unwrapped: ShapedTextLayout,
    pub(crate) strut_meta: CachedFaceMeta,
    pub(crate) line_meta: CachedFaceMeta,
    pub(crate) hard_line_glyph_ranges: Vec<(usize, usize)>,
}

#[derive(Clone, Copy)]
pub(super) struct VisualSlice {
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

pub(super) struct HardLineSliceInput<'a> {
    pub(super) lines: &'a [TextLineMetrics],
    pub(super) char_x_offsets: &'a [f32],
    pub(super) chars: &'a [char],
    pub(super) clusters: ClusterSpans<'a>,
}

pub(super) fn split_hard_line_slices(
    input: HardLineSliceInput<'_>,
    hl_idx: usize,
    max_w: f32,
    style: &TextStyle,
) -> Vec<VisualSlice> {
    let HardLineSliceInput {
        lines,
        char_x_offsets,
        chars,
        clusters,
    } = input;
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
    let line_text: String = chars[hl.start_char..hl.end_char].iter().collect();
    let mut grapheme_breaks = vec![false; (hl.end_char - hl.start_char) + 1];
    let mut char_cursor = 0_usize;
    grapheme_breaks[0] = true;
    for g in line_text.graphemes(true) {
        char_cursor += g.chars().count();
        if let Some(slot) = grapheme_breaks.get_mut(char_cursor) {
            *slot = true;
        }
    }
    // [Domain Why]: Keep multi-char shaped glyph clusters (ligatures, conjuncts) unbreakable.
    let mut mark_unbreakable = |gs: usize, ge: usize| {
        if ge > gs + 1 && gs >= hl.start_char && ge <= hl.end_char {
            for inner in (gs + 1)..ge {
                if let Some(slot) = grapheme_breaks.get_mut(inner - hl.start_char) {
                    *slot = false;
                }
            }
        }
    };
    match clusters {
        ClusterSpans::Glyphs(glyphs) => {
            for g in glyphs {
                mark_unbreakable(g.char_start as usize, g.char_end as usize);
            }
        }
        ClusterSpans::Spans(spans) => {
            for &(gs, ge) in spans {
                mark_unbreakable(gs as usize, ge as usize);
            }
        }
    }
    let mut out = Vec::new();
    let mut line_s = hl.start_char;
    while line_s < hl.end_char {
        let slice = take_next_visual_slice(
            chars,
            char_x_offsets,
            HardLineCursor {
                hl_idx,
                line_s,
                hl_start: hl.start_char,
                hl_end: hl.end_char,
                grapheme_breaks: &grapheme_breaks,
            },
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

#[derive(Clone, Copy)]
struct HardLineCursor<'a> {
    hl_idx: usize,
    line_s: usize,
    hl_start: usize,
    hl_end: usize,
    grapheme_breaks: &'a [bool],
}

fn take_next_visual_slice(
    chars: &[char],
    xs: &[f32],
    cursor: HardLineCursor<'_>,
    max_w: f32,
    word_break: WordBreakMode,
    allow_emergency: bool,
) -> VisualSlice {
    let HardLineCursor {
        hl_idx,
        line_s,
        hl_start,
        hl_end,
        grapheme_breaks,
    } = cursor;
    let is_g_break = |idx: usize| {
        idx.checked_sub(hl_start)
            .and_then(|rel| grapheme_breaks.get(rel))
            .copied()
            .unwrap_or(true)
    };
    let base_x = xs[line_s];
    let mut last_fit_break: Option<(usize, usize, f32)> = None;
    let mut last_fit_char = line_s + 1;
    while last_fit_char < hl_end && !is_g_break(last_fit_char) {
        last_fit_char += 1;
    }
    let mut c = line_s + 1;
    while c <= hl_end {
        if !is_g_break(c) {
            c += 1;
            continue;
        }
        let trimmed_w = if char_is_break_ws(chars, c - 1) {
            last_fit_break.map_or(0.0, |(_, _, w)| w)
        } else {
            (xs[c] - base_x).max(0.0)
        };
        if trimmed_w > max_w + 0.5 {
            if c > last_fit_char {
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

mod layout;
use self::layout::{WrapEmitState, WrappedSliceEmitCtx, emit_single_wrapped_slice};
