//! Encapsulated pointer, hover, focus-origin, selection, scrollbar, IME target, touch, and overlay state.

mod hover_focus;

use crate::view_tree::node::FocusOrigin;
use crate::view_tree::pointer_capture::{MultiClickTracker, SelectionGranularity};
use crate::view_tree::pointer_events::PointerButton;
use crate::view_tree::select_popup::OverlayStack;
use crate::view_tree::touch::TouchTracker;
use crate::view_tree::NodeId;

/// Grouped focus origin, text selection ownership, pointer capture, and multi-click state.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PointerFocusState {
    pub(super) focus_origin: FocusOrigin,
    pub(super) selection_owner: Option<NodeId>,
    pub(super) tab_anchor_node: Option<NodeId>,
    pub(super) pointer_capture: Option<NodeId>,
    pub(super) aux_button_capture: Option<(NodeId, PointerButton)>,
    pub(super) pointer_lock: Option<NodeId>,
    pub(super) held_buttons: u8,
    pub(super) pointer_inside_captured: bool,
    pub(super) selection_granularity: SelectionGranularity,
    pub(super) multi_click: MultiClickTracker,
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
    pub(super) pointer_focus: PointerFocusState,
    pub(super) touch: TouchTracker,
    pub(super) overlay: OverlayStack,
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
        if self.ime_target == Some(id) {
            self.ime_target = None;
        }
        self.pointer_focus.release_node(id);
    }

    pub(crate) fn clear_focus_pointer_state(&mut self) {
        self.pointer_focus.reset();
        self.selecting_node = None;
    }

    pub(crate) fn cancel_pointer_interactions(
        &mut self,
    ) -> (Option<NodeId>, Option<NodeId>, Option<NodeId>, bool) {
        let cap = self.pointer_focus.pointer_capture.take();
        let aux = self.pointer_focus.aux_button_capture.take();
        let pressed = self.pressed_node.take();
        let hovered = self.hovered_node.take();
        let selecting = self.selecting_node.take();
        let scrollbar = self.scrollbar_drag.take();
        let changed = cap.is_some()
            || aux.is_some()
            || pressed.is_some()
            || hovered.is_some()
            || selecting.is_some()
            || scrollbar.is_some()
            || self.pointer_focus.pointer_inside_captured;
        self.pointer_focus.held_buttons = 0;
        self.pointer_focus.pointer_inside_captured = false;
        self.pointer_focus.selection_granularity = SelectionGranularity::Char;
        (cap, hovered, pressed, changed)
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
}
