//! Reactive slot bindings (`bind_paint<T>`, `bind_layout_*`, `bind_dynamic_text`, click/input/canvas callbacks).

mod slot_binds;

use crate::view_tree::focus_transition::apply_disabled_state_change;
use crate::view_tree::grapheme::{
    map_char_idx_across_text_update, sanitize_multiline_text, sanitize_single_line_text,
};
use crate::view_tree::node::{ClickTarget, InputTarget};
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::{A11yId, ClickBinding, NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::Effect;
use krui_style::sanitize_untrusted_text;
use krui_ui_types::{CanvasDraw, CanvasRedrawMode};
use std::rc::Rc;

fn normalize_bound_text(
    role: SemanticRole,
    range_bounds: (f32, f32, f32),
    raw_text: &str,
) -> String {
    if role.is_single_line_input() {
        sanitize_single_line_text(raw_text)
    } else if role == SemanticRole::MultilineTextInput {
        sanitize_multiline_text(raw_text)
    } else if role == SemanticRole::Slider {
        crate::view_tree::controls::format_range_value(
            crate::view_tree::controls::parse_and_clamp_range_value(raw_text, range_bounds),
        )
    } else {
        sanitize_untrusted_text(raw_text)
    }
}

fn apply_bound_text_update(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    raw_text: &str,
    is_focused: bool,
) -> bool {
    let Some(role) = inner.node(node_id).map(|n| n.role) else {
        return false;
    };
    let bounds = inner
        .control(node_id)
        .map_or((0.0, 100.0, 1.0), |c| c.range_bounds);
    let new_text = normalize_bound_text(role, bounds, raw_text);
    sync_bound_control_meta(inner, node_id, role, &new_text, is_focused);
    if role == SemanticRole::Checkbox && (new_text == "true" || new_text == "false") {
        let next_checked = new_text == "true";
        let toggled = if let Some(node) = inner.node_mut(node_id) {
            if node.is_checked() != next_checked {
                node.set_checked(next_checked);
                node.text = new_text.clone();
                node.set_text_dirty(true);
                true
            } else {
                false
            }
        } else {
            false
        };
        if toggled {
            crate::view_tree::sync::notify_selector_state_change(inner, node_id);
            return true;
        }
    }
    if inner.node(node_id).is_some_and(|n| n.text == new_text) {
        return false;
    }
    if role.is_text_editable() || inner.dom.sparse().text_edits.contains_key(&node_id) {
        apply_editable_bound_text(inner, node_id, new_text, is_focused);
    } else if let Some(node) = inner.node_mut(node_id) {
        node.text = new_text;
        node.set_text_dirty(true);
    }
    if role.is_text_editable() {
        crate::view_tree::style_bridge::semantic_visibility::refresh_control_validity_if_needed(
            inner, node_id,
        );
        crate::view_tree::sync::notify_selector_state_change(inner, node_id);
    }
    true
}

fn sync_bound_control_meta(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    role: SemanticRole,
    new_text: &str,
    is_focused: bool,
) {
    let is_form_ctrl = role.is_text_editable()
        || matches!(
            role,
            SemanticRole::Checkbox
                | SemanticRole::RadioButton
                | SemanticRole::Slider
                | SemanticRole::ComboBox
        );
    if !is_focused
        && (role.is_text_editable() || inner.dom.sparse().text_edits.contains_key(&node_id))
    {
        inner.ensure_text_edit(node_id).committed_value_on_focus = new_text.to_string();
    }
    if is_form_ctrl || inner.dom.sparse().controls.contains_key(&node_id) {
        let ctrl = inner.ensure_control(node_id);
        if ctrl.initial_text.is_none() {
            ctrl.initial_text = Some(new_text.to_string());
        }
        if role == SemanticRole::ComboBox {
            ctrl.selected_option_idx = ctrl
                .select_options
                .iter()
                .position(|(v, _, _)| *v == new_text);
        }
    }
}

fn apply_editable_bound_text(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    new_text: String,
    is_focused: bool,
) {
    let Some(ctx) = inner.node_edit_mut(node_id) else {
        return;
    };
    let was_empty = ctx.node.text.is_empty();
    let preserve = is_focused
        || ctx.edit.selection_anchor_char_idx.is_some()
        || !ctx.edit.ime_state.preedit.is_empty();
    if preserve && !was_empty {
        let next_cur =
            map_char_idx_across_text_update(&ctx.node.text, &new_text, ctx.edit.cursor_char_idx);
        let next_anchor = ctx
            .edit
            .selection_anchor_char_idx
            .map(|a| map_char_idx_across_text_update(&ctx.node.text, &new_text, a))
            .filter(|&a| a != next_cur);
        ctx.node.text = new_text;
        ctx.edit.cursor_char_idx = next_cur;
        ctx.edit.selection_anchor_char_idx = next_anchor;
    } else {
        ctx.node.text = new_text;
        let char_len = ctx.node.text.chars().count();
        ctx.edit.cursor_char_idx = if was_empty {
            char_len
        } else {
            ctx.edit.cursor_char_idx.min(char_len)
        };
        ctx.edit.selection_anchor_char_idx = None;
    }
    if is_focused {
        ctx.edit.needs_caret_scroll = true;
        ctx.edit.preferred_x = None;
    }
    ctx.node.set_text_dirty(true);
}

fn is_form_value_role(role: SemanticRole) -> bool {
    role.is_text_editable()
        || matches!(
            role,
            SemanticRole::Checkbox
                | SemanticRole::RadioButton
                | SemanticRole::Slider
                | SemanticRole::ComboBox
        )
}

impl ViewTree {
    /// Sets static text on `node_id` (sanitizing BiDi overrides per Section 6).
    pub fn set_static_text(&mut self, node_id: NodeId, text: &str) {
        let mut inner = self.inner.borrow_mut();
        let Some(role) = inner.node(node_id).map(|n| n.role) else {
            return;
        };
        let bounds = inner
            .control(node_id)
            .map(|c| c.range_bounds)
            .unwrap_or((0.0, 100.0, 1.0));
        let clean = if role.is_single_line_input() {
            sanitize_single_line_text(text)
        } else if role == SemanticRole::MultilineTextInput {
            sanitize_multiline_text(text)
        } else if role == SemanticRole::Slider {
            crate::view_tree::controls::format_range_value(
                crate::view_tree::controls::parse_and_clamp_range_value(text, bounds),
            )
        } else {
            sanitize_untrusted_text(text)
        };
        if is_form_value_role(role) {
            let ctrl = inner.ensure_control(node_id);
            if ctrl.initial_text.is_none() {
                ctrl.initial_text = Some(clean.clone());
            }
            if role == SemanticRole::ComboBox {
                ctrl.selected_option_idx =
                    ctrl.select_options.iter().position(|(v, _, _)| *v == clean);
            }
        }
        let char_len = clean.chars().count();
        if role.is_text_editable() || inner.dom.sparse().text_edits.contains_key(&node_id) {
            let ed = inner.ensure_text_edit(node_id);
            ed.committed_value_on_focus = clean.clone();
            ed.cursor_char_idx = char_len;
            ed.selection_anchor_char_idx = None;
            ed.preferred_x = None;
            ed.needs_caret_scroll = true;
            ed.undo_stack.clear();
            ed.redo_stack.clear();
            ed.ime_state.preedit.clear();
            ed.ime_state.preedit_cursor = None;
            ed.ime_state.pending_blur_commit = None;
            if inner.interaction.ime_target() == Some(node_id) {
                inner.interaction.set_ime_target(None);
            }
        }
        if let Some(node) = inner.node_mut(node_id) {
            node.text = clean;
            node.set_text_dirty(true);
        }
        crate::view_tree::sync::sync_node_text_to_stylo(&mut inner, node_id);
        crate::view_tree::sync::notify_selector_state_change(&mut inner, node_id);
        sync_node_text_context(&mut inner, node_id);
        inner.mark_node_structure_dirty(node_id);
    }

    /// Binds a reactive text formatting closure directly to `node_id`.
    pub fn bind_dynamic_text(&mut self, node_id: NodeId, formatter: impl Fn() -> String + 'static) {
        self.bind_dynamic_text_rc(node_id, Rc::new(formatter));
    }

    fn bind_dynamic_text_rc(&mut self, node_id: NodeId, formatter: Rc<dyn Fn() -> String>) {
        {
            let mut inner = self.inner.borrow_mut();
            let Some(node) = inner.node_mut(node_id) else {
                return;
            };
            node.set_has_dynamic_text_binding(true);
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let raw_text = formatter();
            if let Some(rc) = tree_weak.upgrade() {
                let mut inner = rc.borrow_mut();
                let is_focused = inner.a11y_engine.focused_id() == Some(A11yId::from(node_id).0);
                if apply_bound_text_update(&mut inner, node_id, &raw_text, is_focused) {
                    crate::view_tree::content_box::finish_bound_text_dirty(&mut inner, node_id);
                }
            }
        });
        self.attach_effect(node_id, effect);
    }

    /// Sets a static `placeholder` string on an `<input>` node.
    pub fn set_placeholder(&mut self, node_id: NodeId, placeholder: &str) {
        let mut inner = self.inner.borrow_mut();
        if let Some(node) = inner.node_mut(node_id) {
            node.set_text_dirty(true);
            inner.ensure_text_edit(node_id).placeholder = sanitize_untrusted_text(placeholder);
            sync_node_text_context(&mut inner, node_id);
            crate::view_tree::sync::notify_selector_state_change(&mut inner, node_id);
            inner.mark_node_structure_dirty(node_id);
        }
    }

    /// Returns the current `placeholder` string on `node_id`, or `None` if `node_id` is stale.
    pub fn node_placeholder(&self, node_id: NodeId) -> Option<String> {
        let inner = self.inner.borrow();
        let _ = inner.node(node_id)?;
        Some(
            inner
                .text_edit(node_id)
                .map(|e| e.placeholder.clone())
                .unwrap_or_default(),
        )
    }

    /// Binds a reactive `placeholder` formatting closure to an `<input>` node.
    pub fn bind_dynamic_placeholder(
        &mut self,
        node_id: NodeId,
        formatter: impl Fn() -> String + 'static,
    ) {
        self.bind_dynamic_placeholder_rc(node_id, Rc::new(formatter));
    }

    fn bind_dynamic_placeholder_rc(&mut self, node_id: NodeId, formatter: Rc<dyn Fn() -> String>) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let new_ph = sanitize_untrusted_text(&formatter());
            if let Some(rc) = tree_weak.upgrade() {
                let mut inner = rc.borrow_mut();
                if inner.node(node_id).is_none() {
                    return;
                }
                let changed = {
                    let ed = inner.ensure_text_edit(node_id);
                    if ed.placeholder != new_ph {
                        ed.placeholder = new_ph;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    if let Some(node) = inner.node_mut(node_id) {
                        node.set_text_dirty(true);
                    }
                    sync_node_text_context(&mut inner, node_id);
                    crate::view_tree::sync::notify_selector_state_change(&mut inner, node_id);
                    inner.mark_node_structure_dirty(node_id);
                }
            }
        });
        self.attach_effect(node_id, effect);
    }

    /// Sets the static `disabled` state of `node_id`.
    pub fn set_disabled(&mut self, node_id: NodeId, disabled: bool) {
        let focus_cbs = {
            let mut inner = self.inner.borrow_mut();
            apply_disabled_state_change(&mut inner, node_id, disabled)
        };
        if let Some(cbs) = focus_cbs {
            cbs.invoke();
        }
    }

    /// Binds a reactive `disabled` predicate to `node_id`.
    pub fn bind_disabled(&mut self, node_id: NodeId, pred: impl Fn() -> bool + 'static) {
        self.bind_disabled_rc(node_id, Rc::new(pred));
    }

    fn bind_disabled_rc(&mut self, node_id: NodeId, pred: Rc<dyn Fn() -> bool>) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let disabled = pred();
            let focus_cbs = tree_weak.upgrade().and_then(|rc| {
                let mut inner = rc.borrow_mut();
                apply_disabled_state_change(&mut inner, node_id, disabled)
            });
            if let Some(cbs) = focus_cbs {
                cbs.invoke();
            }
        });
        self.attach_effect(node_id, effect);
    }

    /// Attaches a click callback or [`ClickTarget`] to `node_id`.
    pub fn set_on_click(&mut self, node_id: NodeId, callback: impl ClickTarget) {
        self.set_on_click_with_stop(node_id, false, callback);
    }

    /// Attaches a click callback to `node_id`, optionally stopping ancestor bubbling (`.stop`).
    pub fn set_on_click_with_stop(
        &mut self,
        node_id: NodeId,
        stop_propagation: bool,
        callback: impl ClickTarget,
    ) {
        let cb: Rc<dyn Fn()> = callback.into_click_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            let listeners = inner.ensure_listeners(node_id);
            listeners.on_click = Some(cb);
            listeners.stop_click_propagation = stop_propagation;
        }
    }

    /// Binds a [`ClickBinding`] (such as a `Callback<()>` or action closure with optional
    /// `:disabled` synchronization) to `node_id`.
    pub fn bind_click(&mut self, node_id: NodeId, binding: impl Into<ClickBinding>) {
        let b: ClickBinding = binding.into();
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        if let Some(can_exec) = b.can_execute {
            let tree_weak = Rc::downgrade(&self.inner);
            let effect = Effect::new(move || {
                let enabled = can_exec.get();
                let focus_cbs = tree_weak.upgrade().and_then(|rc| {
                    let mut inner = rc.borrow_mut();
                    apply_disabled_state_change(&mut inner, node_id, !enabled)
                });
                if let Some(cbs) = focus_cbs {
                    cbs.invoke();
                }
            });
            self.attach_effect(node_id, effect);
        }
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_click = Some(b.action);
        }
    }

    /// Attaches a text input change callback (`oninput`) or [`InputTarget`] to an `<input>` node.
    pub fn set_on_input(&mut self, node_id: NodeId, callback: impl InputTarget) {
        let cb: Rc<dyn Fn(String)> = callback.into_input_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_input = Some(cb);
        }
    }

    /// Attaches a committed value change callback (`onchange`) to an `<input>` node.
    pub fn set_on_change(&mut self, node_id: NodeId, callback: impl InputTarget) {
        let cb: Rc<dyn Fn(String)> = callback.into_input_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_change = Some(cb);
        }
    }

    /// Attaches a keydown callback (`onkeydown`) to `node_id`.
    pub fn set_on_keydown(&mut self, node_id: NodeId, callback: impl InputTarget) {
        let cb: Rc<dyn Fn(String)> = callback.into_input_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_keydown = Some(cb);
        }
    }

    /// Attaches a reactive `<canvas>` 2D drawing callback (`CanvasDraw`) to `node_id`.
    pub fn set_canvas_draw(&mut self, node_id: NodeId, draw_cb: impl Into<CanvasDraw>) {
        self.set_canvas_draw_with_mode(node_id, CanvasRedrawMode::Reactive, draw_cb);
    }

    /// Attaches a `<canvas>` 2D drawing callback with an explicit `CanvasRedrawMode`.
    pub fn set_canvas_draw_with_mode(
        &mut self,
        node_id: NodeId,
        mode: CanvasRedrawMode,
        draw_cb: impl Into<CanvasDraw>,
    ) {
        let draw_cb: CanvasDraw = draw_cb.into();
        let is_reactive = matches!(mode, CanvasRedrawMode::Reactive);
        let prev_watcher = {
            let mut inner = self.inner.borrow_mut();
            let Some(node) = inner.node_mut(node_id) else {
                return;
            };
            node.role = SemanticRole::Canvas;
            let cv = inner.ensure_canvas(node_id);
            cv.canvas_mode = mode;
            cv.canvas_callback = Some(draw_cb);
            cv.canvas_dirty = true;
            cv.last_token_gen = 0;
            let prev = cv.canvas_watcher.take();
            inner.mark_node_structure_dirty(node_id);
            prev
        };
        if let Some(prev) = prev_watcher {
            prev.dispose();
        }
        if is_reactive {
            let tree_weak = Rc::downgrade(&self.inner);
            let watcher = Effect::new_deferred(move || {
                if let Some(rc) = tree_weak.upgrade()
                    && let Ok(mut inner) = rc.try_borrow_mut()
                    && inner.node(node_id).is_some()
                {
                    inner.ensure_canvas(node_id).canvas_dirty = true;
                    inner.mark_node_structure_dirty(node_id);
                    krui_signals::wake_ui_loop();
                }
            });
            let (prev_dup, live) = {
                let mut inner = self.inner.borrow_mut();
                if inner.node(node_id).is_some() {
                    (
                        inner.ensure_canvas(node_id).canvas_watcher.replace(watcher),
                        true,
                    )
                } else {
                    (None, false)
                }
            };
            if let Some(prev) = prev_dup {
                prev.dispose();
            }
            if !live {
                watcher.dispose();
            }
            self.drain_deferred_disposals();
        }
    }

    /// Marks a compiler-generated wrapper for a mixed-inline text run so `:nth-child` excludes it
    /// by backing it with a true Stylo DOM Text node instead of a `<span>` element.
    pub fn mark_synthetic_text_run(&mut self, node_id: NodeId) {
        let mut inner = self.inner.borrow_mut();
        let Some((old_sid, parent, non_empty)) = inner.node_mut(node_id).map(|node| {
            node.set_synthetic_text_run(true);
            (node.stylo_node, node.parent, !node.text.trim().is_empty())
        }) else {
            return;
        };
        let text_sid = inner
            .style
            .replace_synthetic_text_stylo(old_sid, node_id, non_empty);
        if let Some(node) = inner.node_mut(node_id) {
            node.stylo_node = Some(text_sid);
        }
        crate::view_tree::sync::sync_stylo_children_for_container(&mut inner, parent);
    }

    /// Acquires pointer capture for `node_id` if alive.
    pub fn set_node_pointer_capture(&mut self, node_id: NodeId) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_none() {
            return false;
        }
        inner.interaction.set_pointer_capture(Some(node_id));
        inner.interaction.set_pointer_inside_captured(true);
        true
    }

    /// Releases pointer capture if currently held by `node_id`.
    pub fn release_node_pointer_capture(&mut self, node_id: NodeId) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner.interaction.pointer_capture() != Some(node_id) {
            return false;
        }
        inner.interaction.clear_pointer_capture_state();
        true
    }
}
