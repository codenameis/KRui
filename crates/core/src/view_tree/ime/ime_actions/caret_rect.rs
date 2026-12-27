//! IME caret rectangle shaping and scroll offset calculation (read-only query helpers).

use crate::view_tree::grapheme::{
    update_input_scroll_x, update_textarea_scroll_y, TextareaScrollMetrics,
};
use crate::view_tree::key_routing::{resolve_editable_line_caret_rect, CaretRectGeom};
use crate::view_tree::node::compute_node_shaped_key;
use crate::view_tree::paint_text::compute_shaped_width_key;
use crate::view_tree::paint_text_decorations::single_line_input_align_dx;
use crate::view_tree::text_edit::compose_node_display_and_ime_ranges;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use krui_style::CompiledStyle;
use krui_text::ShapedTextLayout;
use std::rc::Rc;

type ImeNodeShapeState = (
    SemanticRole,
    String,
    usize,
    Rc<CompiledStyle>,
    f32,
    Option<f32>,
    bool,
);

fn extract_ime_node_shape_state(
    inner: &ViewTreeInner,
    nid: NodeId,
    eff_rect: LayoutRect,
    scale_pct: u32,
) -> Option<ImeNodeShapeState> {
    let node = inner.node(nid)?;
    let eff_bw = inner
        .active_transition_paint(nid, node.style.paint)
        .border_width;
    let (max_w, w_key) = compute_shaped_width_key(node.role, &node.style, eff_rect.width);
    let s_key = compute_node_shaped_key(&node.style.text, scale_pct, w_key);
    let c = compose_node_display_and_ime_ranges(inner, nid);
    let need =
        node.text_dirty() || node.cached_text_layout.is_none() || node.last_shaped_key != s_key;
    Some((
        node.role,
        c.display_string,
        c.active_caret_char,
        Rc::clone(&node.style),
        eff_bw,
        max_w,
        need,
    ))
}

pub(crate) fn resolve_ime_local_caret_rect(
    inner: &ViewTreeInner,
    nid: NodeId,
    eff_rect: LayoutRect,
    caret_width: f32,
) -> Option<LayoutRect> {
    let scale = inner.style.scale_factor();
    let scale_pct = (scale.clamp(1.0, 4.0) * 100.0).round() as u32;
    let (role, disp, caret_ch, style, eff_bw, max_w, need) =
        extract_ime_node_shape_state(inner, nid, eff_rect, scale_pct)?;
    let empty_lh = inner
        .text_engine
        .measure_empty_line_height_readonly(&style.text);
    if disp.is_empty() {
        let dx = single_line_input_align_dx(&style, role, eff_rect, 0.0);
        return Some(resolve_editable_line_caret_rect(
            CaretRectGeom {
                world_rect: eff_rect,
                effective_border_width: eff_bw,
                role,
                shaped: None,
                cursor_char: 0,
                cursor_x: dx,
                scroll_y: 0.0,
                empty_line_height: empty_lh,
                caret_width,
            },
            &style,
        ));
    }
    let ephemeral = if need {
        let eff_text = crate::view_tree::content_box::effective_node_text_style(role, style.text);
        Some(
            inner
                .text_engine
                .shape_styled_text_readonly(&disp, &eff_text, max_w, scale),
        )
    } else {
        None
    };
    let shaped = ephemeral.as_deref().or_else(|| {
        inner
            .node(nid)
            .and_then(|n| n.cached_text_layout.as_deref())
    });
    compute_ime_scrolled_caret_rect(
        inner,
        nid,
        (role, style, eff_bw, empty_lh, caret_width),
        caret_ch,
        eff_rect,
        shaped,
    )
}

fn compute_ime_scrolled_caret_rect(
    inner: &ViewTreeInner,
    nid: NodeId,
    (role, style, eff_bw, empty_lh, caret_width): (SemanticRole, Rc<CompiledStyle>, f32, f32, f32),
    caret_ch: usize,
    eff_rect: LayoutRect,
    shaped: Option<&ShapedTextLayout>,
) -> Option<LayoutRect> {
    let (raw_x, line_top, line_h, measured_w, measured_h) = shaped
        .map(|s| {
            let ln = s.line_for_char(caret_ch);
            (
                s.cursor_x_for_char(caret_ch),
                ln.line_top,
                ln.line_height.max(1.0),
                s.measured_width,
                s.measured_height,
            )
        })
        .unwrap_or((0.0, 0.0, empty_lh.max(1.0), 0.0, 0.0));
    let (cursor_x, scroll_y) = {
        let (prev_sx, prev_sy, needs_scroll) =
            inner.text_edit(nid).map_or((0.0, 0.0, false), |ed| {
                (ed.scroll_x, ed.scroll_y, ed.needs_caret_scroll)
            });
        if role == SemanticRole::MultilineTextInput {
            let sy = update_textarea_scroll_y(
                prev_sy,
                needs_scroll,
                TextareaScrollMetrics {
                    line_top,
                    line_height: line_h,
                    measured_height: measured_h,
                },
                eff_rect,
                &style,
            );
            (raw_x.max(0.0), sy)
        } else {
            let sx = update_input_scroll_x(prev_sx, raw_x, measured_w, eff_rect, &style);
            let dx = single_line_input_align_dx(&style, role, eff_rect, measured_w);
            ((raw_x - sx + dx).max(0.0), 0.0)
        }
    };
    Some(resolve_editable_line_caret_rect(
        CaretRectGeom {
            world_rect: eff_rect,
            effective_border_width: eff_bw,
            role,
            shaped,
            cursor_char: caret_ch,
            cursor_x,
            scroll_y,
            empty_line_height: empty_lh,
            caret_width,
        },
        &style,
    ))
}
