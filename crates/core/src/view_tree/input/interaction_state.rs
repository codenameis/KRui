//! Encapsulated pointer, hover, focus-origin, selection, scrollbar, IME target, touch, and overlay state.

use crate::view_tree::node::FocusOrigin;
use crate::view_tree::pointer_capture::{MultiClickTracker, SelectionGranularity};
use crate::view_tree::pointer_events::PointerButton;
use crate::view_tree::select_popup::{OverlayStack, SelectPopupState};
use crate::view_tree::touch::TouchTracker;
use crate::view_tree::NodeId;

/// Grouped focus origin, text selection ownership, pointer capture, and multi-click state.
#[derive(Clone, Copy, Debug, Default)]
struct PointerFocusState {
    focus_origin: FocusOrigin,
    selection_owner: Option<NodeId>,
    tab_anchor_node: Option<NodeId>,
    pointer_capture: Option<NodeId>,
    aux_button_capture: Option<(NodeId, PointerButton)>,
    pointer_lock: Option<NodeId>,
    held_buttons: u8,
    pointer_inside_captured: bool,
    selection_granularity: SelectionGranularity,
    multi_click: MultiClickTracker,
}

impl PointerFocusState {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn release_node(&mut self, id: NodeId) {
        if self.selection_owner == Some(id) {
            self.selection_owner = None;
        }
        if self.tab_anchor_node == Some(id) {
            self.tab_anchor_node = None;
        }
        if self.pointer_capture == Some(id) {
            self.pointer_capture = None;
            self.pointer_inside_captured = false;
            self.selection_granularity = SelectionGranularity::Char;
        }
        if self.aux_button_capture.is_some_and(|(nid, _)| nid == id) {
            self.aux_button_capture = None;
        }
        if self.pointer_lock == Some(id) {
            self.pointer_lock = None;
        }
        if self.multi_click.last_node() == Some(id) {
            self.multi_click.reset();
        }
    }
}

/// Consolidated pointer, hover, selection, IME target, touch, and Top-Layer overlay state.
pub(crate) struct InteractionState {
    hovered_node: Option<NodeId>,
    pressed_node: Option<NodeId>,
    selecting_node: Option<NodeId>,
    scrollbar_drag: Option<(NodeId, f32)>,
    last_pointer_pos: Option<(f32, f32)>,
    ime_target: Option<NodeId>,
    caret_visible: bool,
    pointer_focus: PointerFocusState,
    touch: TouchTracker,
    overlay: OverlayStack,
}

impl Default for InteractionState {
    fn default() -> Self {
        Self {
            hovered_node: None,
            pressed_node: None,
            selecting_node: None,
            scrollbar_drag: None,
            last_pointer_pos: None,
            ime_target: None,
            caret_visible: true,
            pointer_focus: PointerFocusState::default(),
            touch: TouchTracker::default(),
            overlay: OverlayStack::default(),
        }
    }
}

impl InteractionState {
    pub(crate) fn reset_for_tree_replace(&mut self) {
        self.touch.reset();
        self.overlay.select_popup = None;
        self.hovered_node = None;
        self.pressed_node = None;
        self.selecting_node = None;
        self.scrollbar_drag = None;
        self.ime_target = None;
        self.pointer_focus.reset();
    }

    pub(crate) fn release_unmounted_node(&mut self, id: NodeId) {
        if self.hovered_node == Some(id) {
            self.hovered_node = None;
        }
        if self.pressed_node == Some(id) {
            self.pressed_node = None;
        }
        if self.selecting_node == Some(id) {
            self.selecting_node = None;
        }
        if self.ime_target == Some(id) {
            self.ime_target = None;
        }
        if self.scrollbar_drag.is_some_and(|(sid, _)| sid == id) {
            self.scrollbar_drag = None;
        }
        self.pointer_focus.release_node(id);
        if self
            .overlay
            .select_popup
            .as_ref()
            .is_some_and(|p| p.select_id == id)
        {
            self.overlay.select_popup = None;
        }
    }

    pub(crate) fn release_disabled_node(&mut self, id: NodeId) {
        if self.hovered_node == Some(id) {
            self.hovered_node = None;
        }
        if self.pressed_node == Some(id) {
            self.pressed_node = None;
        }
        if self.selecting_node == Some(id) {
            self.selecting_node = None;
        }
        self.pointer_focus.release_node(id);
    }

    pub(crate) fn clear_focus_pointer_state(&mut self) {
        self.pointer_focus.reset();
        self.selecting_node = None;
    }

    pub(crate) fn cancel_pointer_interactions(&mut self) -> bool {
        let changed = self.pointer_focus.pointer_capture.take().is_some()
            || self.pointer_focus.aux_button_capture.take().is_some()
            || self.pressed_node.take().is_some()
            || self.hovered_node.take().is_some()
            || self.selecting_node.take().is_some()
            || self.scrollbar_drag.take().is_some()
            || self.pointer_focus.pointer_inside_captured;
        self.pointer_focus.held_buttons = 0;
        self.pointer_focus.pointer_inside_captured = false;
        self.pointer_focus.selection_granularity = SelectionGranularity::Char;
        changed
    }

    pub(crate) fn clear_on_window_blur(&mut self) -> (Option<NodeId>, bool) {
        let old_press = self.pressed_node.take();
        let mut changed = self.pointer_focus.pointer_capture.take().is_some()
            || self.pointer_focus.aux_button_capture.take().is_some()
            || self.pointer_focus.pointer_lock.take().is_some()
            || self.pointer_focus.pointer_inside_captured
            || old_press.is_some()
            || self.selecting_node.take().is_some()
            || self.scrollbar_drag.take().is_some();
        self.pointer_focus.held_buttons = 0;
        self.pointer_focus.pointer_inside_captured = false;
        self.pointer_focus.selection_granularity = SelectionGranularity::Char;
        self.last_pointer_pos = None;
        if self.caret_visible {
            self.caret_visible = false;
            changed = true;
        }
        (old_press, changed)
    }

    pub(crate) fn clear_on_touch_scroll(&mut self) -> Option<NodeId> {
        let pid = self.pressed_node.take();
        self.selecting_node = None;
        self.scrollbar_drag = None;
        self.pointer_focus.pointer_capture = None;
        self.pointer_focus.pointer_inside_captured = false;
        pid
    }

    #[inline]
    pub(crate) fn hovered_node(&self) -> Option<NodeId> {
        self.hovered_node
    }

    #[inline]
    pub(crate) fn set_hovered_node(&mut self, node: Option<NodeId>) {
        self.hovered_node = node;
    }

    #[inline]
    pub(crate) fn take_hovered_node(&mut self) -> Option<NodeId> {
        self.hovered_node.take()
    }

    #[inline]
    pub(crate) fn pressed_node(&self) -> Option<NodeId> {
        self.pressed_node
    }

    #[inline]
    pub(crate) fn set_pressed_node(&mut self, node: Option<NodeId>) {
        self.pressed_node = node;
    }

    #[inline]
    pub(crate) fn take_pressed_node(&mut self) -> Option<NodeId> {
        self.pressed_node.take()
    }

    #[inline]
    pub(crate) fn selecting_node(&self) -> Option<NodeId> {
        self.selecting_node
    }

    #[inline]
    pub(crate) fn set_selecting_node(&mut self, node: Option<NodeId>) {
        self.selecting_node = node;
    }

    #[inline]
    pub(crate) fn take_selecting_node(&mut self) -> Option<NodeId> {
        self.selecting_node.take()
    }

    #[inline]
    pub(crate) fn scrollbar_drag(&self) -> Option<(NodeId, f32)> {
        self.scrollbar_drag
    }

    #[inline]
    pub(crate) fn set_scrollbar_drag(&mut self, drag: Option<(NodeId, f32)>) {
        self.scrollbar_drag = drag;
    }

    #[inline]
    pub(crate) fn take_scrollbar_drag(&mut self) -> Option<(NodeId, f32)> {
        self.scrollbar_drag.take()
    }

    #[inline]
    pub(crate) fn last_pointer_pos(&self) -> Option<(f32, f32)> {
        self.last_pointer_pos
    }

    #[inline]
    pub(crate) fn set_last_pointer_pos(&mut self, pos: Option<(f32, f32)>) {
        self.last_pointer_pos = pos;
    }

    #[inline]
    pub(crate) fn ime_target(&self) -> Option<NodeId> {
        self.ime_target
    }

    #[inline]
    pub(crate) fn set_ime_target(&mut self, target: Option<NodeId>) {
        self.ime_target = target;
    }

    #[inline]
    pub(crate) fn take_ime_target(&mut self) -> Option<NodeId> {
        self.ime_target.take()
    }

    #[inline]
    pub(crate) fn caret_visible(&self) -> bool {
        self.caret_visible
    }

    #[inline]
    pub(crate) fn set_caret_visible(&mut self, visible: bool) -> bool {
        if self.caret_visible != visible {
            self.caret_visible = visible;
            true
        } else {
            false
        }
    }

    #[inline]
    pub(crate) fn focus_origin(&self) -> FocusOrigin {
        self.pointer_focus.focus_origin
    }

    #[inline]
    pub(crate) fn set_focus_origin(&mut self, origin: FocusOrigin) {
        self.pointer_focus.focus_origin = origin;
    }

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
