//! IME caret rectangle shaping and scroll offset calculation (read-only query helpers).

use crate::view_tree::content_box::{compute_shaped_width_key, single_line_input_align_dx};
use crate::view_tree::grapheme::{
    TextareaScrollMetrics, update_input_scroll_x, update_textarea_scroll_y,
};
use crate::view_tree::node::compute_node_shaped_key;
use crate::view_tree::text_edit::compose_node_display_and_ime_ranges;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_style::CompiledStyle;
use krui_style::LayoutRect;
use krui_text::ShapedTextLayout;
use std::rc::Rc;

/// Minimum height (logical px) for an input caret rectangle when container space allows.
const MIN_CARET_HEIGHT: f32 = 12.0;
/// Right-edge safety margin (logical px) so the caret remains visible inside the input border.
pub const CARET_RIGHT_MARGIN: f32 = 5.0;

pub(crate) struct CaretRectGeom<'a> {
    pub(crate) world_rect: LayoutRect,
    pub(crate) effective_border_width: f32,
    pub(crate) role: SemanticRole,
    pub(crate) shaped: Option<&'a ShapedTextLayout>,
    pub(crate) cursor_char: usize,
    pub(crate) cursor_x: f32,
    pub(crate) scroll_y: f32,
    pub(crate) empty_line_height: f32,
    pub(crate) caret_width: f32,
}

pub(crate) fn resolve_editable_line_caret_rect(
    geom: CaretRectGeom<'_>,
    style: &CompiledStyle,
) -> LayoutRect {
    let CaretRectGeom {
        world_rect,
        effective_border_width,
        role,
        shaped: shaped_opt,
        cursor_char: active_cursor_char,
        cursor_x,
        scroll_y,
        empty_line_height,
        caret_width,
    } = geom;
    let cb = crate::view_tree::content_box::content_box_rect(world_rect, &style.layout);
    let clip_box = crate::view_tree::content_box::text_clip_box_rect(
        world_rect,
        &style.layout,
        effective_border_width,
    );
    let edges = style.layout.effective_border_edges();
    let br = edges.right.max(effective_border_width).max(0.0);
    let min_x = cb.x;
    let right_reserve =
        crate::view_tree::content_box::CARET_RIGHT_RESERVE_PX.min(br + CARET_RIGHT_MARGIN);
    let max_x = (world_rect.x + world_rect.width - br - right_reserve).max(min_x);
    let x = (min_x + cursor_x.max(0.0)).clamp(min_x, max_x);

    let min_h = MIN_CARET_HEIGHT.min(clip_box.height.max(1.0));
    let (raw_y, raw_h) = if let Some(shaped) = shaped_opt.filter(|s| !s.lines.is_empty()) {
        let origin_y = if role.is_single_line_input() {
            cb.y + (cb.height - shaped.measured_height) * 0.5
        } else {
            cb.y - scroll_y
        };
        let ln = shaped.line_for_char(active_cursor_char);
        let h = ln.line_height.max(min_h);
        let mid = origin_y + ln.line_top + ln.line_height * 0.5;
        (mid - h * 0.5, h)
    } else {
        let h = empty_line_height.max(min_h);
        let y = if role.is_single_line_input() {
            cb.y + (cb.height - h) * 0.5
        } else {
            cb.y - scroll_y
        };
        (y, h)
    };
    let (y, height) = clamp_vertical_span(raw_y, raw_h, clip_box);
    LayoutRect {
        x,
        y,
        width: caret_width.max(1.0),
        height,
    }
}

pub(crate) fn clamp_vertical_span(raw_y: f32, raw_h: f32, clip: LayoutRect) -> (f32, f32) {
    if clip.height <= 0.0 {
        return (raw_y, raw_h.max(1.0));
    }
    let clip_bottom = clip.y + clip.height;
    let h = raw_h.clamp(1.0_f32.min(clip.height), clip.height);
    let y = raw_y.clamp(clip.y, (clip_bottom - h).max(clip.y));
    (y, h)
}

/// Computes the local-space caret rectangle (`LayoutRect`) for an `<input>` node given its
/// `world_rect`, `style`, `cursor_x` offset (relative to `content_box_rect.x`), and `caret_width`.
pub fn caret_rect(
    world_rect: LayoutRect,
    style: &CompiledStyle,
    cursor_x: f32,
    caret_width: f32,
) -> LayoutRect {
    let fs = style.text.font_size.max(8.0);
    let fallback_lh = style.text.line_height.resolve_px(fs, fs * 1.2);
    resolve_editable_line_caret_rect(
        CaretRectGeom {
            world_rect,
            effective_border_width: style.paint.border_width,
            role: SemanticRole::TextInput,
            shaped: None,
            cursor_char: 0,
            cursor_x,
            scroll_y: 0.0,
            empty_line_height: fallback_lh,
            caret_width,
        },
        style,
    )
}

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
    let font_epoch = inner.text_engine.font_face_epoch();
    let s_key = compute_node_shaped_key(&node.style.text, scale_pct, w_key, font_epoch);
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
            .map(|c| c.shaped.as_ref())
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
