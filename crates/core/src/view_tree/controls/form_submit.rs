//! `<select>` option selection and `<form>` validation (`required`, `type="email|number"`),
//! submission (`onsubmit`), and reset (`onreset`) execution.

use crate::view_tree::controls::{
    collect_radio_group_peers, CheckedCallback, ControlActivationCallbacks, StringValCallback,
};
use crate::view_tree::focus_pointer::{transition_focus, FocusTransitionCallbacks};
use crate::view_tree::node::sync_node_text_context;
use crate::view_tree::{InputKind, NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::batch;
use krui_style::DisplayMode;
pub use krui_ui_types::ButtonKind;
use std::rc::Rc;

mod validation;
pub(crate) use validation::{
    sync_select_selected_option, trigger_button_form_action, try_reset_enclosing_form,
};

#[derive(Default)]
pub(crate) struct FormActionCallbacks {
    pub(crate) focus_cbs: FocusTransitionCallbacks,
    pub(crate) checked_cbs: Vec<CheckedCallback>,
    pub(crate) input_cbs: Vec<StringValCallback>,
    pub(crate) change_cbs: Vec<StringValCallback>,
    pub(crate) form_cb: Option<Rc<dyn Fn()>>,
    pub(crate) handled: bool,
}

impl FormActionCallbacks {
    pub(crate) fn invoke(self) {
        self.focus_cbs.invoke();
        for (cb, val) in self.checked_cbs {
            batch(|| cb(val));
        }
        for (cb, val) in self.input_cbs {
            batch(|| cb(val));
        }
        for (cb, val) in self.change_cbs {
            batch(|| cb(val));
        }
        if let Some(cb) = self.form_cb {
            batch(|| cb());
        }
    }
}

/// Returns the human-readable `<option>` label for the currently selected value of a `<select>` (`ComboBox`) node.
pub(crate) fn select_display_label(inner: &ViewTreeInner, nid: NodeId) -> String {
    let Some(node) = inner.node(nid) else {
        return String::new();
    };
    let Some(ctrl) = inner.control(nid) else {
        return node.text.clone();
    };
    if ctrl.select_options.is_empty() {
        return node.text.clone();
    }
    if let Some((_, label, _)) = ctrl
        .select_options
        .iter()
        .find(|(val, _, _)| *val == node.text)
    {
        return label.clone();
    }
    if let Some(idx) = ctrl.selected_option_idx {
        if let Some((_, label, _)) = ctrl.select_options.get(idx) {
            return label.clone();
        }
    }
    ctrl.select_options
        .first()
        .map(|(_, label, _)| label.clone())
        .unwrap_or_else(|| node.text.clone())
}

pub(crate) fn step_select_option(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    step_dir: i32,
    to_bound: Option<bool>,
) -> Option<ControlActivationCallbacks> {
    if inner.node(nid).is_none_or(|n| n.is_disabled()) {
        return None;
    }
    let cur_text = inner.node(nid)?.text.clone();
    let (cur_idx, next_idx, val) = {
        let ctrl = inner.control(nid)?;
        if ctrl.select_options.is_empty() {
            return None;
        }
        let len = ctrl.select_options.len();
        let cur_idx = ctrl
            .selected_option_idx
            .or_else(|| {
                ctrl.select_options
                    .iter()
                    .position(|(v, _, _)| *v == cur_text)
            })
            .unwrap_or(0)
            .min(len - 1);
        let next = match to_bound {
            Some(false) => 0,
            Some(true) => len - 1,
            None => {
                let delta: isize = if step_dir > 0 { 1 } else { -1 };
                (cur_idx as isize + delta).clamp(0, (len - 1) as isize) as usize
            }
        };
        (cur_idx, next, ctrl.select_options[next].0.clone())
    };
    if next_idx == cur_idx && cur_text == val {
        return Some(ControlActivationCallbacks::default());
    }
    inner.ensure_control(nid).selected_option_idx = Some(next_idx);
    if let Some(node) = inner.node_mut(nid) {
        node.text = val.clone();
        node.set_text_dirty(true);
    }
    if let Some(ed) = inner.dom.text_edit_mut(nid) {
        ed.committed_value_on_focus = val.clone();
    }
    let (input_cb, change_cb) = inner.listeners(nid).map_or((None, None), |l| {
        (
            l.on_input.clone().map(|cb| (cb, val.clone())),
            l.on_change.clone().map(|cb| (cb, val)),
        )
    });
    refresh_control_validity_if_needed(inner, nid);
    sync_node_text_context(inner, nid);
    inner.mark_dirty();
    Some(ControlActivationCallbacks {
        input_cb,
        change_cb,
        ..ControlActivationCallbacks::default()
    })
}

pub(crate) fn find_enclosing_form(inner: &ViewTreeInner, mut cur_id: NodeId) -> Option<NodeId> {
    loop {
        let node = inner.node(cur_id)?;
        if node.role == SemanticRole::Form {
            return Some(cur_id);
        }
        cur_id = node.parent?;
    }
}

fn is_valid_email_address(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return false;
    }
    let mut parts = trimmed.split('@');
    let local = parts.next().unwrap_or("");
    let domain = parts.next().unwrap_or("");
    !local.is_empty() && !domain.is_empty() && parts.next().is_none()
}

pub(crate) fn validate_control_node(inner: &ViewTreeInner, nid: NodeId) -> bool {
    let Some(node) = inner.node(nid) else {
        return true;
    };
    if node.is_disabled() || node.is_anchor() {
        return true;
    }
    let is_required = inner.control(nid).is_some_and(|c| c.is_required);
    if is_required {
        match node.role {
            SemanticRole::Checkbox => {
                if !node.is_checked() {
                    return false;
                }
            }
            SemanticRole::RadioButton => {
                let any_checked = collect_radio_group_peers(inner, nid, false)
                    .into_iter()
                    .any(|pid| inner.node(pid).is_some_and(|p| p.is_checked()));
                if !any_checked {
                    return false;
                }
            }
            _ => {
                if node.text.trim().is_empty() {
                    return false;
                }
            }
        }
    }
    let trimmed = node.text.trim();
    if !trimmed.is_empty() && node.role.is_single_line_input() {
        let input_kind = inner
            .control(nid)
            .map(|c| c.input_kind)
            .unwrap_or(InputKind::Text);
        match input_kind {
            InputKind::Email if !is_valid_email_address(trimmed) => return false,
            InputKind::Number if !trimmed.parse::<f64>().is_ok_and(|n| n.is_finite()) => {
                return false;
            }
            _ => {}
        }
    }
    true
}

pub(crate) fn refresh_control_validity_if_needed(inner: &mut ViewTreeInner, nid: NodeId) {
    if inner.node(nid).is_some_and(|n| n.is_invalid()) && validate_control_node(inner, nid) {
        if let Some(node) = inner.node_mut(nid) {
            node.set_invalid(false);
            inner.mark_dirty();
        }
        crate::view_tree::sync::notify_selector_state_change(inner, nid);
    }
}

pub(super) fn collect_form_controls(
    inner: &ViewTreeInner,
    node_id: NodeId,
    include_hidden: bool,
    out: &mut Vec<NodeId>,
) {
    let Some(n) = inner.node(node_id) else {
        return;
    };
    if n.is_anchor()
        || (!include_hidden
            && (n.style.layout.display == DisplayMode::None
                || crate::view_tree::controls::semantics::is_node_semantically_hidden(
                    inner, node_id,
                )))
    {
        return;
    }
    if n.role.is_text_editable()
        || matches!(
            n.role,
            SemanticRole::Checkbox
                | SemanticRole::RadioButton
                | SemanticRole::Slider
                | SemanticRole::ComboBox
        )
    {
        out.push(node_id);
    }
    for &cid in &n.children {
        collect_form_controls(inner, cid, include_hidden, out);
    }
}

pub(crate) fn try_submit_enclosing_form(
    inner: &mut ViewTreeInner,
    trigger_id: NodeId,
) -> FormActionCallbacks {
    let Some(form_id) = find_enclosing_form(inner, trigger_id) else {
        return FormActionCallbacks::default();
    };
    if inner.node(form_id).is_none_or(|f| f.is_disabled()) {
        return FormActionCallbacks::default();
    }
    let mut controls = Vec::new();
    collect_form_controls(inner, form_id, false, &mut controls);
    let mut first_invalid = None;
    for cid in controls {
        let valid = validate_control_node(inner, cid);
        let changed_invalid = if let Some(cnode) = inner.node_mut(cid) {
            let next_invalid = !valid;
            if cnode.is_invalid() != next_invalid {
                cnode.set_invalid(next_invalid);
                true
            } else {
                false
            }
        } else {
            false
        };
        if changed_invalid {
            crate::view_tree::sync::notify_selector_state_change(inner, cid);
        }
        if !valid && first_invalid.is_none() {
            first_invalid = Some(cid);
        }
    }
    inner.mark_dirty();
    if let Some(invalid_nid) = first_invalid {
        let focus_cbs = transition_focus(inner, Some(invalid_nid));
        return FormActionCallbacks {
            focus_cbs,
            handled: true,
            ..FormActionCallbacks::default()
        };
    }
    let form_cb = inner.control(form_id).and_then(|c| c.on_submit.clone());
    FormActionCallbacks {
        form_cb,
        handled: true,
        ..FormActionCallbacks::default()
    }
}
