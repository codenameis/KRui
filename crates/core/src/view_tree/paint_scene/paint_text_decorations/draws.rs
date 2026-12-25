//! Text selection drag resolution and shaped glyph/IME primitive emission.

use super::{
    emit_ime_underlines, emit_text_selection_and_clause_boxes, ImeUnderlineSpec,
    TextSelectionDrawSpec,
};
use crate::scene::{DrawPrimitive, PaintScene};
use crate::view_tree::hit_test::effective_node_world_matrix_and_rect;
use crate::view_tree::node::is_node_text_selectable;
use crate::view_tree::paint_text::{compute_text_origins, ShapedNodeTextMeta, TextDrawContext};
use crate::view_tree::pointer_capture::SelectionGranularity;
use crate::view_tree::text_selection_granularity::{
    hit_test_node_char_at_local, line_bounds_for_char, word_bounds_for_char,
};
use crate::view_tree::ViewTreeInner;
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use krui_style::{Color, CompiledStyle};

pub(crate) fn single_line_input_align_dx(
    style: &CompiledStyle,
    role: SemanticRole,
    eff_rect: LayoutRect,
    measured_w: f32,
) -> f32 {
    if !role.is_single_line_input() {
        return 0.0;
    }
    let zero_rect = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: eff_rect.width.max(0.0),
        height: 0.0,
    };
    let cb = crate::view_tree::content_box::content_box_rect(zero_rect, &style.layout);
    let origin_x = crate::view_tree::paint_text::compute_text_origin_x_offset(
        style,
        role,
        eff_rect.width.max(0.0),
        measured_w,
    );
    (origin_x - cb.x).max(0.0)
}

pub(crate) fn apply_text_selection_drag(inner: &mut ViewTreeInner, x: f32, y: f32) -> bool {
    let Some(nid) = inner.interaction.selecting_node() else {
        return false;
    };
    if !inner.node(nid).is_some_and(is_node_text_selectable) {
        return false;
    }
    let (world_affine, local_rect) = effective_node_world_matrix_and_rect(inner, nid);
    let Some((lx, ly)) = world_affine.inverse().map(|inv| inv.transform_point(x, y)) else {
        return false;
    };
    let Some((drag_char, char_count, text, is_single_line)) =
        hit_test_node_char_at_local(inner, nid, lx, ly, local_rect)
    else {
        return false;
    };
    let is_secret = inner.node(nid).is_some_and(|n| n.is_secret());
    let gran = inner.interaction.selection_granularity();
    let ed = inner.ensure_text_edit(nid);
    let target = DragSelectionTarget {
        drag_char,
        char_count,
        text: &text,
        is_single_line,
        is_secret,
    };
    let (next_anchor, next_cursor) =
        resolve_drag_selection_range(gran, &target, ed.selection_anchor_char_idx);
    if ed.selection_anchor_char_idx != next_anchor || ed.cursor_char_idx != next_cursor {
        ed.selection_anchor_char_idx = next_anchor;
        ed.cursor_char_idx = next_cursor;
        ed.preferred_x = None;
        ed.needs_caret_scroll = true;
        let _ = inner.interaction.set_caret_visible(true);
        inner.mark_dirty();
        true
    } else {
        false
    }
}

struct DragSelectionTarget<'a> {
    drag_char: usize,
    char_count: usize,
    text: &'a str,
    is_single_line: bool,
    is_secret: bool,
}

fn resolve_drag_selection_range(
    gran: SelectionGranularity,
    target: &DragSelectionTarget<'_>,
    current_anchor: Option<usize>,
) -> (Option<usize>, usize) {
    match gran {
        SelectionGranularity::Char => (current_anchor, target.drag_char),
        SelectionGranularity::Word {
            anchor_start,
            anchor_end,
        } => {
            if target.is_secret {
                return (Some(0), target.char_count);
            }
            let span = word_bounds_for_char(target.text, target.drag_char);
            compute_granularity_drag_span((anchor_start, anchor_end), span)
        }
        SelectionGranularity::Line {
            anchor_start,
            anchor_end,
        } => {
            if target.is_single_line {
                (Some(0), target.char_count)
            } else {
                let span = line_bounds_for_char(target.text, target.drag_char);
                compute_granularity_drag_span((anchor_start, anchor_end), span)
            }
        }
    }
}

fn compute_granularity_drag_span(
    (anchor_start, anchor_end): (usize, usize),
    (span_start, span_end): (usize, usize),
) -> (Option<usize>, usize) {
    if span_start < anchor_start {
        (Some(anchor_end), span_start)
    } else if span_end > anchor_end {
        (Some(anchor_start), span_end)
    } else {
        (Some(anchor_start), anchor_end)
    }
}

fn resolve_shaped_text_layout_positions(
    shaped: &krui_text::ShapedTextLayout,
    style: &CompiledStyle,
    active_cursor_char: usize,
    ctx: TextDrawContext,
) -> (f32, f32, f32) {
    let (base_origin_x, base_origin_y) =
        compute_text_origins(style, ctx.role, ctx.world_rect, shaped);
    let (origin_x, origin_y) = (base_origin_x - ctx.scroll_x, base_origin_y - ctx.scroll_y);
    let measured_w = if ctx.showing_placeholder {
        0.0
    } else {
        shaped.measured_width
    };
    let align_dx = single_line_input_align_dx(style, ctx.role, ctx.world_rect, measured_w);
    let cursor_x = if ctx.showing_placeholder {
        align_dx
    } else {
        (shaped.cursor_x_for_char(active_cursor_char) + align_dx - ctx.scroll_x).max(0.0)
    };
    (origin_x, origin_y, cursor_x)
}

pub(in crate::view_tree::paint_scene) fn emit_shaped_glyph_and_ime_primitives(
    scene: &mut PaintScene,
    shaped: &krui_text::ShapedTextLayout,
    style: &CompiledStyle,
    meta: ShapedNodeTextMeta,
    ctx: TextDrawContext,
) -> f32 {
    let (active_cursor_char, preedit_range, clause_range, is_secret, sel_anchor) = meta;
    let (origin_x, origin_y, cursor_x) =
        resolve_shaped_text_layout_positions(shaped, style, active_cursor_char, ctx);
    emit_text_selection_and_clause_boxes(
        scene,
        shaped,
        TextSelectionDrawSpec {
            origin_x,
            origin_y,
            active_cursor_char,
            clause_range: if is_secret { None } else { clause_range },
            sel_anchor,
            ctx,
        },
    );
    let glyphs = recolor_selected_glyphs_if_needed(
        &shaped.glyphs,
        sel_anchor,
        active_cursor_char,
        ctx.selection_fg,
    );
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x,
        origin_y,
        clip: ctx.clip_bounds,
        clip_radius: ctx.clip_radius,
        clip_radii: ctx.clip_radii,
        transform: ctx.transform,
        opacity: ctx.opacity,
        color: ctx.text_color,
        glyphs,
    });
    if !is_secret {
        if let Some(preedit_range) = preedit_range {
            emit_ime_underlines(
                scene,
                shaped,
                ImeUnderlineSpec {
                    origin_x,
                    origin_y,
                    preedit_range,
                    clause_range,
                    scale_factor: scene.scale_factor,
                    ctx,
                },
            );
        }
    }
    cursor_x
}

fn recolor_selected_glyphs_if_needed(
    glyphs: &std::sync::Arc<[krui_text::RasterizedGlyph]>,
    sel_anchor: Option<usize>,
    active_cursor_char: usize,
    selection_fg: Option<Color>,
) -> std::sync::Arc<[krui_text::RasterizedGlyph]> {
    let Some(fg) = selection_fg else {
        return glyphs.clone();
    };
    let Some(anchor) = sel_anchor.filter(|&a| a != active_cursor_char) else {
        return glyphs.clone();
    };
    let (s, e) = (
        anchor.min(active_cursor_char) as u32,
        anchor.max(active_cursor_char) as u32,
    );
    let mut out = glyphs.to_vec();
    for g in &mut out {
        if g.char_end > s && g.char_start < e {
            g.glyph_color = Some(fg);
        }
    }
    std::sync::Arc::from(out)
}
