//! Pointer capture, focus-origin, selection, multi-click, touch, and overlay accessors.

use super::InteractionState;
use crate::view_tree::NodeId;
use crate::view_tree::pointer_events::PointerButton;
use crate::view_tree::select_popup::SelectPopupState;
use crate::view_tree::text_selection_granularity::SelectionGranularity;
use crate::view_tree::touch::TouchTracker;

impl InteractionState {
    #[inline]
    pub(crate) fn selection_owner(&self) -> Option<NodeId> {
        self.pointer_focus.selection_owner
    }

    #[inline]
    pub(crate) fn set_selection_owner(&mut self, id: Option<NodeId>) {
        self.pointer_focus.selection_owner = id;
    }

    #[inline]
    pub(crate) fn take_selection_owner(&mut self) -> Option<NodeId> {
        self.pointer_focus.selection_owner.take()
    }

    #[inline]
    pub(crate) fn tab_anchor_node(&self) -> Option<NodeId> {
        self.pointer_focus.tab_anchor_node
    }

    #[inline]
    pub(crate) fn set_tab_anchor_node(&mut self, id: Option<NodeId>) {
        self.pointer_focus.tab_anchor_node = id;
    }

    #[inline]
    pub(crate) fn set_pending_scroll_into_view(&mut self, id: Option<NodeId>) {
        self.pointer_focus.pending_scroll_into_view = id;
    }

    #[inline]
    pub(crate) fn take_pending_scroll_into_view(&mut self) -> Option<NodeId> {
        self.pointer_focus.pending_scroll_into_view.take()
    }

    #[inline]
    pub(crate) fn pointer_capture(&self) -> Option<NodeId> {
        self.pointer_focus.pointer_capture
    }

    #[inline]
    pub(crate) fn set_pointer_capture(&mut self, id: Option<NodeId>) {
        self.pointer_focus.pointer_capture = id;
    }

    #[inline]
    pub(crate) fn take_pointer_capture(&mut self) -> Option<NodeId> {
        self.pointer_focus.pointer_capture.take()
    }

    #[inline]
    pub(crate) fn pointer_inside_captured(&self) -> bool {
        self.pointer_focus.pointer_inside_captured
    }

    #[inline]
    pub(crate) fn set_pointer_inside_captured(&mut self, inside: bool) {
        self.pointer_focus.pointer_inside_captured = inside;
    }

    #[inline]
    pub(crate) fn clear_pointer_capture_state(&mut self) {
        self.pointer_focus.pointer_capture = None;
        self.pointer_focus.pointer_inside_captured = false;
    }

    #[inline]
    pub(crate) fn effective_pointer_capture(&self) -> Option<NodeId> {
        self.pointer_focus
            .pointer_capture
            .or_else(|| self.pointer_focus.aux_button_capture.map(|(nid, _)| nid))
    }

    #[inline]
    pub(crate) fn aux_button_capture(&self) -> Option<(NodeId, PointerButton)> {
        self.pointer_focus.aux_button_capture
    }

    #[inline]
    pub(crate) fn set_aux_button_capture(&mut self, cap: Option<(NodeId, PointerButton)>) {
        self.pointer_focus.aux_button_capture = cap;
    }

    #[inline]
    pub(crate) fn pointer_lock(&self) -> Option<NodeId> {
        self.pointer_focus.pointer_lock
    }

    #[inline]
    pub(crate) fn set_pointer_lock(&mut self, id: Option<NodeId>) {
        self.pointer_focus.pointer_lock = id;
    }

    #[inline]
    pub(crate) fn take_pointer_lock(&mut self) -> Option<NodeId> {
        self.pointer_focus.pointer_lock.take()
    }

    #[inline]
    pub(crate) fn held_buttons(&self) -> u8 {
        self.pointer_focus.held_buttons
    }

    #[inline]
    pub(crate) fn set_held_button(&mut self, mask: u8, pressed: bool) {
        if pressed {
            self.pointer_focus.held_buttons |= mask;
        } else {
            self.pointer_focus.held_buttons &= !mask;
        }
    }

    #[inline]
    pub(crate) fn selection_granularity(&self) -> SelectionGranularity {
        self.pointer_focus.selection_granularity
    }

    #[inline]
    pub(crate) fn set_selection_granularity(&mut self, gran: SelectionGranularity) {
        self.pointer_focus.selection_granularity = gran;
    }

    #[inline]
    pub(crate) fn record_click(
        &mut self,
        node: Option<NodeId>,
        x: f32,
        y: f32,
        timestamp_ms: Option<u64>,
    ) -> u8 {
        self.pointer_focus
            .multi_click
            .record_click(node, x, y, timestamp_ms)
    }

    #[inline]
    pub(crate) fn last_click_count_for(&self, node: NodeId) -> u8 {
        self.pointer_focus.multi_click.last_count_for(node)
    }

    #[inline]
    pub(crate) fn touch(&self) -> &TouchTracker {
        &self.touch
    }

    #[inline]
    pub(crate) fn touch_mut(&mut self) -> &mut TouchTracker {
        &mut self.touch
    }

    #[inline]
    pub(crate) fn select_popup(&self) -> Option<SelectPopupState> {
        self.overlay.select_popup
    }

    #[inline]
    pub(crate) fn select_popup_mut(&mut self) -> Option<&mut SelectPopupState> {
        self.overlay.select_popup.as_mut()
    }

    #[inline]
    pub(crate) fn set_select_popup(&mut self, popup: Option<SelectPopupState>) {
        self.overlay.select_popup = popup;
    }

    #[inline]
    pub(crate) fn take_select_popup(&mut self) -> Option<SelectPopupState> {
        self.overlay.select_popup.take()
    }

    #[inline]
    pub(crate) fn has_select_popup(&self) -> bool {
        self.overlay.select_popup.is_some()
    }
}
