//! Reactive slot bindings (`bind_paint<T>`, `bind_layout_*`, `bind_dynamic_text`, click/input/canvas callbacks).

use crate::scene::{CanvasDraw, CanvasRedrawMode};
use crate::view_tree::focus_pointer::apply_disabled_state_change;
use crate::view_tree::grapheme::{
    apply_bound_text_update, sanitize_multiline_text, sanitize_single_line_text,
};
use crate::view_tree::node::{sync_node_text_context, ClickTarget, InputTarget};
use crate::view_tree::{A11yId, ClickBinding, NodeId, ViewTree};
use krui_a11y::SemanticRole;
use krui_signals::{Effect, FastPathTransform, Signal};
use krui_style::{sanitize_untrusted_text, Dimension, Edges, LayoutStyle, PaintStyle, Transform2D};
use std::cell::Cell;
use std::rc::Rc;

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
        self.inner.borrow_mut().push_effect(node_id, effect);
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
        self.inner.borrow_mut().push_effect(node_id, effect);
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
        self.inner.borrow_mut().push_effect(node_id, effect);
    }

    /// Generic compositor fast-path binding that updates a `PaintStyle` slot without triggering Taffy layout.
    pub fn bind_paint<T: Copy + 'static>(
        &mut self,
        node_id: NodeId,
        sig: Signal<T>,
        apply: fn(&mut PaintStyle, T),
    ) {
        self.bind_paint_eval(node_id, move || sig.get(), apply);
    }

    /// Closure-based compositor fast-path binding that updates a `PaintStyle` slot without triggering Taffy layout.
    pub fn bind_paint_eval<T: Copy + 'static>(
        &mut self,
        node_id: NodeId,
        eval: impl Fn() -> T + 'static,
        apply: fn(&mut PaintStyle, T),
    ) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let last_val = Rc::new(Cell::new(None::<T>));
        let last_reapply = Rc::clone(&last_val);
        self.inner
            .borrow_mut()
            .dom
            .sparse_mut()
            .paint_slot_reappliers
            .entry(node_id)
            .or_default()
            .push(Rc::new(move |paint| {
                if let Some(v) = last_reapply.get() {
                    apply(paint, v);
                }
            }));
        let effect = Effect::new(move || {
            let v = eval();
            last_val.set(Some(v));
            if let Some(rc) = tree_weak.upgrade() {
                let mut inner = rc.borrow_mut();
                let unbounded = if let Some(node) = inner.node_mut(node_id) {
                    apply(&mut Rc::make_mut(&mut node.style).paint, v);
                    node.style.paint.has_non_identity_transform()
                        || node
                            .style
                            .paint
                            .standalone_transform
                            .perspective_px
                            .is_some()
                        || node.style.paint.standalone_transform.preserve_3d
                } else {
                    false
                };
                if unbounded {
                    inner.mark_unbounded_visual_upward(node_id);
                }
                inner.mark_node_paint_only_dirty(node_id);
            }
        });
        self.inner.borrow_mut().push_effect(node_id, effect);
    }

    /// Binds `transform.translate_x` to `sig` on the compositor fast-path.
    pub fn bind_paint_translate_x(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.transform.translate_x = v);
    }

    /// Binds `transform.translate_y` to `sig` on the compositor fast-path.
    pub fn bind_paint_translate_y(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.transform.translate_y = v);
    }

    /// Binds `transform.translate_z` to `sig` on the compositor fast-path.
    pub fn bind_paint_translate_z(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.transform.translate_z = v);
    }

    /// Binds `transform.scale_x` to `sig` on the compositor fast-path.
    pub fn bind_paint_scale_x(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.transform.scale_x = v);
    }

    /// Binds `transform.scale_y` to `sig` on the compositor fast-path.
    pub fn bind_paint_scale_y(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.transform.scale_y = v);
    }

    /// Binds uniform `transform.scale_x` and `transform.scale_y` to `sig` on the compositor fast-path.
    pub fn bind_paint_scale_uniform(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| {
            p.transform.scale_x = v;
            p.transform.scale_y = v;
        });
    }

    /// Binds `transform.rotate_deg` to `sig` on the compositor fast-path.
    pub fn bind_paint_rotate_deg(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.transform.rotate_deg = v);
    }

    /// Binds `opacity` (`0.0..=1.0`) to `sig` on the compositor fast-path.
    pub fn bind_paint_opacity(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_paint(node_id, sig, |p, v| p.opacity = v.clamp(0.0, 1.0));
    }

    /// Binds a full `FastPathTransform` to `sig` on the compositor fast-path.
    pub fn bind_paint_fast_transform(&mut self, node_id: NodeId, sig: Signal<FastPathTransform>) {
        self.bind_paint(node_id, sig, |p, ft| {
            p.transform = Transform2D::from_fast_path(
                ft.translate_x,
                ft.translate_y,
                ft.scale_x,
                ft.scale_y,
                ft.rotate_deg,
            );
        });
    }

    /// Binds `width` in pixels to `sig`.
    pub fn bind_layout_width_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.width = Dimension::Px(v));
    }

    /// Binds `height` in pixels to `sig`.
    pub fn bind_layout_height_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.height = Dimension::Px(v));
    }

    /// Binds `top` inset in pixels to `sig`.
    pub fn bind_layout_top_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.inset.top = Dimension::Px(v));
    }

    /// Binds `left` inset in pixels to `sig`.
    pub fn bind_layout_left_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.inset.left = Dimension::Px(v));
    }

    /// Binds `right` inset in pixels to `sig`.
    pub fn bind_layout_right_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.inset.right = Dimension::Px(v));
    }

    /// Binds `bottom` inset in pixels to `sig`.
    pub fn bind_layout_bottom_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.inset.bottom = Dimension::Px(v));
    }

    /// Binds uniform `margin` in pixels to `sig`.
    pub fn bind_layout_margin_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.margin = Edges::all(v));
    }

    /// Binds uniform `padding` in pixels to `sig`.
    pub fn bind_layout_padding_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.padding = Edges::all(v));
    }

    /// Binds flex `gap` in pixels to `sig`.
    pub fn bind_layout_gap_px(&mut self, node_id: NodeId, sig: Signal<f32>) {
        self.bind_layout_mutation(node_id, sig, |l, v| l.gap = v);
    }

    fn bind_layout_mutation(
        &mut self,
        node_id: NodeId,
        sig: Signal<f32>,
        mutate: fn(&mut LayoutStyle, f32),
    ) {
        self.bind_layout_eval(node_id, move || sig.get(), mutate);
    }

    /// Closure-based reactive layout slot binding that updates `LayoutStyle` and marks the Taffy node dirty.
    pub fn bind_layout_eval(
        &mut self,
        node_id: NodeId,
        eval: impl Fn() -> f32 + 'static,
        mutate: fn(&mut LayoutStyle, f32),
    ) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let v = eval();
            if let Some(rc) = tree_weak.upgrade() {
                let mut inner = rc.borrow_mut();
                inner.dom.sparse_mut().layout_slot_nodes.insert(node_id);
                let prev_style = inner.node(node_id).map(|n| Rc::clone(&n.style));
                let maybe_update = inner.node_mut(node_id).map(|node| {
                    mutate(&mut Rc::make_mut(&mut node.style).layout, v);
                    (
                        node.style.paint.transition,
                        node.style.layout,
                        node.style.text.font_size,
                        node.taffy_node,
                    )
                });
                if let Some((spec, raw_lay, raw_fs, taffy_opt)) = maybe_update {
                    let eff = crate::view_tree::transitions_layout::commit_node_layout_transition(
                        &mut inner,
                        node_id,
                        spec,
                        raw_lay,
                        raw_fs,
                        prev_style.as_deref(),
                    );
                    inner.dom.sync_last_target_style(node_id);
                    if let Some((eff_lay, eff_fs)) = eff {
                        crate::view_tree::transitions_layout::apply_effective_node_layout_to_taffy(
                            &mut inner, node_id, eff_lay, eff_fs,
                        );
                    } else if let Some(taffy_node) = taffy_opt {
                        crate::view_tree::semantics::set_effective_taffy_layout(
                            &mut inner, node_id, taffy_node, raw_lay,
                        );
                    }
                    inner.mark_node_structure_dirty(node_id);
                }
            }
        });
        self.inner.borrow_mut().push_effect(node_id, effect);
    }

    /// Attaches a click callback or [`ClickTarget`] to `node_id`.
    pub fn set_on_click(&mut self, node_id: NodeId, callback: impl ClickTarget) {
        let cb: Rc<dyn Fn()> = callback.into_click_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_click = Some(cb);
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
            self.inner.borrow_mut().push_effect(node_id, effect);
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
        {
            let mut inner = self.inner.borrow_mut();
            let Some(node) = inner.node_mut(node_id) else {
                return;
            };
            node.role = SemanticRole::Canvas;
            let cv = inner.ensure_canvas(node_id);
            cv.canvas_mode = mode;
            cv.canvas_callback = Some(draw_cb);
            cv.canvas_dirty = true;
            inner.mark_node_structure_dirty(node_id);
        }
        if mode == CanvasRedrawMode::Reactive {
            let tree_weak = Rc::downgrade(&self.inner);
            let watcher = Effect::new_deferred(move || {
                if let Some(rc) = tree_weak.upgrade() {
                    let mut inner = rc.borrow_mut();
                    if inner.node(node_id).is_some() {
                        inner.ensure_canvas(node_id).canvas_dirty = true;
                        inner.mark_node_structure_dirty(node_id);
                        krui_signals::wake_ui_loop();
                    }
                }
            });
            let mut inner = self.inner.borrow_mut();
            inner.ensure_canvas(node_id).canvas_watcher = Some(watcher);
            inner.push_effect(node_id, watcher);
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
}
