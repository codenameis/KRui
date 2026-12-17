//! Top-Layer `<select>` (`SemanticRole::ComboBox`) dropdown popup overlay (`OverlayStack` /
//! `SelectPopupState`), viewport upward-flip & scroll geometry, Top-Layer pointer hit-testing,
//! and keyboard navigation.

mod geometry;
use geometry::{
    compute_select_popup_geometry, resolve_current_select_index, scroll_row_into_view,
    SelectPopupGeometry, SELECT_POPUP_PADDING_PX, SELECT_POPUP_ROW_HEIGHT_PX,
};
pub(crate) use geometry::{OverlayStack, SelectPopupScrollbar, SelectPopupState};

use crate::scene::{DrawPrimitive, PaintScene};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::controls::ControlActivationCallbacks;
use crate::view_tree::focus_pointer::FocusTransitionCallbacks;
use crate::view_tree::form_submit::refresh_control_validity_if_needed;
use crate::view_tree::node::sync_node_text_context;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{
    Affine2, Color, ScrollbarWidth, UA_AUTO_ACCENT_COLOR, UA_POPUP_BG_COLOR, UA_POPUP_BORDER_COLOR,
    UA_PRIMARY_TEXT_COLOR, UA_SECONDARY_TEXT_COLOR,
};

const SELECT_POPUP_TEXT_INSET_X_PX: f32 = 10.0;
const SELECT_POPUP_ACTIVE_ROW_OPACITY: f32 = 0.22;
const SELECT_POPUP_SELECTED_ROW_OPACITY: f32 = 0.11;
const SELECT_POPUP_ROW_RADIUS_PX: f32 = 4.0;
const SELECT_POPUP_BORDER_WIDTH_PX: f32 = 1.0;
const SELECT_POPUP_CORNER_RADIUS_PX: f32 = 6.0;

pub(crate) fn open_select_popup(inner: &mut ViewTreeInner, select_id: NodeId) -> bool {
    let Some(geom) = compute_select_popup_geometry(inner, select_id) else {
        return false;
    };
    let cur_idx = resolve_current_select_index(inner, select_id);
    let scroll_y = scroll_row_into_view(0.0, cur_idx, geom.inner_clip.height, geom.max_scroll_y);
    inner.interaction.set_select_popup(Some(SelectPopupState {
        select_id,
        highlighted_index: cur_idx,
        scroll_y,
        pointer_hovered: false,
    }));
    inner.mark_dirty();
    true
}

pub(crate) fn close_select_popup(inner: &mut ViewTreeInner) -> bool {
    if inner.interaction.take_select_popup().is_some() {
        inner.mark_dirty();
        true
    } else {
        false
    }
}

pub(crate) fn toggle_select_popup_on_click(inner: &mut ViewTreeInner, select_id: NodeId) -> bool {
    if inner
        .interaction
        .select_popup()
        .is_some_and(|p| p.select_id == select_id)
    {
        close_select_popup(inner)
    } else {
        open_select_popup(inner, select_id)
    }
}

pub(crate) fn commit_select_option_index(
    inner: &mut ViewTreeInner,
    select_id: NodeId,
    option_idx: usize,
) -> Option<ControlActivationCallbacks> {
    let (val, changed, input_cb, change_cb) = {
        let is_disabled = inner.node(select_id).is_none_or(|n| n.is_disabled());
        if is_disabled {
            return None;
        }
        let val = inner
            .control(select_id)
            .and_then(|c| c.select_options.get(option_idx))
            .map(|(v, _, _)| v.clone())?;
        inner.ensure_control(select_id).selected_option_idx = Some(option_idx);
        let prev_val = inner.node(select_id).map(|n| n.text.clone())?;
        let changed = prev_val != val;
        if let Some(node) = inner.node_mut(select_id) {
            node.text = val.clone();
            node.set_text_dirty(true);
        }
        if let Some(ed) = inner.dom.text_edit_mut(select_id) {
            ed.committed_value_on_focus = val.clone();
        }
        let (icb, ccb) = if changed {
            inner
                .listeners(select_id)
                .map(|l| {
                    (
                        l.on_input.clone().map(|cb| (cb, val.clone())),
                        l.on_change.clone().map(|cb| (cb, val.clone())),
                    )
                })
                .unwrap_or((None, None))
        } else {
            (None, None)
        };
        (val, changed, icb, ccb)
    };
    let _ = val;
    close_select_popup(inner);
    if changed {
        refresh_control_validity_if_needed(inner, select_id);
        sync_node_text_context(inner, select_id);
    }
    inner.mark_dirty();
    Some(ControlActivationCallbacks {
        focus_cbs: FocusTransitionCallbacks::default(),
        checked_cbs: Vec::new(),
        input_cb,
        change_cb,
    })
}

pub(crate) fn activate_select_keyboard(
    inner: &mut ViewTreeInner,
    select_id: NodeId,
) -> Option<ControlActivationCallbacks> {
    if let Some(highlighted) = inner
        .interaction
        .select_popup()
        .filter(|p| p.select_id == select_id)
        .map(|p| p.highlighted_index)
    {
        commit_select_option_index(inner, select_id, highlighted)
    } else if open_select_popup(inner, select_id) {
        Some(ControlActivationCallbacks::default())
    } else {
        None
    }
}

pub(crate) fn step_open_select_popup(
    inner: &mut ViewTreeInner,
    select_id: NodeId,
    dir: i32,
    to_bound: Option<bool>,
) -> bool {
    let Some(geom) = compute_select_popup_geometry(inner, select_id) else {
        return false;
    };
    let len = inner
        .control(select_id)
        .map(|c| c.select_options.len())
        .unwrap_or(0);
    if len == 0 {
        return false;
    }
    let Some(popup) = inner
        .interaction
        .select_popup_mut()
        .filter(|p| p.select_id == select_id)
    else {
        return false;
    };
    let cur = popup.highlighted_index.min(len - 1);
    let next = match to_bound {
        Some(false) => 0,
        Some(true) => len - 1,
        None => {
            let delta: isize = if dir > 0 { 1 } else { -1 };
            (cur as isize + delta).clamp(0, (len - 1) as isize) as usize
        }
    };
    popup.highlighted_index = next;
    popup.scroll_y = scroll_row_into_view(
        popup.scroll_y,
        next,
        geom.inner_clip.height,
        geom.max_scroll_y,
    );
    inner.mark_dirty();
    true
}

pub(crate) fn try_handle_select_popup_pointer_move(
    inner: &mut ViewTreeInner,
    x: f32,
    y: f32,
) -> Option<bool> {
    let select_id = inner.interaction.select_popup()?.select_id;
    let Some(geom) = compute_select_popup_geometry(inner, select_id) else {
        close_select_popup(inner);
        return None;
    };
    if !geom.popup_rect.contains(x, y) {
        if let Some(popup) = inner.interaction.select_popup_mut() {
            if popup.pointer_hovered {
                popup.pointer_hovered = false;
                inner.mark_dirty();
            }
        }
        return None;
    }
    let opt_len = inner
        .control(select_id)
        .map(|c| c.select_options.len())
        .unwrap_or(0);
    let mut changed = false;
    if inner.interaction.take_hovered_node().is_some() {
        changed = true;
    }
    if let Some(popup) = inner.interaction.select_popup_mut() {
        let rel_y = (y - geom.inner_clip.y + popup.scroll_y).max(0.0);
        let row =
            ((rel_y / SELECT_POPUP_ROW_HEIGHT_PX).floor() as usize).min(opt_len.saturating_sub(1));
        if popup.highlighted_index != row || !popup.pointer_hovered {
            popup.highlighted_index = row;
            popup.pointer_hovered = true;
            changed = true;
        }
    }
    if changed {
        inner.mark_dirty();
    }
    Some(changed)
}

pub(crate) fn try_handle_select_popup_scroll(
    inner: &mut ViewTreeInner,
    x: f32,
    y: f32,
    delta_y: f32,
) -> Option<bool> {
    let select_id = inner.interaction.select_popup()?.select_id;
    let geom = compute_select_popup_geometry(inner, select_id)?;
    if !geom.popup_rect.contains(x, y) {
        return None;
    }
    let popup = inner.interaction.select_popup_mut()?;
    let next = (popup.scroll_y - delta_y).clamp(0.0, geom.max_scroll_y);
    if (popup.scroll_y - next).abs() > 0.01 {
        popup.scroll_y = next;
        inner.mark_dirty();
        Some(true)
    } else {
        Some(false)
    }
}

pub(crate) fn hit_select_popup_row(
    inner: &ViewTreeInner,
    x: f32,
    y: f32,
) -> Option<(NodeId, Option<usize>)> {
    let popup = inner.interaction.select_popup()?;
    let geom = compute_select_popup_geometry(inner, popup.select_id)?;
    if !geom.popup_rect.contains(x, y) {
        return None;
    }
    let opt_len = inner
        .control(popup.select_id)
        .map(|c| c.select_options.len())
        .unwrap_or(0);
    if opt_len == 0 || !geom.inner_clip.contains(x, y) {
        return Some((popup.select_id, None));
    }
    let rel_y = (y - geom.inner_clip.y + popup.scroll_y).max(0.0);
    let row = (rel_y / SELECT_POPUP_ROW_HEIGHT_PX).floor() as usize;
    Some((popup.select_id, (row < opt_len).then_some(row)))
}

impl ViewTree {
    /// Returns `true` if `id`'s Top-Layer `<select>` dropdown popup is currently open.
    pub fn is_select_popup_open(&self, id: NodeId) -> bool {
        self.inner
            .borrow()
            .interaction
            .select_popup()
            .is_some_and(|p| p.select_id == id)
    }

    /// Returns the `NodeId` of the `<select>` whose Top-Layer popup is currently open, if any.
    pub fn active_select_popup(&self) -> Option<NodeId> {
        self.inner
            .borrow()
            .interaction
            .select_popup()
            .map(|p| p.select_id)
    }

    /// Returns the screen-space `LayoutRect` of the currently open `<select>` popup, if any.
    pub fn active_select_popup_rect(&self) -> Option<LayoutRect> {
        let inner = self.inner.borrow();
        let select_id = inner.interaction.select_popup()?.select_id;
        compute_select_popup_geometry(&inner, select_id).map(|g| g.popup_rect)
    }
}

/// Emits the active Top-Layer `<select>` dropdown popup above all DOM containers (`clip: None`),
/// returning scrollbar geometry so `paint_scene` can emit the scrollbar thumb.
pub(crate) fn emit_select_popup_overlay(
    inner: &mut ViewTreeInner,
    scene: &mut PaintScene,
) -> Option<SelectPopupScrollbar> {
    let popup = inner.interaction.select_popup()?;
    let Some(geom) = compute_select_popup_geometry(inner, popup.select_id) else {
        inner.interaction.set_select_popup(None);
        return None;
    };
    let scroll_y = popup.scroll_y.clamp(0.0, geom.max_scroll_y);
    if let Some(p) = inner.interaction.select_popup_mut() {
        p.scroll_y = scroll_y;
    }
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: geom.popup_rect,
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: UA_POPUP_BG_COLOR,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: UA_POPUP_BORDER_COLOR,
        border_width: SELECT_POPUP_BORDER_WIDTH_PX,
        border_radius: SELECT_POPUP_CORNER_RADIUS_PX,
        corner_radii: [SELECT_POPUP_CORNER_RADIUS_PX; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
    emit_select_popup_rows(inner, &popup, geom, scroll_y, scene);
    let (scrollbar_width, scrollbar_color) =
        inner
            .node(popup.select_id)
            .map_or((ScrollbarWidth::Auto, None), |n| {
                (
                    n.style.layout.scrollbar_width,
                    n.style.paint.scrollbar_color,
                )
            });
    Some(SelectPopupScrollbar {
        popup_rect: geom.popup_rect,
        scroll_y,
        max_scroll_y: geom.max_scroll_y,
        scrollbar_width,
        scrollbar_color,
    })
}

fn push_popup_row_box(
    scene: &mut PaintScene,
    rect: LayoutRect,
    clip: ClipState,
    color: Color,
    opacity: f32,
    border_radius: f32,
) {
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect,
        clip: clip.rect,
        clip_radius: clip.max_radius(),
        clip_radii: clip.radii,
        transform: Affine2::IDENTITY,
        opacity,
        background_color: color,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius,
        corner_radii: [border_radius; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
}

fn emit_select_popup_rows(
    inner: &mut ViewTreeInner,
    popup: &SelectPopupState,
    geom: SelectPopupGeometry,
    scroll_y: f32,
    scene: &mut PaintScene,
) {
    let Some(text_style) = inner.node(popup.select_id).map(|n| n.style.text) else {
        return;
    };
    let selected_idx = resolve_current_select_index(inner, popup.select_id);
    let options = inner
        .control(popup.select_id)
        .map(|c| c.select_options.clone())
        .unwrap_or_default();
    for (idx, (val, label, _)) in options.iter().enumerate() {
        let row_y = geom.inner_clip.y + idx as f32 * SELECT_POPUP_ROW_HEIGHT_PX - scroll_y;
        if row_y + SELECT_POPUP_ROW_HEIGHT_PX <= geom.inner_clip.y
            || row_y >= geom.inner_clip.y + geom.inner_clip.height
        {
            continue;
        }
        let disp = if label.is_empty() { val } else { label };
        emit_single_select_popup_row(
            inner,
            geom,
            PopupRowItem {
                y: row_y,
                label: disp,
                highlighted: idx == popup.highlighted_index,
                selected: idx == selected_idx,
            },
            &text_style,
            scene,
        );
    }
}

struct PopupRowItem<'a> {
    y: f32,
    label: &'a str,
    highlighted: bool,
    selected: bool,
}

fn emit_single_select_popup_row(
    inner: &mut ViewTreeInner,
    geom: SelectPopupGeometry,
    row: PopupRowItem<'_>,
    text_style: &krui_style::TextStyle,
    scene: &mut PaintScene,
) {
    let PopupRowItem {
        y: row_y,
        label: disp,
        highlighted: is_hi,
        selected: is_sel,
    } = row;
    if is_hi || is_sel {
        let row_alpha = if is_hi {
            SELECT_POPUP_ACTIVE_ROW_OPACITY
        } else {
            SELECT_POPUP_SELECTED_ROW_OPACITY
        };
        push_popup_row_box(
            scene,
            LayoutRect {
                x: geom.popup_rect.x + SELECT_POPUP_PADDING_PX,
                y: row_y,
                width: (geom.popup_rect.width - SELECT_POPUP_PADDING_PX * 2.0).max(1.0),
                height: SELECT_POPUP_ROW_HEIGHT_PX,
            },
            ClipState::from_opt(Some(geom.inner_clip), 0.0, [0.0; 4]),
            UA_AUTO_ACCENT_COLOR,
            row_alpha,
            SELECT_POPUP_ROW_RADIUS_PX,
        );
    }
    if disp.is_empty() {
        return;
    }
    let text_color = if is_hi || is_sel {
        UA_PRIMARY_TEXT_COLOR
    } else {
        UA_SECONDARY_TEXT_COLOR
    };
    let mut row_text_style = *text_style;
    row_text_style.text_align = krui_style::TextAlign::Left;
    let shaped = inner.text_engine.shape_styled_text(
        disp,
        &row_text_style,
        None,
        inner.style.scale_factor(),
    );
    let text_y = row_y + ((SELECT_POPUP_ROW_HEIGHT_PX - shaped.measured_height) * 0.5).max(2.0);
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: geom.popup_rect.x + SELECT_POPUP_TEXT_INSET_X_PX,
        origin_y: text_y,
        clip: Some(geom.inner_clip),
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: text_color,
        glyphs: shaped.glyphs,
    });
}
