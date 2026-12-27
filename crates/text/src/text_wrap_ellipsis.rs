//! CSS Text 3 whitespace collapsing, `word-break: keep-all` Hangul/CJK eojeol line splitting,
//! single-line `text-overflow: ellipsis`, and multi-line `line-clamp` truncation helpers.

use crate::line_layout::{LineLayoutConfig, SanitizedRichSpan};
use cosmic_text::Wrap;
use krui_style::{OverflowWrapMode, WhiteSpaceMode, WordBreakMode};

/// Normalizes `text` according to CSS Text 3 `white-space` collapsing rules.
pub(crate) fn normalize_white_space(text: &str, mode: WhiteSpaceMode) -> String {
    if !mode.collapses_spaces() {
        return text.to_owned();
    }
    if mode == WhiteSpaceMode::PreLine {
        return normalize_pre_line(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut in_ws = false;
    for ch in text.chars() {
        if ch.is_ascii_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            out.push(ch);
            in_ws = false;
        }
    }
    out
}

/// Zero-allocation fast path returning `Cow::Borrowed(raw)` when `raw` needs no sanitization or whitespace normalization.
pub(crate) fn sanitize_and_normalize_cow(
    raw: &str,
    mode: WhiteSpaceMode,
) -> std::borrow::Cow<'_, str> {
    if is_clean_for_mode(raw, mode) {
        std::borrow::Cow::Borrowed(raw)
    } else {
        std::borrow::Cow::Owned(normalize_white_space(
            &krui_style::sanitize_untrusted_text(raw),
            mode,
        ))
    }
}

fn is_clean_for_mode(raw: &str, mode: WhiteSpaceMode) -> bool {
    if raw.is_ascii() {
        return is_clean_ascii_for_mode(raw.as_bytes(), mode);
    }
    let collapses = mode.collapses_spaces();
    let pre_line = mode == WhiteSpaceMode::PreLine;
    let mut prev_space = false;
    for ch in raw.chars() {
        if krui_style::is_bidi_control_char(ch)
            || ch == '\0'
            || (ch.is_control() && ch != '\n' && ch != '\t')
        {
            return false;
        }
        if collapses {
            if ch == ' ' {
                if prev_space {
                    return false;
                }
                prev_space = true;
            } else if (pre_line && ch == '\t') || (!pre_line && ch.is_ascii_whitespace()) {
                return false;
            } else {
                prev_space = false;
            }
        }
    }
    true
}

fn is_clean_ascii_for_mode(bytes: &[u8], mode: WhiteSpaceMode) -> bool {
    let collapses = mode.collapses_spaces();
    let pre_line = mode == WhiteSpaceMode::PreLine;
    let mut prev_space = false;
    for &b in bytes {
        if b == b' ' {
            if collapses && prev_space {
                return false;
            }
            prev_space = true;
            continue;
        }
        prev_space = false;
        if b < 0x20 || b == 0x7f {
            let allowed = (b == b'\n' && (!collapses || pre_line)) || (b == b'\t' && !collapses);
            if !allowed {
                return false;
            }
        }
    }
    true
}

fn normalize_pre_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (idx, line) in text.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let mut in_ws = false;
        for ch in line.chars() {
            if ch == '\r' {
                continue;
            }
            if ch == ' ' || ch == '\t' {
                if !in_ws {
                    out.push(' ');
                    in_ws = true;
                }
            } else {
                out.push(ch);
                in_ws = false;
            }
        }
    }
    out
}

/// Normalizes multi-span rich paragraph text according to `mode`, returning the joined string.
pub(crate) fn normalize_spans_white_space(
    spans: &mut [SanitizedRichSpan],
    mode: WhiteSpaceMode,
) -> String {
    let mut full = String::new();
    if !mode.collapses_spaces() {
        for sp in spans.iter() {
            full.push_str(&sp.text);
        }
        return full;
    }
    let preserve_nl = mode.preserves_newlines();
    let mut prev_space = false;
    for sp in spans.iter_mut() {
        let mut clean = String::with_capacity(sp.text.len());
        for ch in sp.text.chars() {
            if ch == '\r' {
                continue;
            }
            if preserve_nl && ch == '\n' {
                clean.push('\n');
                prev_space = false;
            } else if ch.is_ascii_whitespace() {
                if !prev_space {
                    clean.push(' ');
                    prev_space = true;
                }
            } else {
                clean.push(ch);
                prev_space = false;
            }
        }
        full.push_str(&clean);
        sp.text = clean;
    }
    full
}

/// Maps KRui wrapping modes to `cosmic_text::Wrap`.
pub(crate) const fn cosmic_wrap_for_config(cfg: &LineLayoutConfig) -> Wrap {
    if !cfg.white_space.allows_wrap() {
        Wrap::None
    } else if matches!(cfg.word_break, WordBreakMode::BreakAll) {
        Wrap::Glyph
    } else if matches!(
        cfg.overflow_wrap,
        OverflowWrapMode::BreakWord | OverflowWrapMode::Anywhere
    ) {
        Wrap::WordOrGlyph
    } else {
        Wrap::Word
    }
}

/// Computes `(slice_start_byte, slice_end_byte)` lines for `word-break: keep-all` so Hangul/CJK
/// words only wrap at whitespace boundaries (unless `overflow-wrap` forces emergency glyph wrap).
pub(crate) fn compute_keep_all_line_slices(
    unwrapped_buf: &cosmic_text::Buffer,
    full_text: &str,
    max_w: f32,
    letter_spacing_px: f32,
) -> Vec<(usize, usize)> {
    let mut slices = Vec::new();
    let mut para_offsets = Vec::new();
    let mut cur_b = 0_usize;
    for raw_line in full_text.split('\n') {
        para_offsets.push((cur_b, cur_b + raw_line.len()));
        cur_b += raw_line.len() + 1;
    }
    let mut runs_by_line: Vec<Vec<(usize, usize, f32)>> = vec![Vec::new(); para_offsets.len()];
    for run in unwrapped_buf.layout_runs() {
        if let Some(bucket) = runs_by_line.get_mut(run.line_i) {
            for g in run.glyphs.iter() {
                bucket.push((g.start, g.end, (g.w + letter_spacing_px).max(0.0)));
            }
        }
    }
    for (p_idx, &(ps, pe)) in para_offsets.iter().enumerate() {
        let Some(para) = full_text.get(ps..pe) else {
            continue;
        };
        split_single_keep_all_para(para, ps, &runs_by_line[p_idx], max_w, &mut slices);
    }
    if slices.is_empty() {
        slices.push((0, 0));
    }
    slices
}

fn split_single_keep_all_para(
    para: &str,
    para_base: usize,
    glyphs: &[(usize, usize, f32)],
    max_w: f32,
    out: &mut Vec<(usize, usize)>,
) {
    let words = collect_non_ws_ranges(para);
    if words.is_empty() {
        out.push((para_base, para_base + para.len()));
        return;
    }
    let para_len = para.len();
    let mut prefix = vec![0.0_f32; para_len + 1];
    for &(gs, ge, gw) in glyphs {
        if ge > gs && gs < para_len {
            prefix[gs + 1] += gw;
        }
    }
    for i in 1..=para_len {
        prefix[i] += prefix[i - 1];
    }
    let (mut cur_s, mut cur_e) = (0, words[0].1);
    for &(ws, we) in words.iter().skip(1) {
        let span_w = prefix[we.min(para_len)] - prefix[cur_s.min(para_len)];
        if span_w <= max_w + 0.5 {
            cur_e = we;
        } else {
            out.push((para_base + cur_s, para_base + cur_e));
            cur_s = ws;
            cur_e = we;
        }
    }
    out.push((para_base + cur_s, para_base + cur_e));
}

fn collect_non_ws_ranges(para: &str) -> Vec<(usize, usize)> {
    let mut words = Vec::new();
    let mut active_start: Option<usize> = None;
    for (b, ch) in para.char_indices() {
        if ch.is_whitespace() {
            if let Some(s) = active_start.take() {
                words.push((s, b));
            }
        } else if active_start.is_none() {
            active_start = Some(b);
        }
    }
    if let Some(s) = active_start {
        words.push((s, para.len()));
    }
    words
}
