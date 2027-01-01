//! Multi-line selection and IME preedit/clause underline geometry over [`ShapedTextLayout`].

use crate::ShapedTextLayout;
use crate::line_layout::line_range_segments;
use std::ops::Range;

/// Minimum horizontal width (logical px) for a visible selection or IME underline segment.
pub const MIN_IME_SEGMENT_WIDTH_PX: f32 = 2.0;

/// Default caret width (logical px) for collapsed IME candidate window anchor rects.
pub const DEFAULT_CANDIDATE_CARET_WIDTH_PX: f32 = 2.0;

/// A single per-line IME composition underline segment in local paragraph coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImeUnderlineSegment {
    /// Zero-based visual line index inside [`ShapedTextLayout::lines`].
    pub line_index: usize,
    /// Left X offset in logical pixels relative to paragraph origin.
    pub x: f32,
    /// Top Y offset of the line in logical pixels relative to paragraph origin.
    pub y: f32,
    /// Horizontal span width in logical pixels (`>= 2.0`).
    pub width: f32,
    /// Line height in logical pixels (used to position underlines at the bottom of the line box).
    pub height_hint: f32,
    /// `true` when this segment belongs to the active converted clause (`target_clause_char_range`).
    pub is_target_clause: bool,
}

/// Multi-line IME preedit underline segments and candidate window anchor rectangle.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ImeVisualGeometry {
    /// Per-line underline segments split accurately across soft-wrapped and `\n`-broken lines.
    pub underline_segments: Vec<ImeUnderlineSegment>,
    /// Candidate window anchor rect `(x, y, width, height)` in local text coordinates on the active line.
    pub candidate_cursor_rect: (f32, f32, f32, f32),
}

fn append_ime_segments(
    out: &mut Vec<ImeUnderlineSegment>,
    layout: &ShapedTextLayout,
    range: Range<usize>,
    is_target_clause: bool,
) {
    if range.start >= range.end {
        return;
    }
    for (line_index, x, y, width, height_hint) in
        line_range_segments(layout, range.start, range.end)
    {
        out.push(ImeUnderlineSegment {
            line_index,
            x,
            y,
            width,
            height_hint,
            is_target_clause,
        });
    }
}

fn resolve_candidate_cursor_rect(
    layout: &ShapedTextLayout,
    underline_segments: &[ImeUnderlineSegment],
    pre_start: usize,
) -> (f32, f32, f32, f32) {
    if let Some(seg) = underline_segments.iter().find(|seg| seg.is_target_clause) {
        (seg.x, seg.y, seg.width, seg.height_hint)
    } else if let Some(seg) = underline_segments.last() {
        (seg.x, seg.y, seg.width, seg.height_hint)
    } else {
        let line = layout.line_for_char(pre_start);
        (
            layout.cursor_x_for_char(pre_start),
            line.line_top,
            DEFAULT_CANDIDATE_CARET_WIDTH_PX,
            line.line_height,
        )
    }
}

/// Computes multi-line IME preedit underline segments and candidate window anchor geometry.
///
/// Splits `preedit_char_range` and optional `target_clause_char_range` cleanly across wrapped
/// and `\n`-delimited lines so `<textarea>` and multi-line editors never collapse IME underlines
/// onto line `0`.
pub fn compute_ime_visuals(
    layout: &ShapedTextLayout,
    preedit_char_range: Range<usize>,
    target_clause_char_range: Option<Range<usize>>,
) -> ImeVisualGeometry {
    let max_idx = layout.char_x_offsets.len().saturating_sub(1);
    let pre_start = preedit_char_range.start.min(max_idx);
    let pre_end = preedit_char_range.end.min(max_idx).max(pre_start);

    let clause = target_clause_char_range.and_then(|r| {
        let cs = r.start.clamp(pre_start, pre_end);
        let ce = r.end.clamp(cs, pre_end);
        (cs < ce).then_some(cs..ce)
    });

    let mut underline_segments = Vec::new();
    if pre_start < pre_end {
        if let Some(cl) = &clause {
            append_ime_segments(&mut underline_segments, layout, pre_start..cl.start, false);
            append_ime_segments(&mut underline_segments, layout, cl.start..cl.end, true);
            append_ime_segments(&mut underline_segments, layout, cl.end..pre_end, false);
        } else {
            append_ime_segments(&mut underline_segments, layout, pre_start..pre_end, false);
        }
    }

    let candidate_cursor_rect =
        resolve_candidate_cursor_rect(layout, &underline_segments, pre_start);
    ImeVisualGeometry {
        underline_segments,
        candidate_cursor_rect,
    }
}
