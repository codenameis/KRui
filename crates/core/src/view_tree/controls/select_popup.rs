//! Top-Layer `<select>` (`SemanticRole::ComboBox`) dropdown popup overlay (`OverlayStack` /
//! `SelectPopupState`), viewport upward-flip & scroll geometry, Top-Layer pointer hit-testing,
//! and keyboard navigation.

mod geometry;
use geometry::{
    compute_select_popup_geometry, resolve_current_select_index, scroll_row_into_view,
    SELECT_POPUP_ROW_HEIGHT_PX,
};
pub(crate) use geometry::{OverlayStack, SelectPopupState};

use crate::view_tree::controls::ControlActivationCallbacks;
use crate::view_tree::focus_transition::FocusTransitionCallbacks;
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::style_bridge::semantic_visibility::refresh_control_validity_if_needed;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_layout::LayoutRect;
mod render;
pub(crate) use render::emit_select_popup_overlay;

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
        if let Some(hid) = inner.interaction.take_hovered_node() {
            crate::view_tree::sync::notify_selector_state_change(inner, hid);
        }
        if let Some(pid) = inner.interaction.take_pressed_node() {
            crate::view_tree::sync::notify_selector_state_change(inner, pid);
        }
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
        if let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&select_id) {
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
    drop(val);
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
    if let Some(hid) = inner.interaction.take_hovered_node() {
        crate::view_tree::sync::notify_selector_state_change(inner, hid);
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
