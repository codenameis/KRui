//! Interactive form controls (`<label>`, `<input type="checkbox|radio|range">`, `:checked`, `:invalid`).

mod range_math;
pub(crate) use range_math::quantize_range_value;
pub(crate) use range_math::{
    format_range_value, parse_and_clamp_range_value, sanitize_range_bounds, CheckedCallback,
    ControlActivationCallbacks, IndicatorLayer, StringValCallback, CHECKABLE_DEFAULT_SIZE_PX,
    SLIDER_DEFAULT_HEIGHT_PX, SLIDER_DEFAULT_MIN_WIDTH_PX,
};
use range_math::{RANGE_DEFAULT_MAX, RANGE_DEFAULT_STEP};

use crate::view_tree::focus_pointer::{transition_focus, FocusTransitionCallbacks};
use crate::view_tree::form_submit::{refresh_control_validity_if_needed, step_select_option};
use crate::view_tree::select_popup::{activate_select_keyboard, step_open_select_popup};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_style::DisplayMode;

mod handlers;
pub(crate) use handlers::{
    apply_slider_pointer_at, emit_control_indicator_primitives, ControlIndicatorCtx,
};

/// Resolves the target control `NodeId` associated with a `<label>` node (via `for="..."` or first focusable descendant).
pub(crate) fn resolve_label_target_node(inner: &ViewTreeInner, label_id: NodeId) -> Option<NodeId> {
    let n = inner.node(label_id)?;
    let label_for = inner
        .control(label_id)
        .and_then(|c| c.label_for.as_deref())
        .filter(|s| !s.is_empty());
    if n._tag != "label" && label_for.is_none() {
        return None;
    }
    if let Some(target_elem_id) = label_for {
        let active_modal = crate::view_tree::controls::semantics::active_modal_dialog(inner);
        return inner
            .dom
            .nodes()
            .iter()
            .find(|c| {
                c.alive()
                    && !c.is_anchor()
                    && c.element_id.as_deref() == Some(target_elem_id)
                    && active_modal.is_none_or(|dlg| {
                        c.id == dlg
                            || crate::view_tree::controls::semantics::is_descendant_of(
                                inner, c.id, dlg,
                            )
                    })
            })
            .map(|c| c.id);
    }
    find_first_focusable_descendant(inner, label_id)
        .filter(|&id| crate::view_tree::controls::semantics::is_node_within_active_modal(inner, id))
}

fn find_first_focusable_descendant(inner: &ViewTreeInner, root_id: NodeId) -> Option<NodeId> {
    let n = inner.node(root_id)?;
    for &cid in &n.children {
        if let Some(cn) = inner.node(cid) {
            if !cn.is_anchor() && cn.role.is_focusable() {
                return Some(cid);
            }
            if let Some(found) = find_first_focusable_descendant(inner, cid) {
                return Some(found);
            }
        }
    }
    None
}

struct RadioPeerFilter<'a> {
    group_name: Option<&'a str>,
    fallback_parent: Option<NodeId>,
    form_id: Option<NodeId>,
    visible_only: bool,
}

pub(crate) fn collect_radio_group_peers(
    inner: &ViewTreeInner,
    radio_id: NodeId,
    visible_only: bool,
) -> Vec<NodeId> {
    let Some(target) = inner.node(radio_id) else {
        return Vec::new();
    };
    let group_name = inner
        .control(radio_id)
        .and_then(|c| c.control_name.clone())
        .filter(|s| !s.is_empty());
    let filter = RadioPeerFilter {
        group_name: group_name.as_deref(),
        fallback_parent: target.parent,
        form_id: crate::view_tree::form_submit::find_enclosing_form(inner, radio_id),
        visible_only,
    };
    let mut order = Vec::new();
    for &root_id in inner.dom.roots() {
        collect_radio_peers_recursive(inner, root_id, &filter, &mut order);
    }
    order
}

fn collect_radio_peers_recursive(
    inner: &ViewTreeInner,
    node_id: NodeId,
    filter: &RadioPeerFilter<'_>,
    out: &mut Vec<NodeId>,
) {
    let Some(n) = inner.node(node_id) else {
        return;
    };
    if n.is_anchor()
        || (filter.visible_only
            && (n.style.layout.display == DisplayMode::None
                || crate::view_tree::controls::semantics::is_node_semantically_hidden(
                    inner, node_id,
                )))
    {
        return;
    }
    if n.role == SemanticRole::RadioButton {
        let peer_name = inner
            .control(node_id)
            .and_then(|c| c.control_name.as_deref());
        let same_form =
            crate::view_tree::form_submit::find_enclosing_form(inner, node_id) == filter.form_id;
        let same_group = same_form
            && match filter.group_name {
                Some(g) => peer_name == Some(g),
                None => peer_name.unwrap_or("").is_empty() && n.parent == filter.fallback_parent,
            };
        if same_group {
            out.push(node_id);
        }
    }
    for &cid in &n.children {
        collect_radio_peers_recursive(inner, cid, filter, out);
    }
}

pub(crate) fn select_radio_in_group(
    inner: &mut ViewTreeInner,
    radio_id: NodeId,
) -> Vec<CheckedCallback> {
    let peers = collect_radio_group_peers(inner, radio_id, false);
    let mut cbs = Vec::new();
    for &pid in &peers {
        let should_check = pid == radio_id;
        let mut toggled = false;
        if let Some(peer) = inner.node_mut(pid) {
            if peer.is_checked() != should_check {
                peer.set_checked(should_check);
                toggled = true;
            }
        }
        if toggled {
            if let Some(cb) = inner.control(pid).and_then(|c| c.on_checked_change.clone()) {
                cbs.push((cb, should_check));
            }
            crate::view_tree::sync::notify_selector_state_change(inner, pid);
        }
    }
    for pid in peers {
        refresh_control_validity_if_needed(inner, pid);
    }
    inner.mark_dirty();
    cbs
}

pub(crate) fn activate_control_node(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
) -> Option<ControlActivationCallbacks> {
    let target_id = resolve_label_target_node(inner, node_id).unwrap_or(node_id);
    let role = inner.node(target_id).filter(|n| !n.is_disabled())?.role;
    match role {
        SemanticRole::Checkbox => activate_checkbox_node(inner, target_id),
        SemanticRole::RadioButton => activate_radio_node(inner, target_id),
        SemanticRole::ComboBox => activate_select_keyboard(inner, target_id),
        _ => None,
    }
}

fn activate_checkbox_node(
    inner: &mut ViewTreeInner,
    target_id: NodeId,
) -> Option<ControlActivationCallbacks> {
    let (checked, val_str) = {
        let node = inner.node_mut(target_id)?;
        let next = !node.is_checked();
        node.set_checked(next);
        let vs = if next { "true" } else { "false" }.to_string();
        if node.text.is_empty() || node.text == "true" || node.text == "false" {
            node.text = vs.clone();
        }
        (next, vs)
    };
    let checked_cbs = inner
        .control(target_id)
        .and_then(|c| c.on_checked_change.clone())
        .into_iter()
        .map(|cb| (cb, checked))
        .collect();
    let (input_cb, change_cb) = extract_input_change_cbs(inner, target_id, &val_str);
    refresh_control_validity_if_needed(inner, target_id);
    crate::view_tree::sync::notify_selector_state_change(inner, target_id);
    inner.mark_dirty();
    Some(ControlActivationCallbacks {
        focus_cbs: FocusTransitionCallbacks::default(),
        checked_cbs,
        input_cb,
        change_cb,
    })
}

fn activate_radio_node(
    inner: &mut ViewTreeInner,
    target_id: NodeId,
) -> Option<ControlActivationCallbacks> {
    let was_checked = inner.node(target_id)?.is_checked();
    let checked_cbs = select_radio_in_group(inner, target_id);
    if was_checked {
        return Some(ControlActivationCallbacks {
            checked_cbs,
            ..ControlActivationCallbacks::default()
        });
    }
    let val_str = {
        let node = inner.node(target_id)?;
        if node.text.is_empty() {
            "on".to_string()
        } else {
            node.text.clone()
        }
    };
    let (input_cb, change_cb) = extract_input_change_cbs(inner, target_id, &val_str);
    Some(ControlActivationCallbacks {
        focus_cbs: FocusTransitionCallbacks::default(),
        checked_cbs,
        input_cb,
        change_cb,
    })
}

pub(super) fn extract_input_change_cbs(
    inner: &ViewTreeInner,
    nid: NodeId,
    val_str: &str,
) -> (Option<StringValCallback>, Option<StringValCallback>) {
    inner
        .listeners(nid)
        .map(|l| {
            (
                l.on_input.clone().map(|cb| (cb, val_str.to_string())),
                l.on_change.clone().map(|cb| (cb, val_str.to_string())),
            )
        })
        .unwrap_or((None, None))
}

pub(crate) fn step_focused_control(
    inner: &mut ViewTreeInner,
    dir: i32,
    to_bound: Option<bool>,
) -> Option<ControlActivationCallbacks> {
    let focused_nid = inner
        .a11y_engine
        .focused_id()
        .and_then(|ak| NodeId::try_from(ak).ok())?;
    let role = inner.node(focused_nid).filter(|n| !n.is_disabled())?.role;
    match role {
        SemanticRole::Slider => step_slider_control(inner, focused_nid, dir, to_bound),
        SemanticRole::ComboBox => {
            if step_open_select_popup(inner, focused_nid, dir, to_bound) {
                Some(ControlActivationCallbacks::default())
            } else {
                step_select_option(inner, focused_nid, dir, to_bound)
            }
        }
        SemanticRole::RadioButton if dir != 0 => step_radio_group_focus(inner, focused_nid, dir),
        _ => None,
    }
}

fn step_slider_control(
    inner: &mut ViewTreeInner,
    focused_nid: NodeId,
    dir: i32,
    to_bound: Option<bool>,
) -> Option<ControlActivationCallbacks> {
    let bounds = sanitize_range_bounds(
        inner
            .control(focused_nid)
            .map(|c| c.range_bounds)
            .unwrap_or((0.0, RANGE_DEFAULT_MAX, RANGE_DEFAULT_STEP)),
    );
    let cur = parse_and_clamp_range_value(&inner.node(focused_nid)?.text, bounds);
    let slider_dir = if dir == 1 || dir == -2 { 1.0 } else { -1.0 };
    let next = match to_bound {
        Some(false) => bounds.0,
        Some(true) => bounds.1,
        None => quantize_range_value(cur + slider_dir * bounds.2, bounds),
    };
    let next_str = format_range_value(next);
    if inner.node(focused_nid).is_some_and(|n| n.text == next_str) {
        return Some(ControlActivationCallbacks::default());
    }
    if let Some(node) = inner.node_mut(focused_nid) {
        node.text = next_str.clone();
    }
    if let Some(ed) = inner.dom.text_edit_mut(focused_nid) {
        ed.committed_value_on_focus = next_str.clone();
    }
    let (input_cb, change_cb) = extract_input_change_cbs(inner, focused_nid, &next_str);
    inner.mark_dirty();
    Some(ControlActivationCallbacks {
        focus_cbs: FocusTransitionCallbacks::default(),
        checked_cbs: Vec::new(),
        input_cb,
        change_cb,
    })
}

fn step_radio_group_focus(
    inner: &mut ViewTreeInner,
    focused_nid: NodeId,
    dir: i32,
) -> Option<ControlActivationCallbacks> {
    let peers: Vec<NodeId> = collect_radio_group_peers(inner, focused_nid, true)
        .into_iter()
        .filter(|&pid| {
            inner.node(pid).is_some_and(|n| !n.is_disabled())
                && crate::view_tree::controls::semantics::is_node_within_active_modal(inner, pid)
        })
        .collect();
    if peers.is_empty() {
        return None;
    }
    let cur_pos = peers.iter().position(|&p| p == focused_nid).unwrap_or(0) as isize;
    let step = if dir > 0 { 1 } else { -1 };
    let next_id = peers[(cur_pos + step).rem_euclid(peers.len() as isize) as usize];
    let focus_cbs = transition_focus(inner, Some(next_id));
    let mut act = activate_control_node(inner, next_id).unwrap_or_default();
    act.focus_cbs = focus_cbs;
    Some(act)
}

#[cfg(test)]
mod tests {
    use super::range_math::{emit_slider_primitives, SliderEmitSpec};
    use super::*;
    use crate::scene::{DrawPrimitive, PaintScene};
    use crate::view_tree::clip_shape::ClipState;
    use crate::view_tree::ViewTree;
    use krui_layout::LayoutRect;
    use krui_style::{Affine2, CompiledStyle};
    use krui_style::{Color, PaintStyle};

    #[test]
    fn slider_non_finite_bounds_stay_consistent_between_quantize_and_paint() {
        let clean = sanitize_range_bounds((f32::NAN, f32::INFINITY, f32::NAN));
        assert_eq!(clean, (0.0, RANGE_DEFAULT_MAX, RANGE_DEFAULT_STEP));

        let mut scene = PaintScene::new(200, 24, Color::TRANSPARENT);
        let rect = LayoutRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 24.0,
        };
        emit_slider_primitives(
            SliderEmitSpec {
                text: "50",
                bounds: (f32::NAN, f32::INFINITY, f32::NAN),
                world_rect: rect,
                layer: IndicatorLayer {
                    clip: ClipState::NONE,
                    transform: Affine2::IDENTITY,
                    opacity: 1.0,
                },
                paint: &PaintStyle::default(),
            },
            &mut scene,
        );
        assert_eq!(scene.primitives.len(), 3);
        let fill_w = match &scene.primitives[1] {
            DrawPrimitive::StyledBox { rect, .. } => rect.width,
            other => panic!("expected StyledBox fill primitive, got {other:?}"),
        };
        assert!(fill_w.is_finite() && fill_w > 10.0);

        let mut tree = ViewTree::new();
        let nid = tree.create_compiled_node(
            None,
            "input",
            crate::view_tree::ElementAttrs::default(),
            CompiledStyle::default(),
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.inner.borrow_mut().node_mut(nid).unwrap().text = "50".to_string();
        tree.set_range_bounds(nid, f32::NEG_INFINITY, f32::NAN, f32::NAN);
        let inner = tree.inner.borrow();
        let node = inner.node(nid).unwrap();
        assert_eq!(node.text, "50");
        assert_eq!(
            inner.control(nid).unwrap().range_bounds,
            (0.0, RANGE_DEFAULT_MAX, RANGE_DEFAULT_STEP)
        );
    }
}
