//! Top-Layer `<select>` dropdown popup state types and viewport/scroll geometry helpers.

use crate::view_tree::clip_shape::transform_rect_aabb;
use crate::view_tree::style_bridge::world_geom::effective_node_world_matrix_and_rect;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use krui_style::{Color, ScrollbarWidth};

pub(super) const SELECT_POPUP_ROW_HEIGHT_PX: f32 = 30.0;
pub(super) const SELECT_POPUP_PADDING_PX: f32 = 4.0;
const SELECT_POPUP_GAP_PX: f32 = 4.0;
const SELECT_POPUP_MAX_HEIGHT_PX: f32 = 216.0;
const SELECT_POPUP_MIN_WIDTH_PX: f32 = 96.0;
const SELECT_POPUP_VIEWPORT_MARGIN_PX: f32 = 4.0;

/// Scrollbar layout metadata returned to `paint_scene` after emitting the popup overlay.
pub(crate) struct SelectPopupScrollbar {
    pub(crate) popup_rect: LayoutRect,
    pub(crate) scroll_y: f32,
    pub(crate) max_scroll_y: f32,
    pub(crate) scrollbar_width: ScrollbarWidth,
    pub(crate) scrollbar_color: Option<(Color, Color)>,
}

/// Active Top-Layer `<select>` dropdown popup state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SelectPopupState {
    pub(crate) select_id: NodeId,
    pub(crate) highlighted_index: usize,
    pub(crate) scroll_y: f32,
    pub(crate) pointer_hovered: bool,
}

/// Top-Layer overlay stack stored on `ViewTreeInner`, rendered above all DOM clip containers.
#[derive(Default)]
pub(crate) struct OverlayStack {
    pub(crate) select_popup: Option<SelectPopupState>,
}

/// Screen-space geometry for an open `<select>` dropdown popup.
#[derive(Clone, Copy, Debug)]
pub(super) struct SelectPopupGeometry {
    pub(super) popup_rect: LayoutRect,
    pub(super) inner_clip: LayoutRect,
    pub(super) max_scroll_y: f32,
}

pub(super) fn resolve_current_select_index(inner: &ViewTreeInner, select_id: NodeId) -> usize {
    let Some(node) = inner.node(select_id) else {
        return 0;
    };
    let Some(ctrl) = inner.control(select_id) else {
        return 0;
    };
    if ctrl.select_options.is_empty() {
        return 0;
    }
    ctrl.selected_option_idx
        .or_else(|| {
            ctrl.select_options
                .iter()
                .position(|(v, _, _)| *v == node.text)
        })
        .unwrap_or(0)
        .min(ctrl.select_options.len() - 1)
}

/// Computes Top-Layer screen-space geometry for `select_id`, auto-flipping above the `<select>`
/// box when downward placement would overflow `viewport_h` and upward space is larger.
pub(super) fn compute_select_popup_geometry(
    inner: &ViewTreeInner,
    select_id: NodeId,
) -> Option<SelectPopupGeometry> {
    let node = inner.node(select_id)?;
    if node.is_disabled() || node.role != SemanticRole::ComboBox {
        return None;
    }
    let opt_count = inner
        .control(select_id)
        .map_or(0, |c| c.select_options.len());
    if opt_count == 0 {
        return None;
    }
    let (vw, vh) = inner.style.last_viewport();
    let (aff, local_rect) = effective_node_world_matrix_and_rect(inner, select_id);
    let anchor = transform_rect_aabb(aff, local_rect);
    let content_h = opt_count as f32 * SELECT_POPUP_ROW_HEIGHT_PX;
    let (popup_y, popup_h) = compute_popup_vertical_span(anchor, content_h, vh);
    let popup_w = anchor.width.max(SELECT_POPUP_MIN_WIDTH_PX);
    let max_x =
        (vw - popup_w - SELECT_POPUP_VIEWPORT_MARGIN_PX).max(SELECT_POPUP_VIEWPORT_MARGIN_PX);
    let popup_x = if vw > popup_w {
        anchor.x.clamp(SELECT_POPUP_VIEWPORT_MARGIN_PX, max_x)
    } else {
        0.0
    };
    let popup_rect = LayoutRect {
        x: popup_x,
        y: popup_y,
        width: popup_w,
        height: popup_h,
    };
    let inner_h = (popup_h - SELECT_POPUP_PADDING_PX * 2.0).max(1.0);
    let inner_clip = LayoutRect {
        x: popup_rect.x + 1.0,
        y: popup_rect.y + SELECT_POPUP_PADDING_PX,
        width: (popup_rect.width - 2.0).max(1.0),
        height: inner_h,
    };
    Some(SelectPopupGeometry {
        popup_rect,
        inner_clip,
        max_scroll_y: (content_h - inner_h).max(0.0),
    })
}

fn compute_popup_vertical_span(anchor: LayoutRect, content_h: f32, vh: f32) -> (f32, f32) {
    let ideal_h = content_h + SELECT_POPUP_PADDING_PX * 2.0;
    let below_top = anchor.y + anchor.height + SELECT_POPUP_GAP_PX;
    let space_below = (vh - below_top - SELECT_POPUP_VIEWPORT_MARGIN_PX).max(0.0);
    let space_above = (anchor.y - SELECT_POPUP_GAP_PX - SELECT_POPUP_VIEWPORT_MARGIN_PX).max(0.0);
    let flip_up =
        ideal_h.min(SELECT_POPUP_MAX_HEIGHT_PX) > space_below && space_above > space_below;
    let avail_h = if flip_up { space_above } else { space_below };
    let min_box_h = SELECT_POPUP_ROW_HEIGHT_PX + SELECT_POPUP_PADDING_PX * 2.0;
    let popup_h = ideal_h.min(SELECT_POPUP_MAX_HEIGHT_PX.min(avail_h.max(min_box_h)));
    let popup_y = if flip_up {
        (anchor.y - SELECT_POPUP_GAP_PX - popup_h).max(SELECT_POPUP_VIEWPORT_MARGIN_PX)
    } else if vh > popup_h + SELECT_POPUP_VIEWPORT_MARGIN_PX {
        below_top.min(vh - popup_h - SELECT_POPUP_VIEWPORT_MARGIN_PX)
    } else {
        below_top.max(0.0)
    };
    (popup_y, popup_h)
}

pub(super) fn scroll_row_into_view(
    scroll_y: f32,
    row_idx: usize,
    inner_h: f32,
    max_scroll_y: f32,
) -> f32 {
    let row_top = row_idx as f32 * SELECT_POPUP_ROW_HEIGHT_PX;
    let row_bottom = row_top + SELECT_POPUP_ROW_HEIGHT_PX;
    let mut next = scroll_y.clamp(0.0, max_scroll_y);
    if row_top < next {
        next = row_top;
    } else if row_bottom > next + inner_h {
        next = row_bottom - inner_h;
    }
    next.clamp(0.0, max_scroll_y)
}
