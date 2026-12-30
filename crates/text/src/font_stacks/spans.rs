//! Rich span attribute segmentation and `cosmic_text::Buffer` line population.

use super::FontContext;
use super::keep_all::shape_keep_all_cosmic_buffer;
use super::span_attrs::{MatchedFace, SanitizedRichSpan, make_span_attrs, resolve_cosmic_align};
use crate::cache::normalize_font_weight;
use crate::font_metrics::CachedFaceMeta;
use crate::line_layout::LineLayoutConfig;
use crate::text_wrap_ellipsis::cosmic_wrap_for_config;
use cosmic_text::{Align, AttrsList, AttrsOwned, Buffer, BufferLine, LineEnding, Metrics, Shaping};
use krui_style::{FontFamilyStack, WordBreakMode};
use std::ops::Range;

fn build_ranged_span_attrs(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
) -> Vec<(Range<usize>, AttrsOwned)> {
    let mut ranged = Vec::new();
    let mut cursor_b = 0_usize;
    for (span_idx, span) in spans.iter().enumerate() {
        ctx.ensure_stack_resolved(span.font_family);
        if span.text.is_empty() {
            continue;
        }
        let candidates = ctx
            .resolved_stacks
            .get(&span.font_family)
            .map(|s| s.candidates.clone())
            .unwrap_or_default();
        let req_w = normalize_font_weight(span.font_weight);
        append_span_runs(
            ctx,
            span_idx,
            span,
            (&candidates, req_w),
            &mut cursor_b,
            &mut ranged,
        );
    }
    ranged
}

fn append_span_runs(
    ctx: &mut FontContext,
    span_idx: usize,
    span: &SanitizedRichSpan,
    (candidates, req_w): (&[&'static str], u16),
    cursor_b: &mut usize,
    ranged: &mut Vec<(Range<usize>, AttrsOwned)>,
) {
    let base_b = *cursor_b;
    *cursor_b += span.text.len();
    let mut run_start = 0usize;
    let mut active_face: Option<Option<MatchedFace>> = None;
    for (idx, ch) in span.text.char_indices() {
        if ch.is_whitespace() {
            continue;
        }
        let next_face = ctx.resolve_char_face(
            candidates,
            ch,
            req_w,
            span.italic,
            crate::FontLoadPolicy::NoLoad,
        );
        match &active_face {
            None => active_face = Some(next_face),
            Some(prev) if *prev != next_face => {
                ranged.push((
                    (base_b + run_start)..(base_b + idx),
                    make_span_attrs(span_idx, span, req_w, prev.as_ref()),
                ));
                active_face = Some(next_face);
                run_start = idx;
            }
            _ => {}
        }
    }
    if !span.text.is_empty() {
        let last = active_face.flatten();
        ranged.push((
            (base_b + run_start)..(base_b + span.text.len()),
            make_span_attrs(span_idx, span, req_w, last.as_ref()),
        ));
    }
}

pub(crate) fn shape_rich_cosmic_buffer(
    ctx: &mut FontContext,
    spans: &[SanitizedRichSpan],
    full_text: &str,
    cfg: LineLayoutConfig,
) -> ((Buffer, Vec<usize>), CachedFaceMeta) {
    let safe_cosmic_lh = (cfg.font_size * 4.0).max(16.0);
    let (base_fam, base_w, base_it) = spans
        .first()
        .map_or((FontFamilyStack::FluentUI, 400, false), |s| {
            (s.font_family, s.font_weight, s.italic)
        });
    let (strut_attrs, strut_meta) =
        ctx.resolve_strut(base_fam, base_w, base_it, crate::FontLoadPolicy::NoLoad);
    // [Domain Why]: cosmic-text panics inside `shape_until_scroll` when fontdb has zero faces;
    // return an empty Buffer so callers fall back cleanly to arithmetic shaping.
    if ctx.font_system.db().faces().next().is_none() {
        let empty = Buffer::new_empty(Metrics::new(cfg.font_size, safe_cosmic_lh));
        return ((empty, Vec::new()), strut_meta);
    }
    let ranged_attrs = build_ranged_span_attrs(ctx, spans);
    let line_align = resolve_cosmic_align(cfg.align, cfg.direction, cfg.clamp_width.is_some());

    if cfg.white_space.allows_wrap()
        && cfg.word_break == WordBreakMode::KeepAll
        && cfg.max_width.is_some()
    {
        let res = shape_keep_all_cosmic_buffer(
            ctx,
            full_text,
            cfg,
            safe_cosmic_lh,
            (&strut_attrs, &ranged_attrs),
            line_align,
        );
        return (res, strut_meta);
    }

    let mut buffer = Buffer::new(
        &mut ctx.font_system,
        Metrics::new(cfg.font_size, safe_cosmic_lh),
    );
    buffer.set_wrap(&mut ctx.font_system, cosmic_wrap_for_config(&cfg));
    buffer.set_size(&mut ctx.font_system, cfg.clamp_width, None);
    let offsets = populate_buffer_lines(
        &mut buffer,
        full_text,
        None,
        &strut_attrs,
        &ranged_attrs,
        line_align,
    );
    buffer.shape_until_scroll(&mut ctx.font_system, false);
    ((buffer, offsets), strut_meta)
}

pub(crate) fn populate_buffer_lines(
    buffer: &mut Buffer,
    full_text: &str,
    explicit_slices: Option<&[(usize, usize)]>,
    strut_attrs: &AttrsOwned,
    ranged_attrs: &[(Range<usize>, AttrsOwned)],
    line_align: Option<Align>,
) -> Vec<usize> {
    let mut lines = Vec::new();
    let mut offsets = Vec::new();
    let mut push_slice = |s_b: usize, e_b: usize| {
        offsets.push(s_b);
        let mut attrs_list = AttrsList::new(strut_attrs.as_attrs());
        for (range, owned) in ranged_attrs {
            let s = range.start.max(s_b);
            let e = range.end.min(e_b);
            if s < e {
                attrs_list.add_span((s - s_b)..(e - s_b), owned.as_attrs());
            }
        }
        let Some(line_text) = full_text.get(s_b..e_b) else {
            return;
        };
        let mut buf_line =
            BufferLine::new(line_text, LineEnding::Lf, attrs_list, Shaping::Advanced);
        buf_line.set_align(line_align);
        lines.push(buf_line);
    };
    if let Some(slices) = explicit_slices {
        for &(s_b, e_b) in slices {
            push_slice(s_b, e_b);
        }
    } else {
        let mut line_start_b = 0_usize;
        for raw_line in full_text.split('\n') {
            let line_end_b = line_start_b + raw_line.len();
            push_slice(line_start_b, line_end_b);
            line_start_b = line_end_b + 1;
        }
    }
    buffer.lines = lines;
    offsets
}
