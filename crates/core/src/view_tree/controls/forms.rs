//! Public `ViewTree` form & control APIs (`<label>`, `checkbox`, `radio`, `range`, `:checked`, `:invalid`).

mod attrs;
use crate::view_tree::controls::{
    CHECKABLE_DEFAULT_SIZE_PX, SLIDER_DEFAULT_HEIGHT_PX, SLIDER_DEFAULT_MIN_WIDTH_PX,
    format_range_value, parse_and_clamp_range_value, select_radio_in_group,
};
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::{
    A11yId, ClickTarget, InputKind, InputTarget, NodeId, PointerEvent, PointerTarget, ViewTree,
    ViewTreeInner,
};
use krui_a11y::SemanticRole;
use krui_signals::Effect;
use krui_style::{Dimension, Edges};
use std::rc::Rc;

pub(crate) fn clear_ime_on_input_switch(inner: &mut ViewTreeInner, node_id: NodeId) {
    if let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&node_id) {
        ed.ime_state.preedit.clear();
        ed.ime_state.preedit_cursor = None;
        ed.ime_state.pending_blur_commit = None;
    }
    if inner.interaction.ime_target() == Some(node_id) {
        inner.interaction.set_ime_target(None);
    }
}

pub(crate) fn apply_input_kind_transition(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    kind: InputKind,
) {
    inner.ensure_control(node_id).input_kind = kind;
    let is_pwd = kind == InputKind::Password;
    clear_ime_on_input_switch(inner, node_id);
    if is_pwd && let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&node_id) {
        ed.ime_state.enabled = false;
    }
    if let Some(node) = inner.node_mut(node_id) {
        node.set_secret(is_pwd);
        node.role = if is_pwd {
            SemanticRole::PasswordInput
        } else {
            SemanticRole::TextInput
        };
        node.set_text_dirty(true);
    }
    sync_node_text_context(inner, node_id);
    inner.mark_node_structure_dirty(node_id);
}

pub(crate) fn sync_checkbox_checked_text(
    node: &mut crate::view_tree::ElementNode,
    checked: bool,
) -> bool {
    if node.role != SemanticRole::Checkbox {
        return false;
    }
    if !(node.text.is_empty() || node.text == "true" || node.text == "false") {
        return false;
    }
    let next = if checked { "true" } else { "false" };
    if node.text == next {
        return false;
    }
    node.text = next.to_string();
    node.set_text_dirty(true);
    true
}

pub(crate) fn record_initial_checked(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    role: SemanticRole,
    checked: bool,
) {
    if role == SemanticRole::RadioButton {
        let peers = crate::view_tree::style_bridge::semantic_visibility::collect_radio_group_peers(
            inner, node_id, false,
        );
        let has_true = peers
            .iter()
            .any(|&p| inner.control(p).and_then(|c| c.initial_checked) == Some(true));
        if has_true {
            let c = inner.ensure_control(node_id);
            c.initial_checked.get_or_insert(false);
            return;
        }
        let prev = inner.control(node_id).and_then(|c| c.initial_checked);
        if checked && prev.is_none() {
            inner.ensure_control(node_id).initial_checked = Some(true);
            for pid in peers.into_iter().filter(|&p| p != node_id) {
                let c = inner.ensure_control(pid);
                c.initial_checked.get_or_insert(false);
            }
            return;
        }
    }
    let c = inner.ensure_control(node_id);
    c.initial_checked.get_or_insert(checked);
}

pub(crate) fn apply_checkable_default_layout(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    role: SemanticRole,
    fallback_pad_px: f32,
) {
    let maybe_layout = inner.node_mut(node_id).and_then(|node| {
        node.role = role;
        let need_w = node.style.layout.width == Dimension::Auto;
        let need_h = node.style.layout.height == Dimension::Auto;
        let need_pad = !node.style.paint.flags.appearance_none()
            && !node.style.layout.explicit_flags.padding_explicit();
        if need_w || need_h || need_pad {
            let st = std::rc::Rc::make_mut(&mut node.style);
            if need_w {
                st.layout.width = Dimension::Px(CHECKABLE_DEFAULT_SIZE_PX);
            }
            if need_h {
                st.layout.height = Dimension::Px(CHECKABLE_DEFAULT_SIZE_PX);
            }
            if need_pad {
                st.layout.padding = Edges::all(fallback_pad_px);
            }
        }
        node.taffy_node.map(|tn| (tn, node.style.layout))
    });
    if let Some((tn, lay)) = maybe_layout {
        crate::view_tree::semantics::set_effective_taffy_layout(inner, node_id, tn, lay);
        sync_node_text_context(inner, node_id);
        inner.mark_dirty();
    }
}

pub(crate) fn apply_slider_default_layout(inner: &mut ViewTreeInner, node_id: NodeId) {
    let maybe_layout = inner.node_mut(node_id).and_then(|node| {
        node.role = SemanticRole::Slider;
        let need_mw = node.style.layout.width == Dimension::Auto
            && node.style.layout.min_width == Dimension::Auto;
        let need_mh = node.style.layout.height == Dimension::Auto
            && node.style.layout.min_height == Dimension::Auto;
        if need_mw || need_mh {
            let st = std::rc::Rc::make_mut(&mut node.style);
            if need_mw {
                st.layout.min_width = Dimension::Px(SLIDER_DEFAULT_MIN_WIDTH_PX);
            }
            if need_mh {
                st.layout.min_height = Dimension::Px(SLIDER_DEFAULT_HEIGHT_PX);
            }
        }
        node.taffy_node.map(|tn| (tn, node.style.layout))
    });
    if let Some((tn, lay)) = maybe_layout {
        crate::view_tree::semantics::set_effective_taffy_layout(inner, node_id, tn, lay);
        sync_node_text_context(inner, node_id);
        inner.mark_dirty();
    }
}

impl ViewTree {
    /// Attaches a focus-gained callback (`onfocus`) to `node_id`.
    pub fn set_on_focus(&mut self, node_id: NodeId, callback: impl ClickTarget) {
        let cb = callback.into_click_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_focus = Some(cb);
        }
    }

    /// Attaches a focus-lost callback (`onblur`) to `node_id`.
    pub fn set_on_blur(&mut self, node_id: NodeId, callback: impl ClickTarget) {
        let cb = callback.into_click_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_blur = Some(cb);
        }
    }

    /// Attaches a pointer-down callback (`onpointerdown`, `PointerHandler` or zero-arg closure) to `node_id`.
    pub fn set_on_pointer_down(&mut self, node_id: NodeId, callback: impl PointerTarget) {
        let cb = callback.into_pointer_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_pointer_down = Some(cb);
        }
    }

    /// Attaches a coordinate-receiving pointer-down callback (`Fn(f32, f32)`) to `node_id`.
    pub fn set_on_pointer_down_xy(
        &mut self,
        node_id: NodeId,
        callback: impl Fn(f32, f32) + 'static,
    ) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_pointer_down =
                Some(Rc::new(move |ev: PointerEvent| callback(ev.x, ev.y)));
        }
    }

    /// Attaches a pointer-up callback (`onpointerup`, `PointerHandler` or zero-arg closure) to `node_id`.
    pub fn set_on_pointer_up(&mut self, node_id: NodeId, callback: impl PointerTarget) {
        let cb = callback.into_pointer_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_pointer_up = Some(cb);
        }
    }

    /// Attaches a coordinate-receiving pointer-up callback (`Fn(f32, f32)`) to `node_id`.
    pub fn set_on_pointer_up_xy(&mut self, node_id: NodeId, callback: impl Fn(f32, f32) + 'static) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_pointer_up =
                Some(Rc::new(move |ev: PointerEvent| callback(ev.x, ev.y)));
        }
    }

    /// Attaches a pointer-move callback (`onpointermove`, `PointerHandler` or zero-arg closure) to `node_id`.
    pub fn set_on_pointer_move(&mut self, node_id: NodeId, callback: impl PointerTarget) {
        let cb = callback.into_pointer_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_pointer_move = Some(cb);
        }
    }

    /// Attaches a coordinate-receiving pointer-move callback (`Fn(f32, f32)`) to `node_id`.
    pub fn set_on_pointer_move_xy(
        &mut self,
        node_id: NodeId,
        callback: impl Fn(f32, f32) + 'static,
    ) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_pointer_move =
                Some(Rc::new(move |ev: PointerEvent| callback(ev.x, ev.y)));
        }
    }

    /// Sets the `for="..."` target element ID on a `<label>` node.
    pub fn set_label_for(&mut self, node_id: NodeId, target_id: &str) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_control(node_id).label_for = Some(target_id.trim().to_string());
        }
    }

    /// Sets the `name="..."` control group/form name on `node_id`.
    pub fn set_control_name(&mut self, node_id: NodeId, name: &str) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_control(node_id).control_name = Some(name.trim().to_string());
        }
    }

    /// Configures `node_id` as an `<input type="checkbox">` (`SemanticRole::Checkbox`).
    pub fn set_checkbox_role(&mut self, node_id: NodeId) {
        self.configure_checkable_control(node_id, SemanticRole::Checkbox, 3.0);
    }

    /// Configures `node_id` as an `<input type="radio">` (`SemanticRole::RadioButton`).
    pub fn set_radio_role(&mut self, node_id: NodeId) {
        self.configure_checkable_control(node_id, SemanticRole::RadioButton, 4.0);
    }

    fn prepare_non_text_control(inner: &mut ViewTreeInner, node_id: NodeId) -> bool {
        if inner.node(node_id).is_none() {
            return false;
        }
        clear_ime_on_input_switch(inner, node_id);
        if let Some(node) = inner.node_mut(node_id) {
            node.set_secret(false);
        }
        inner
            .a11y_engine
            .register_focusable(A11yId::from(node_id).0);
        inner.dom.sparse_mut().text_edits.remove(&node_id);
        true
    }

    fn configure_checkable_control(
        &mut self,
        node_id: NodeId,
        role: SemanticRole,
        fallback_pad_px: f32,
    ) {
        let mut inner = self.inner.borrow_mut();
        if !Self::prepare_non_text_control(&mut inner, node_id) {
            return;
        }
        let ty = match role {
            SemanticRole::RadioButton => "radio",
            _ => "checkbox",
        };
        if crate::view_tree::node::upsert_raw_node_attr(
            &mut inner,
            node_id,
            "type",
            Some(ty.to_string()),
        ) {
            crate::view_tree::sync::sync_node_attrs_to_stylo(&mut inner, node_id);
            inner.mark_restyle_pending();
        }
        apply_checkable_default_layout(&mut inner, node_id, role, fallback_pad_px);
    }

    /// Configures `node_id` as an `<input type="range">` (`SemanticRole::Slider`) with `(min, max, step)`.
    pub fn set_range_bounds(&mut self, node_id: NodeId, min: f32, max: f32, step: f32) {
        let mut inner = self.inner.borrow_mut();
        if !Self::prepare_non_text_control(&mut inner, node_id) {
            return;
        }
        let bounds = crate::view_tree::controls::sanitize_range_bounds((min, max, step));
        if let Some(node) = inner.node_mut(node_id) {
            node.text = format_range_value(parse_and_clamp_range_value(&node.text, bounds));
        }
        if inner.node(node_id).is_some() {
            inner.ensure_control(node_id).range_bounds = bounds;
        }
        if crate::view_tree::node::upsert_raw_node_attr(
            &mut inner,
            node_id,
            "type",
            Some("range".to_string()),
        ) {
            crate::view_tree::sync::sync_node_attrs_to_stylo(&mut inner, node_id);
            inner.mark_restyle_pending();
        }
        apply_slider_default_layout(&mut inner, node_id);
    }

    /// Returns the numeric value of an `<input type="range">` node, or `None` if `node_id` is stale.
    pub fn node_range_value(&self, node_id: NodeId) -> Option<f32> {
        let inner = self.inner.borrow();
        let node = inner.node(node_id)?;
        let bounds = inner
            .control(node_id)
            .map(|c| c.range_bounds)
            .unwrap_or((0.0, 100.0, 1.0));
        Some(parse_and_clamp_range_value(&node.text, bounds))
    }

    /// Sets the `checked` state of `node_id` (enforcing radio-group single selection if `node_id` is a `RadioButton`).
    pub fn set_checked(&mut self, node_id: NodeId, checked: bool) {
        let mut inner = self.inner.borrow_mut();
        let Some(role) = inner.node(node_id).map(|n| n.role) else {
            return;
        };
        record_initial_checked(&mut inner, node_id, role, checked);
        if role == SemanticRole::RadioButton && checked {
            drop(select_radio_in_group(&mut inner, node_id));
        } else {
            let mut changed = false;
            let mut text_changed = false;
            if let Some(node) = inner.node_mut(node_id) {
                if node.is_checked() != checked {
                    node.set_checked(checked);
                    changed = true;
                }
                text_changed = sync_checkbox_checked_text(node, checked);
            }
            if changed {
                crate::view_tree::style_bridge::semantic_visibility::refresh_control_validity_if_needed(
                    &mut inner, node_id,
                );
                inner.mark_node_structure_dirty(node_id);
                crate::view_tree::sync::notify_selector_state_change(&mut inner, node_id);
            } else if text_changed {
                inner.mark_node_structure_dirty(node_id);
            }
        }
    }

    /// Returns `true` if `node_id` is currently `:checked`.
    pub fn is_checked(&self, node_id: NodeId) -> bool {
        self.inner
            .borrow()
            .node(node_id)
            .is_some_and(|n| n.is_checked())
    }

    /// Binds a reactive `checked` predicate to `node_id`.
    pub fn bind_checked(&mut self, node_id: NodeId, pred: impl Fn() -> bool + 'static) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let checked = pred();
            if let Some(inner_rc) = tree_weak.upgrade() {
                let mut t = ViewTree { inner: inner_rc };
                t.set_checked(node_id, checked);
            }
        });
        self.attach_effect(node_id, effect);
    }

    /// Attaches a `checked`-change callback (`bind:checked`) to `node_id`.
    pub fn set_on_checked_change(&mut self, node_id: NodeId, callback: impl Fn(bool) + 'static) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_control(node_id).on_checked_change = Some(Rc::new(callback));
        }
    }

    /// Sets the `:invalid` validation state of `node_id`.
    pub fn set_invalid(&mut self, node_id: NodeId, invalid: bool) {
        let mut inner = self.inner.borrow_mut();
        let changed = if let Some(node) = inner.node_mut(node_id) {
            if node.is_invalid() != invalid {
                node.set_invalid(invalid);
                inner.mark_dirty();
                true
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            crate::view_tree::sync::notify_selector_state_change(&mut inner, node_id);
        }
    }

    /// Returns `true` if `node_id` is currently marked `:invalid`.
    pub fn is_invalid(&self, node_id: NodeId) -> bool {
        self.inner
            .borrow()
            .node(node_id)
            .is_some_and(|n| n.is_invalid())
    }

    /// Attaches an `onchange` handler that receives `"true"`/`"false"` when a checkbox toggles.
    pub fn set_on_checked_input(&mut self, node_id: NodeId, callback: impl InputTarget) {
        self.set_on_input(node_id, callback);
    }

    /// Sets the virtual keyboard [`InputKind`] (`Text`, `Password`, `Number`, `Email`, `Search`) on `node_id`.
    pub fn set_input_kind(&mut self, node_id: NodeId, kind: InputKind) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_none() {
            return;
        }
        apply_input_kind_transition(&mut inner, node_id, kind);
    }

    /// Returns the [`InputKind`] configured on `node_id`, or `None` if `node_id` is stale.
    pub fn node_input_kind(&self, node_id: NodeId) -> Option<InputKind> {
        let inner = self.inner.borrow();
        let n = inner.node(node_id)?;
        if n.is_secret() || n.role == SemanticRole::PasswordInput {
            Some(InputKind::Password)
        } else {
            Some(
                inner
                    .control(node_id)
                    .map_or(InputKind::Text, |c| c.input_kind),
            )
        }
    }
}
