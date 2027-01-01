//! Form validation, submission/reset, `<select>` options, and `title` tooltip API.

use crate::view_tree::form_submit::{
    ButtonKind, select_display_label, sync_select_selected_option, try_reset_enclosing_form,
    try_submit_enclosing_form,
};
use crate::view_tree::node::ClickTarget;
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::{NodeId, ViewTree};
use krui_signals::Effect;
use krui_style::sanitize_untrusted_text;
use std::rc::Rc;

impl ViewTree {
    /// Sets the `required` validation state on `node_id`.
    pub fn set_required(&mut self, node_id: NodeId, required: bool) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_control(node_id).is_required = required;
        }
    }

    /// Returns `true` if `node_id` has `required` enabled.
    pub fn is_required(&self, node_id: NodeId) -> bool {
        let inner = self.inner.borrow();
        inner.node(node_id).is_some() && inner.control(node_id).is_some_and(|c| c.is_required)
    }

    /// Binds a reactive `required` predicate to `node_id`.
    pub fn bind_required(&mut self, node_id: NodeId, pred: impl Fn() -> bool + 'static) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let req = pred();
            if let Some(inner_rc) = tree_weak.upgrade() {
                let mut t = ViewTree { inner: inner_rc };
                t.set_required(node_id, req);
            }
        });
        self.attach_effect(node_id, effect);
    }

    /// Configures `<button type="button|submit|reset">` behavior on `node_id`.
    pub fn set_button_kind(&mut self, node_id: NodeId, kind: ButtonKind) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_control(node_id).button_kind = kind;
        }
    }

    /// Attaches an `onsubmit` callback to a `<form>` node.
    pub fn set_on_submit(&mut self, node_id: NodeId, callback: impl ClickTarget) {
        let cb = callback.into_click_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_control(node_id).on_submit = Some(cb);
        }
    }

    /// Attaches an `onreset` callback to a `<form>` node.
    pub fn set_on_reset(&mut self, node_id: NodeId, callback: impl ClickTarget) {
        let cb = callback.into_click_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_control(node_id).on_reset = Some(cb);
        }
    }

    /// Validates all controls in the `<form>` enclosing `form_or_child_id` and invokes `onsubmit` if valid.
    pub fn submit_form(&mut self, form_or_child_id: NodeId) -> bool {
        let act = try_submit_enclosing_form(&mut self.inner.borrow_mut(), form_or_child_id);
        let handled = act.handled && act.form_cb.is_some();
        act.invoke();
        handled
    }

    /// Resets all controls in the `<form>` enclosing `form_or_child_id` to their initial values and invokes `onreset`.
    pub fn reset_form(&mut self, form_or_child_id: NodeId) -> bool {
        let act = try_reset_enclosing_form(&mut self.inner.borrow_mut(), form_or_child_id);
        let handled = act.handled;
        act.invoke();
        handled
    }

    /// Appends a `<option value="..." selected>` entry to a `<select>` (`SemanticRole::ComboBox`) node.
    pub fn add_select_option(&mut self, node_id: NodeId, value: &str, label: &str, selected: bool) {
        let mut inner = self.inner.borrow_mut();
        let Some((cur_text, has_dyn)) = inner
            .node(node_id)
            .map(|n| (n.text.clone(), n.has_dynamic_text_binding()))
        else {
            return;
        };
        let clean_val = sanitize_untrusted_text(value);
        let clean_lbl = sanitize_untrusted_text(label);
        let mut assign_text = None;
        {
            let ctrl = inner.ensure_control(node_id);
            let idx = ctrl.select_options.len();
            ctrl.select_options
                .push((clean_val.clone(), clean_lbl, selected));
            if cur_text == clean_val {
                ctrl.selected_option_idx = Some(idx);
            } else if selected || (ctrl.selected_option_idx.is_none() && cur_text.is_empty()) {
                ctrl.selected_option_idx = Some(idx);
                if !has_dyn || cur_text.is_empty() {
                    assign_text = Some(clean_val.clone());
                }
                if selected || ctrl.initial_text.is_none() {
                    ctrl.initial_text = Some(clean_val);
                }
            }
        }
        if let Some(val) = assign_text {
            if let Some(node) = inner.node_mut(node_id) {
                node.text = val.clone();
            }
            if let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&node_id) {
                ed.committed_value_on_focus = val;
            }
        }
        if let Some(node) = inner.node_mut(node_id) {
            node.set_text_dirty(true);
        }
        sync_node_text_context(&mut inner, node_id);
        inner.mark_dirty();
    }

    /// Replaces the entire `<option>` list on a `<select>` (`SemanticRole::ComboBox`) node.
    pub fn set_select_options(&mut self, node_id: NodeId, options: Vec<(String, String, bool)>) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_none() {
            return;
        }
        inner.ensure_control(node_id).select_options = options
            .into_iter()
            .map(|(v, l, sel)| {
                (
                    sanitize_untrusted_text(&v),
                    sanitize_untrusted_text(&l),
                    sel,
                )
            })
            .collect();
        sync_select_selected_option(&mut inner, node_id);
        let opt_len = inner.control(node_id).map_or(0, |c| c.select_options.len());
        if let Some(popup) = inner.interaction.select_popup_mut()
            && popup.select_id == node_id
        {
            if opt_len == 0 {
                let _ = crate::view_tree::select_popup::close_select_popup(&mut inner);
            } else {
                popup.highlighted_index = popup.highlighted_index.min(opt_len - 1);
            }
        }
        if let Some(node) = inner.node_mut(node_id) {
            node.set_text_dirty(true);
        }
        sync_node_text_context(&mut inner, node_id);
        inner.mark_dirty();
    }

    /// Reactively binds the `<option>` list of a `<select>` (`SemanticRole::ComboBox`) node.
    pub fn bind_select_options(
        &mut self,
        node_id: NodeId,
        eval_options: impl Fn() -> Vec<(String, String, bool)> + 'static,
    ) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let opts = eval_options();
            if let Some(inner_rc) = tree_weak.upgrade() {
                let mut t = ViewTree { inner: inner_rc };
                t.set_select_options(node_id, opts);
            }
        });
        self.attach_effect(node_id, effect);
    }

    /// Returns the human-readable `<option>` label for the currently selected value of a `<select>` node.
    pub fn node_selected_label(&self, node_id: NodeId) -> Option<String> {
        let inner = self.inner.borrow();
        let _ = inner.node(node_id)?;
        Some(select_display_label(&inner, node_id))
    }

    /// Returns the `(value, label)` pairs currently mounted on a `<select>` node.
    pub fn select_options(&self, node_id: NodeId) -> Vec<(String, String)> {
        let inner = self.inner.borrow();
        if inner.node(node_id).is_none() {
            return Vec::new();
        }
        inner
            .control(node_id)
            .map(|c| {
                c.select_options
                    .iter()
                    .map(|(v, l, _)| (v.clone(), l.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Sets the static `title` tooltip text on `node_id`.
    pub fn set_title(&mut self, node_id: NodeId, title: &str) {
        let mut inner = self.inner.borrow_mut();
        let clean = sanitize_untrusted_text(title);
        if inner.node(node_id).is_some() {
            inner.ensure_control(node_id).title = Some(clean);
            inner.dirty.mark_a11y_dirty();
        }
    }

    /// Returns the current `title` tooltip text on `node_id`, if set.
    pub fn node_title(&self, node_id: NodeId) -> Option<String> {
        let inner = self.inner.borrow();
        let _ = inner.node(node_id)?;
        inner.control(node_id).and_then(|c| c.title.clone())
    }

    /// Binds a reactive `title` tooltip formatting closure directly to `node_id`.
    pub fn bind_dynamic_title(
        &mut self,
        node_id: NodeId,
        formatter: impl Fn() -> String + 'static,
    ) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let text = formatter();
            if let Some(inner_rc) = tree_weak.upgrade() {
                let mut t = ViewTree { inner: inner_rc };
                t.set_title(node_id, &text);
            }
        });
        self.attach_effect(node_id, effect);
    }
}
