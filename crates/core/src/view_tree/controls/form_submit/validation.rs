use super::{collect_form_controls, try_submit_enclosing_form, ButtonKind, FormActionCallbacks};
use crate::view_tree::controls::format_range_value;
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::style_bridge::semantic_visibility::find_enclosing_form;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;

pub(crate) fn try_reset_enclosing_form(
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
    collect_form_controls(inner, form_id, true, &mut controls);
    let mut out = FormActionCallbacks {
        handled: true,
        ..FormActionCallbacks::default()
    };
    for cid in controls {
        reset_single_control(inner, cid, &mut out);
    }
    out.form_cb = inner.control(form_id).and_then(|c| c.on_reset.clone());
    inner.mark_dirty();
    out
}

fn reset_single_control(inner: &mut ViewTreeInner, cid: NodeId, out: &mut FormActionCallbacks) {
    let Some(role) = inner.node(cid).map(|n| n.role) else {
        return;
    };
    let cleared_invalid = if let Some(node) = inner.node_mut(cid) {
        let was = node.is_invalid();
        node.set_invalid(false);
        was
    } else {
        false
    };
    if cleared_invalid {
        crate::view_tree::sync::notify_selector_state_change(inner, cid);
    }
    let need_sync = match role {
        SemanticRole::Checkbox | SemanticRole::RadioButton => {
            let init_chk = inner
                .control(cid)
                .and_then(|c| c.initial_checked)
                .unwrap_or(false);
            let (toggled, text_changed) = if let Some(node) = inner.node_mut(cid) {
                let toggled = node.is_checked() != init_chk;
                if toggled {
                    node.set_checked(init_chk);
                }
                let text_changed =
                    crate::view_tree::controls::forms::sync_checkbox_checked_text(node, init_chk);
                (toggled, text_changed)
            } else {
                (false, false)
            };
            if toggled {
                crate::view_tree::sync::notify_selector_state_change(inner, cid);
                if let Some(cb) = inner.control(cid).and_then(|c| c.on_checked_change.clone()) {
                    out.checked_cbs.push((cb, init_chk));
                }
            }
            text_changed
        }
        SemanticRole::ComboBox => reset_combobox_node(inner, cid, out),
        _ => reset_text_node(inner, cid, role, out),
    };
    if need_sync {
        sync_node_text_context(inner, cid);
    }
}

fn reset_combobox_node(
    inner: &mut ViewTreeInner,
    cid: NodeId,
    out: &mut FormActionCallbacks,
) -> bool {
    let (init_val, next_sel_idx) = {
        let Some(ctrl) = inner.control(cid) else {
            return false;
        };
        let init_idx = ctrl
            .select_options
            .iter()
            .rposition(|(_, _, sel)| *sel)
            .unwrap_or(0);
        let val = ctrl
            .select_options
            .get(init_idx)
            .map(|(v, _, _)| v.clone())
            .or_else(|| ctrl.initial_text.clone())
            .unwrap_or_default();
        (val, (!ctrl.select_options.is_empty()).then_some(init_idx))
    };
    inner.ensure_control(cid).selected_option_idx = next_sel_idx;
    if inner.node(cid).is_none_or(|n| n.text == init_val) {
        return false;
    }
    if let Some(node) = inner.node_mut(cid) {
        node.text = init_val.clone();
        node.set_text_dirty(true);
    }
    if let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&cid) {
        ed.committed_value_on_focus = init_val.clone();
    }
    if let Some(l) = inner.listeners(cid) {
        if let Some(cb) = l.on_input.clone() {
            out.input_cbs.push((cb, init_val.clone()));
        }
        if let Some(cb) = l.on_change.clone() {
            out.change_cbs.push((cb, init_val));
        }
    }
    true
}

fn reset_text_node(
    inner: &mut ViewTreeInner,
    cid: NodeId,
    role: SemanticRole,
    out: &mut FormActionCallbacks,
) -> bool {
    let init_txt = inner
        .control(cid)
        .and_then(|c| c.initial_text.clone())
        .unwrap_or_else(|| {
            if role == SemanticRole::Slider {
                let min_v = inner.control(cid).map(|c| c.range_bounds.0).unwrap_or(0.0);
                format_range_value(min_v)
            } else {
                String::new()
            }
        });
    let mut cleared_ime = false;
    if let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&cid) {
        if !ed.ime_state.preedit.is_empty()
            || ed.ime_state.preedit_cursor.is_some()
            || ed.ime_state.pending_blur_commit.is_some()
        {
            ed.ime_state.preedit.clear();
            ed.ime_state.preedit_cursor = None;
            ed.ime_state.pending_blur_commit = None;
            cleared_ime = true;
        }
    }
    if inner.interaction.ime_target() == Some(cid) {
        inner.interaction.set_ime_target(None);
        cleared_ime = true;
    }
    if inner.node(cid).is_none_or(|n| n.text == init_txt) {
        if cleared_ime {
            if let Some(node) = inner.node_mut(cid) {
                node.set_text_dirty(true);
            }
            inner.mark_dirty();
        }
        return cleared_ime;
    }
    let char_len = init_txt.chars().count();
    if let Some(node) = inner.node_mut(cid) {
        node.text = init_txt.clone();
        node.set_text_dirty(true);
    }
    if let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&cid) {
        ed.committed_value_on_focus = init_txt.clone();
        ed.cursor_char_idx = char_len;
        ed.selection_anchor_char_idx = None;
        ed.ime_state.preedit.clear();
        ed.ime_state.preedit_cursor = None;
        ed.ime_state.pending_blur_commit = None;
        ed.preferred_x = None;
        ed.needs_caret_scroll = true;
    }
    if inner.interaction.ime_target() == Some(cid) {
        inner.interaction.set_ime_target(None);
    }
    crate::view_tree::sync::notify_selector_state_change(inner, cid);
    if let Some(cb) = inner.listeners(cid).and_then(|l| l.on_input.clone()) {
        out.input_cbs.push((cb, init_txt));
    }
    true
}

pub(crate) fn trigger_button_form_action(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
) -> FormActionCallbacks {
    let Some(node) = inner.node(node_id) else {
        return FormActionCallbacks::default();
    };
    if node.is_disabled() || node.role != SemanticRole::Button {
        return FormActionCallbacks::default();
    }
    let kind = inner
        .control(node_id)
        .map(|c| c.button_kind)
        .unwrap_or(ButtonKind::Auto);
    match kind {
        ButtonKind::Button => FormActionCallbacks::default(),
        ButtonKind::Submit | ButtonKind::Auto => try_submit_enclosing_form(inner, node_id),
        ButtonKind::Reset => try_reset_enclosing_form(inner, node_id),
    }
}

pub(crate) fn sync_select_selected_option(inner: &mut ViewTreeInner, nid: NodeId) {
    let Some((cur_text, has_dyn)) = inner
        .node(nid)
        .map(|n| (n.text.clone(), n.has_dynamic_text_binding()))
    else {
        return;
    };
    let (next_idx, assign_val) = {
        let ctrl = inner.ensure_control(nid);
        if ctrl.select_options.is_empty() {
            ctrl.selected_option_idx = None;
            return;
        }
        if !cur_text.is_empty() {
            if let Some(idx) = ctrl
                .select_options
                .iter()
                .position(|(v, _, _)| *v == cur_text)
            {
                ctrl.selected_option_idx = Some(idx);
                return;
            }
            if has_dyn {
                ctrl.selected_option_idx = None;
                return;
            }
        }
        let fb = ctrl
            .select_options
            .iter()
            .rposition(|(_, _, sel)| *sel)
            .unwrap_or(0);
        let val = ctrl.select_options[fb].0.clone();
        if ctrl.initial_text.is_none() {
            ctrl.initial_text = Some(val.clone());
        }
        (fb, (!has_dyn || cur_text.is_empty()).then_some(val))
    };
    inner.ensure_control(nid).selected_option_idx = Some(next_idx);
    if let Some(val) = assign_val {
        if let Some(node) = inner.node_mut(nid) {
            node.text = val.clone();
        }
        if let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&nid) {
            ed.committed_value_on_focus = val;
        }
    }
}
