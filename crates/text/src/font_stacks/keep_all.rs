//! `word-break: keep-all` cosmic buffer shaping built on top of `text_wrap_ellipsis` line slices.

use super::{FontContext, populate_buffer_lines};
use crate::line_layout::LineLayoutConfig;
use crate::text_wrap_ellipsis::compute_keep_all_line_slices;
use cosmic_text::{Align, AttrsOwned, Buffer, Metrics, Wrap};
use krui_style::OverflowWrapMode;
use std::ops::Range;

/// Shapes a `word-break: keep-all` paragraph by breaking at Hangul/CJK whitespace eojeols first.
pub(super) fn shape_keep_all_cosmic_buffer(
    ctx: &mut FontContext,
    full_text: &str,
    cfg: LineLayoutConfig,
    safe_cosmic_lh: f32,
    (strut_attrs, ranged_attrs): (&AttrsOwned, &[(Range<usize>, AttrsOwned)]),
    line_align: Option<Align>,
) -> (Buffer, Vec<usize>) {
    let mut unwrapped = Buffer::new(
        &mut ctx.font_system,
        Metrics::new(cfg.font_size, safe_cosmic_lh),
    );
    unwrapped.set_wrap(&mut ctx.font_system, Wrap::None);
    unwrapped.set_size(&mut ctx.font_system, None, None);
    drop(populate_buffer_lines(
        &mut unwrapped,
        full_text,
        None,
        strut_attrs,
        ranged_attrs,
        None,
    ));
    unwrapped.shape_until_scroll(&mut ctx.font_system, false);
    let slices = compute_keep_all_line_slices(
        &unwrapped,
        full_text,
        cfg.max_width.unwrap_or(f32::INFINITY),
        cfg.letter_spacing_px,
    );
    let mut buffer = Buffer::new(
        &mut ctx.font_system,
        Metrics::new(cfg.font_size, safe_cosmic_lh),
    );
    let emergency_wrap = if matches!(
        cfg.overflow_wrap,
        OverflowWrapMode::BreakWord | OverflowWrapMode::Anywhere
    ) {
        Wrap::Glyph
    } else {
        Wrap::None
    };
    buffer.set_wrap(&mut ctx.font_system, emergency_wrap);
    buffer.set_size(&mut ctx.font_system, cfg.max_width, None);
    let offsets = populate_buffer_lines(
        &mut buffer,
        full_text,
        Some(&slices),
        strut_attrs,
        ranged_attrs,
        line_align,
    );
    buffer.shape_until_scroll(&mut ctx.font_system, false);
    (buffer, offsets)
}
