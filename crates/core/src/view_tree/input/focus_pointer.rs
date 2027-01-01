//! Pointer press, capture, move, drag, release, and selection-ownership routing.

mod press;
pub(crate) use self::press::set_focus_to_node_inner;
use crate::view_tree::controls::{
    ControlActivationCallbacks, SliderUpdateMode, apply_slider_pointer_at,
    resolve_label_target_node,
};
use crate::view_tree::focus_transition::{FocusTransitionCallbacks, transition_focus_with_origin};
use crate::view_tree::hit_test::hit_test_interactive_node;
use crate::view_tree::key_routing::Mods;
use crate::view_tree::node::{FocusOrigin, is_node_text_selectable};
use crate::view_tree::pointer_events::{
    PointerButton, PointerEvent, PointerEventMeta, build_pointer_event_for_node,
};
use crate::view_tree::select_popup::{
    close_select_popup, commit_select_option_index, hit_select_popup_row,
};
use crate::view_tree::style_bridge::world_geom::effective_node_world_matrix_and_rect;
use crate::view_tree::text_selection_granularity::{
    ClickSelectionBehavior, ClickSelectionRequest, SelectionGranularity,
    apply_click_selection_from_local_coords,
};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_style::UserSelect;
use std::rc::Rc;

pub(crate) type PointerCallback = (Rc<dyn Fn(PointerEvent)>, PointerEvent);

fn resolve_focus_target_flags(
    inner: &ViewTreeInner,
    focus_nid: NodeId,
) -> (bool, bool, bool, bool, bool, bool) {
    let has_focus_cb = inner
        .listeners(focus_nid)
        .is_some_and(|l| l.on_focus.is_some() || l.on_blur.is_some());
    let has_tabindex = inner
        .control(focus_nid)
        .is_some_and(|c| c.tabindex.is_some());
    inner
        .node(focus_nid)
        .map(|n| {
            (
                is_node_text_selectable(n),
                n.role.is_focusable() || has_tabindex || has_focus_cb,
                n.role.is_text_editable(),
                n.role == SemanticRole::Slider,
                n.style.paint.user_select == UserSelect::All,
                n.is_disabled(),
            )
        })
        .unwrap_or((false, false, false, false, false, true))
}

pub(crate) fn apply_pointer_down_at_opts(
    inner: &mut ViewTreeInner,
    x: f32,
    y: f32,
    mods: Mods,
    timestamp_ms: Option<u64>,
) -> (
    FocusTransitionCallbacks,
    Option<ControlActivationCallbacks>,
    Option<PointerCallback>,
    bool,
) {
    if !(x.is_finite() && y.is_finite()) {
        return (FocusTransitionCallbacks::default(), None, None, false);
    }
    inner.interaction.set_last_pointer_pos(Some((x, y)));
    if inner.style.is_stylo_dirty() {
        crate::view_tree::sync::flush_pending_restyle(inner);
    }
    if let Some((select_id, row_opt)) = hit_select_popup_row(inner, x, y) {
        if let Some(old_press) = inner.interaction.take_pressed_node() {
            crate::view_tree::sync::notify_selector_state_change(inner, old_press);
        }
        inner.interaction.clear_pointer_capture_state();
        let row_act = row_opt.and_then(|idx| commit_select_option_index(inner, select_id, idx));
        return (FocusTransitionCallbacks::default(), row_act, None, true);
    }
    let hit = hit_test_interactive_node(inner, x, y);
    let (dismissed_popover, pop_blur) =
        crate::view_tree::semantics::dismiss_light_popovers_on_pointer_down(inner, hit);
    let target_hit = hit.map(|nid| resolve_label_target_node(inner, nid).unwrap_or(nid));
    let dismissed_popup = if inner
        .interaction
        .select_popup()
        .is_some_and(|p| Some(p.select_id) != target_hit)
    {
        close_select_popup(inner)
    } else {
        false
    } || dismissed_popover;
    let preserve_shift = if mods.shift() {
        target_hit.filter(|&tid| inner.interaction.selection_owner() == Some(tid))
    } else {
        None
    };
    inner.clear_other_text_selections(preserve_shift);
    inner.interaction.set_selecting_node(None);
    let Some(nid) = hit else {
        let had_sel = inner.interaction.take_selection_owner().is_some();
        inner.interaction.set_tab_anchor_node(None);
        inner.interaction.clear_pointer_capture_state();
        inner
            .interaction
            .set_selection_granularity(SelectionGranularity::Char);
        let _ = inner.interaction.record_click(None, x, y, timestamp_ms);
        let old_press = inner.interaction.take_pressed_node();
        if let Some(pid) = old_press {
            crate::view_tree::sync::notify_selector_state_change(inner, pid);
        }
        let had = inner.a11y_engine.focused_id().is_some()
            || old_press.is_some()
            || dismissed_popup
            || had_sel;
        let focus_cbs = transition_focus_with_origin(inner, None, FocusOrigin::Pointer);
        let focus_cbs = match pop_blur {
            Some(b) => b.merge(focus_cbs),
            None => focus_cbs,
        };
        inner.mark_dirty();
        return (focus_cbs, None, None, had);
    };
    let (focus_cbs, ctrl_act, ptr_cb, changed) =
        apply_hit_pointer_down_opts(inner, nid, x, y, mods, timestamp_ms);
    let focus_cbs = match pop_blur {
        Some(b) => b.merge(focus_cbs),
        None => focus_cbs,
    };
    (focus_cbs, ctrl_act, ptr_cb, changed)
}

type PointerDownPrep = (
    FocusTransitionCallbacks,
    Option<ControlActivationCallbacks>,
    Option<PointerCallback>,
    bool,
);

pub(super) fn notify_pressed_pair(
    inner: &mut ViewTreeInner,
    prev: Option<NodeId>,
    next: Option<NodeId>,
) {
    for id_opt in crate::view_tree::semantics::collect_press_notification_pair(inner, prev)
        .into_iter()
        .chain(crate::view_tree::semantics::collect_press_notification_pair(inner, next))
        .flatten()
    {
        crate::view_tree::sync::notify_selector_state_change(inner, id_opt);
    }
}

pub(super) fn take_pointer_up_callback(
    inner: &ViewTreeInner,
    target: Option<NodeId>,
    (x, y): (f32, f32),
    mods: Mods,
) -> Option<PointerCallback> {
    target
        .filter(|&nid| inner.node(nid).is_some_and(|n| !n.is_disabled()))
        .and_then(|nid| {
            let ev = build_pointer_event_for_node(
                inner,
                nid,
                (x, y),
                (0.0, 0.0),
                PointerEventMeta {
                    button: PointerButton::Primary,
                    click_count: 1,
                    mods,
                },
            );
            inner
                .listeners(nid)?
                .on_pointer_up
                .clone()
                .map(|cb| (cb, ev))
        })
}

fn apply_hit_pointer_down_opts(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    x: f32,
    y: f32,
    mods: Mods,
    timestamp_ms: Option<u64>,
) -> PointerDownPrep {
    let label_target = resolve_label_target_node(inner, nid);
    let focus_nid = label_target.unwrap_or(nid);
    let Some(is_disabled) = inner.node(nid).map(|n| n.is_disabled()) else {
        return (FocusTransitionCallbacks::default(), None, None, false);
    };
    let ptr_down_cb = (!is_disabled)
        .then(|| inner.listeners(nid)?.on_pointer_down.clone())
        .flatten();
    let (selectable, is_focusable, is_inp, is_slider, sel_all, target_disabled) =
        resolve_focus_target_flags(inner, focus_nid);
    let active_target = !is_disabled && !target_disabled;
    let same_owner_for_shift = mods.shift() && inner.interaction.selection_owner() == Some(nid);
    let old_press = inner.interaction.pressed_node();
    let next_press = (!is_disabled).then_some(nid);
    inner.interaction.set_pressed_node(next_press);
    if old_press != next_press {
        notify_pressed_pair(inner, old_press, next_press);
    }
    if !is_disabled {
        crate::view_tree::pointer_vars::latch_pointer_down_ancestors(inner, nid, x, y);
    }
    inner
        .interaction
        .set_pointer_capture((!is_disabled).then_some(nid));
    inner.interaction.set_pointer_inside_captured(!is_disabled);
    let click_count = if !is_disabled {
        inner
            .interaction
            .record_click(Some(nid), x, y, timestamp_ms)
    } else {
        1
    };
    let new_focus = (is_focusable && active_target).then(|| {
        let _ = inner.interaction.set_caret_visible(true);
        focus_nid
    });
    let focus_cbs = transition_focus_with_origin(inner, new_focus, FocusOrigin::Pointer);
    inner.apply_pointer_selection_ownership(focus_nid, selectable && active_target, new_focus);
    let slider_act =
        if label_target.is_none() && !is_disabled && (is_slider || is_inp || selectable) {
            let behavior = if !selectable {
                ClickSelectionBehavior::CaretOnly
            } else if sel_all {
                ClickSelectionBehavior::SelectAllOnSingleClick
            } else {
                ClickSelectionBehavior::Selectable
            };
            apply_hit_local_pointer_down(
                inner,
                nid,
                PointerDownHitCtx {
                    pos: (x, y),
                    is_slider,
                    behavior,
                    preserve_shift: same_owner_for_shift,
                    click_count,
                },
            )
        } else {
            None
        };
    let ptr_down_ev = ptr_down_cb.as_ref().map(|_| {
        build_pointer_event_for_node(
            inner,
            nid,
            (x, y),
            (0.0, 0.0),
            PointerEventMeta {
                button: PointerButton::Primary,
                click_count,
                mods,
            },
        )
    });
    inner.mark_dirty();
    (focus_cbs, slider_act, ptr_down_cb.zip(ptr_down_ev), true)
}

struct PointerDownHitCtx {
    pos: (f32, f32),
    is_slider: bool,
    behavior: ClickSelectionBehavior,
    preserve_shift: bool,
    click_count: u8,
}

fn apply_hit_local_pointer_down(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    ctx: PointerDownHitCtx,
) -> Option<ControlActivationCallbacks> {
    let (aff, rect) = effective_node_world_matrix_and_rect(inner, nid);
    let (lx, ly) = aff.inverse()?.transform_point(ctx.pos.0, ctx.pos.1);
    if ctx.is_slider {
        let act = apply_slider_pointer_at(inner, nid, lx, rect, SliderUpdateMode::DragInputOnly);
        inner.interaction.set_selecting_node(Some(nid));
        return act;
    }
    apply_click_selection_from_local_coords(
        inner,
        nid,
        ClickSelectionRequest {
            local_xy: (lx, ly),
            local_rect: rect,
            behavior: ctx.behavior,
            preserve_shift: ctx.preserve_shift,
            click_count: ctx.click_count,
        },
    );
    None
}

/// Returns `true` when the hovered node or any ancestor carries a tooltip `title="..."`.
pub(crate) fn has_active_hover_tooltip_target(inner: &ViewTreeInner) -> bool {
    !inner.interaction.has_select_popup()
        && inner.interaction.pressed_node().is_none()
        && find_hovered_title_anchor(inner).is_some()
}

pub(crate) fn find_hovered_title_anchor(inner: &ViewTreeInner) -> Option<(NodeId, String)> {
    let mut cur = inner.interaction.hovered_node();
    while let Some(nid) = cur {
        if let Some(title) = inner
            .control(nid)
            .and_then(|c| c.title.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some((nid, title.to_string()));
        }
        cur = inner.node(nid).and_then(|n| n.parent);
    }
    None
}
