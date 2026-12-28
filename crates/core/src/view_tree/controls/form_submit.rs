//! `<select>` option selection and `<form>` validation (`required`, `type="email|number"`),
//! submission (`onsubmit`), and reset (`onreset`) execution.

use crate::view_tree::controls::{CheckedCallback, ControlActivationCallbacks, StringValCallback};
pub(crate) use crate::view_tree::dom::dom_store::components::select_display_label;
use crate::view_tree::focus_transition::{transition_focus, FocusTransitionCallbacks};
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::style_bridge::semantic_visibility::{
    find_enclosing_form, refresh_control_validity_if_needed, validate_control_node,
};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::batch;
use krui_style::DisplayMode;
pub(crate) use krui_ui_types::ButtonKind;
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

/// Runs enclosing `<form>`, `<details>`/`<summary>`, `[popovertarget]`, and `<a href>` actions after activation.
pub(crate) fn invoke_post_activation_actions(
    tree: &crate::view_tree::ViewTree,
    node_id: NodeId,
) -> bool {
    let (sem_handled, sem_blur, form_act, link_act) = {
        let mut inner = tree.inner.borrow_mut();
        let (sem_handled, sem_blur) =
            crate::view_tree::semantics::handle_semantic_post_click(&mut inner, node_id);
        let max_depth = inner.dom.nodes().len();
        let mut btn_target = None;
        let mut href = None;
        let mut cur = Some(node_id);
        for _ in 0..max_depth {
            let Some(cid) = cur else {
                break;
            };
            let Some(node) = inner.node(cid) else {
                break;
            };
            if node.is_disabled() {
                btn_target = None;
                href = None;
                break;
            }
            if btn_target.is_none() && (node._tag == "button" || node.role == SemanticRole::Button)
            {
                btn_target = Some(cid);
            }
            if href.is_none() {
                href = inner
                    .media(cid)
                    .and_then(|m| m.link_href.clone())
                    .filter(|u| !u.is_empty());
            }
            if btn_target.is_some() && href.is_some() {
                break;
            }
            cur = node.parent;
        }
        let form_act = btn_target
            .map(|bid| trigger_button_form_action(&mut inner, bid))
            .unwrap_or_default();
        let link_act = href.map(|url| {
            inner.dom.sparse_mut().last_activated_link = Some(url.clone());
            (url, inner.dom.sparse().on_link_activate.clone())
        });
        (sem_handled, sem_blur, form_act, link_act)
    };
    if let Some(cbs) = sem_blur {
        cbs.invoke();
    }
    let mut handled = sem_handled || form_act.handled;
    form_act.invoke();
    if let Some((url, maybe_cb)) = link_act {
        handled = true;
        if let Some(cb) = maybe_cb {
            batch(|| cb(url));
        }
    }
    handled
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
    if let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&nid) {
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
