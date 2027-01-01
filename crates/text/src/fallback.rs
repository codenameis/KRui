//! Fallback `.notdef` box synthesis and fontless measurement for `krui-text`.

use crate::font_stacks::is_cjk_or_hangul;
use crate::line_layout::{MAX_NOTDEF_MASK_DIM, ShapedRunsOutput};
use crate::{
    FALLBACK_CJK_ADVANCE_MULTIPLIER, FALLBACK_LATIN_ADVANCE_RATIO, RasterizedGlyph,
    TextLineMetrics, build_hollow_notdef_mask, record_notdef_glyph_warning,
};
use krui_style::{Color, FontFamilyStack};

pub(crate) fn measure_fallback_dimensions(
    sanitized_text: &str,
    safe_font_size: f32,
    line_height_px: f32,
    max_width: Option<f32>,
) -> (f32, f32) {
    let advance = safe_font_size * FALLBACK_LATIN_ADVANCE_RATIO;
    let wrap_limit = max_width.filter(|&w| w > 0.0);
    let (mut mw, mut cx, mut rows) = (0.0_f32, 0.0_f32, 1_usize);
    for ch in sanitized_text.chars() {
        if ch == '\n' {
            mw = mw.max(cx);
            cx = 0.0;
            rows += 1;
            continue;
        }
        let step = if is_cjk_or_hangul(ch) {
            advance * FALLBACK_CJK_ADVANCE_MULTIPLIER
        } else {
            advance
        };
        if wrap_limit.is_some_and(|lim| cx > 0.0 && cx + step > lim) {
            mw = mw.max(cx);
            cx = 0.0;
            rows += 1;
        }
        cx += step;
    }
    mw = mw.max(cx);
    (mw, rows as f32 * line_height_px)
}

#[derive(Clone, Copy)]
pub(crate) struct NotdefGlyphGeom {
    pub(crate) x: f32,
    pub(crate) width: f32,
    pub(crate) font_size: f32,
    pub(crate) baseline_y: f32,
    pub(crate) scale: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct NotdefGlyphMeta {
    pub(crate) span_index: u16,
    pub(crate) char_start: u32,
    pub(crate) char_end: u32,
    pub(crate) glyph_color: Option<Color>,
}

pub(crate) fn build_cosmic_notdef_glyph(
    geom: NotdefGlyphGeom,
    glyph_key: u64,
    meta: NotdefGlyphMeta,
) -> RasterizedGlyph {
    let w = ((geom.width * geom.scale).round() as u32).clamp(6, MAX_NOTDEF_MASK_DIM);
    let h = ((geom.font_size * 0.75 * geom.scale).round() as u32).clamp(8, MAX_NOTDEF_MASK_DIM);
    let gx_phys = (geom.x * geom.scale).round();
    RasterizedGlyph {
        x: gx_phys / geom.scale,
        y: geom.baseline_y - (h as f32) / geom.scale,
        width: w,
        height: h,
        cache_key: glyph_key ^ 0xFFFF_0000_0000_0000,
        is_notdef: true,
        is_color: false,
        span_index: meta.span_index,
        char_start: meta.char_start,
        char_end: meta.char_end,
        glyph_color: meta.glyph_color,
        alpha_mask: build_hollow_notdef_mask(w, h),
        color_rgba: None,
        raster_desc: None,
    }
}

pub(crate) struct FallbackGlyphOpts {
    pub(crate) font_size: f32,
    pub(crate) line_height_px: f32,
    pub(crate) scale: f32,
    pub(crate) font_family: FontFamilyStack,
    pub(crate) has_rtl: bool,
    pub(crate) max_width: Option<f32>,
}

struct FinalizeFallbackState {
    line_idx: usize,
    font_size: f32,
    line_height_px: f32,
    scale: f32,
    cx: f32,
    line_start: usize,
    total_chars: usize,
    has_rtl: bool,
}

pub(crate) fn populate_fallback_glyphs(
    sanitized_text: &str,
    opts: FallbackGlyphOpts,
    out: &mut ShapedRunsOutput,
) {
    let FallbackGlyphOpts {
        font_size: safe_font_size,
        line_height_px,
        scale,
        font_family,
        has_rtl,
        max_width,
    } = opts;
    let adv = safe_font_size * FALLBACK_LATIN_ADVANCE_RATIO;
    let gw = ((safe_font_size * 0.5 * scale).round() as u32).clamp(4, MAX_NOTDEF_MASK_DIM);
    let gh = ((safe_font_size * 0.75 * scale).round() as u32).clamp(6, MAX_NOTDEF_MASK_DIM);
    let wrap_limit = max_width.filter(|&w| w > 0.0);
    let (mut cx, mut line_idx, mut line_start) = (0.0_f32, 0_usize, 0_usize);
    out.lines.clear();
    let total_chars = sanitized_text.chars().count();
    for (idx, g) in sanitized_text.chars().enumerate() {
        let wide = is_cjk_or_hangul(g);
        let step = if wide {
            adv * FALLBACK_CJK_ADVANCE_MULTIPLIER
        } else {
            adv
        };
        if g == '\n' {
            (out.char_x_offsets[idx], out.char_line_indices[idx]) = (cx, line_idx);
            push_fallback_line(
                out,
                line_idx,
                safe_font_size,
                (line_height_px, cx),
                (line_start, idx),
                has_rtl,
            );
            (line_idx, line_start, cx) = (line_idx + 1, idx + 1, 0.0);
            (out.char_x_offsets[idx + 1], out.char_line_indices[idx + 1]) = (0.0, line_idx);
            continue;
        }
        if wrap_limit.is_some_and(|lim| cx > 0.0 && cx + step > lim) {
            push_fallback_line(
                out,
                line_idx,
                safe_font_size,
                (line_height_px, cx),
                (line_start, idx),
                has_rtl,
            );
            (line_idx, line_start, cx) = (line_idx + 1, idx, 0.0);
        }
        (out.char_x_offsets[idx], out.char_line_indices[idx]) = (cx, line_idx);
        if !g.is_whitespace() {
            record_notdef_glyph_warning(font_family, g);
            let w = if wide {
                gw.saturating_mul(2).min(MAX_NOTDEF_MASK_DIM)
            } else {
                gw
            };
            out.glyphs.push(build_fallback_notdef_glyph(
                cx,
                line_idx,
                line_height_px,
                scale,
                (w, gh),
                idx as u32,
            ));
        }
        cx += step;
        (out.char_x_offsets[idx + 1], out.char_line_indices[idx + 1]) = (cx, line_idx);
    }
    finalize_fallback_runs(
        out,
        FinalizeFallbackState {
            line_idx,
            font_size: safe_font_size,
            line_height_px,
            scale,
            cx,
            line_start,
            total_chars,
            has_rtl,
        },
    );
}

fn mirror_rtl_fallback_lines(
    lines: &[TextLineMetrics],
    char_x_offsets: &mut [f32],
    mut glyphs: Option<(&mut [RasterizedGlyph], f32)>,
) {
    let total_offsets = char_x_offsets.len();
    for (i, line) in lines.iter().enumerate() {
        let w = line.line_width;
        if w <= 0.0 {
            continue;
        }
        let end_inclusive = if let Some(next) = lines.get(i + 1) {
            if next.start_char > line.end_char {
                line.end_char
            } else {
                line.end_char.saturating_sub(1)
            }
        } else {
            line.end_char
        };
        let end_excl = end_inclusive.saturating_add(1).min(total_offsets);
        if line.start_char < end_excl {
            for x in &mut char_x_offsets[line.start_char..end_excl] {
                *x = (w - *x).max(0.0);
            }
        }
        if let Some((ref mut gs, scale)) = glyphs {
            let safe_scale = scale.max(1e-3);
            for g in gs.iter_mut() {
                let ci = g.char_start as usize;
                if ci >= line.start_char && ci < line.end_char {
                    g.x = (w - g.x - g.width as f32 / safe_scale).max(0.0);
                }
            }
        }
    }
}

fn finalize_fallback_runs(out: &mut ShapedRunsOutput, st: FinalizeFallbackState) {
    let FinalizeFallbackState {
        line_idx,
        font_size: safe_font_size,
        line_height_px,
        scale,
        cx,
        line_start,
        total_chars,
        has_rtl,
    } = st;
    push_fallback_line(
        out,
        line_idx,
        safe_font_size,
        (line_height_px, cx),
        (line_start, total_chars),
        has_rtl,
    );
    if has_rtl {
        mirror_rtl_fallback_lines(
            &out.lines,
            &mut out.char_x_offsets,
            Some((&mut out.glyphs, scale)),
        );
    }
    out.measured_height = out
        .measured_height
        .max((line_idx + 1) as f32 * line_height_px);
}

fn build_fallback_notdef_glyph(
    cx: f32,
    line_idx: usize,
    line_height_px: f32,
    scale: f32,
    (w, gh): (u32, u32),
    char_idx: u32,
) -> RasterizedGlyph {
    let line_top = line_idx as f32 * line_height_px;
    RasterizedGlyph {
        x: cx,
        y: line_top + (line_height_px - (gh as f32 / scale)) * 0.5,
        width: w,
        height: gh,
        cache_key: 0xDEAD_0000_0000_0000 | ((w as u64) << 16) | (gh as u64),
        is_notdef: true,
        is_color: false,
        span_index: 0,
        char_start: char_idx,
        char_end: char_idx + 1,
        glyph_color: None,
        alpha_mask: build_hollow_notdef_mask(w, gh),
        color_rgba: None,
        raster_desc: None,
    }
}

fn push_fallback_line(
    out: &mut ShapedRunsOutput,
    line_idx: usize,
    safe_font_size: f32,
    (line_height_px, cx): (f32, f32),
    (start_char, end_char): (usize, usize),
    is_rtl: bool,
) {
    let ascent = safe_font_size * 0.80;
    let descent = safe_font_size * 0.20;
    let line_top = line_idx as f32 * line_height_px;
    let half_lead = (line_height_px - (ascent + descent)) * 0.5;
    out.lines.push(TextLineMetrics {
        line_index: line_idx,
        line_top,
        line_height: line_height_px,
        baseline_y: line_top + half_lead + ascent,
        ascent,
        descent,
        line_width: cx,
        start_char,
        end_char,
        is_rtl,
    });
    out.measured_width = out.measured_width.max(cx);
}

/// Populates unwrapped fallback `char_x_offsets` and `lines` without rasterizing `.notdef` masks.
pub(crate) fn populate_fallback_unwrapped_metrics(
    sanitized_text: &str,
    safe_font_size: f32,
    line_height_px: f32,
    has_rtl: bool,
    char_x_offsets: &mut [f32],
    lines: &mut Vec<TextLineMetrics>,
) -> (f32, f32) {
    let adv = safe_font_size * FALLBACK_LATIN_ADVANCE_RATIO;
    let (mut cx, mut line_idx, mut line_start, mut max_w) = (0.0_f32, 0_usize, 0_usize, 0.0_f32);
    lines.clear();
    let total_chars = sanitized_text.chars().count();
    let mut dummy = ShapedRunsOutput {
        char_x_offsets: Vec::new(),
        char_line_indices: Vec::new(),
        lines: Vec::new(),
        glyphs: Vec::new(),
        cluster_spans: Vec::new(),
        measured_width: 0.0,
        measured_height: 0.0,
    };
    for (idx, g) in sanitized_text.chars().enumerate() {
        let step = if is_cjk_or_hangul(g) {
            adv * FALLBACK_CJK_ADVANCE_MULTIPLIER
        } else {
            adv
        };
        if g == '\n' {
            push_fallback_line(
                &mut dummy,
                line_idx,
                safe_font_size,
                (line_height_px, cx),
                (line_start, idx),
                has_rtl,
            );
            max_w = max_w.max(cx);
            (char_x_offsets[idx], char_x_offsets[idx + 1]) = (cx, 0.0);
            (line_idx, line_start, cx) = (line_idx + 1, idx + 1, 0.0);
            continue;
        }
        char_x_offsets[idx] = cx;
        cx += step;
        char_x_offsets[idx + 1] = cx;
    }
    push_fallback_line(
        &mut dummy,
        line_idx,
        safe_font_size,
        (line_height_px, cx),
        (line_start, total_chars),
        has_rtl,
    );
    max_w = max_w.max(cx);
    if has_rtl {
        mirror_rtl_fallback_lines(&dummy.lines, char_x_offsets, None);
    }
    *lines = dummy.lines;
    (max_w, (line_idx + 1) as f32 * line_height_px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_unwrapped_newline_caret_and_multiline_rtl_mirror_each_line() {
        let mut offsets = vec![0.0_f32; 6];
        let mut lines = Vec::new();
        let _ = populate_fallback_unwrapped_metrics(
            "ab\ncd",
            16.0,
            20.0,
            false,
            &mut offsets,
            &mut lines,
        );
        assert_eq!(lines.len(), 2);
        assert!(
            offsets[2] > 0.0,
            "expected end-of-line-0 caret > 0, got {}",
            offsets[2]
        );
        assert_eq!(offsets[3], 0.0);

        let mut rtl_offsets = vec![0.0_f32; 8];
        let mut rtl_lines = Vec::new();
        let _ = populate_fallback_unwrapped_metrics(
            "مرح\nبا",
            16.0,
            20.0,
            true,
            &mut rtl_offsets,
            &mut rtl_lines,
        );
        assert_eq!(rtl_lines.len(), 2);
        assert!((rtl_offsets[0] - rtl_lines[0].line_width).abs() < 1e-3);
        assert_eq!(rtl_offsets[3], 0.0);
        assert!((rtl_offsets[4] - rtl_lines[1].line_width).abs() < 1e-3);
        assert_eq!(rtl_offsets[6], 0.0);

        let (mw, mh) = measure_fallback_dimensions("a\nb\nc", 16.0, 20.0, None);
        assert!(
            (mw - 9.6).abs() < 1e-3,
            "expected single-char width 9.6, got {mw}"
        );
        assert!(
            (mh - 60.0).abs() < 1e-3,
            "expected 3 lines = 60.0, got {mh}"
        );
        let (_, wrap_h) = measure_fallback_dimensions("abcdefghij", 16.0, 20.0, Some(18.0));
        assert!(
            (wrap_h - 200.0).abs() < 1e-3,
            "expected 10 wrapped single-char rows = 200.0, got {wrap_h}"
        );
    }
}
