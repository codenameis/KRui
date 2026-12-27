//! Scrollbar pointer dragging, wheel scroll chaining, keyboard scroll, and `ViewTree` scroll API.

use super::{
    compute_scrollbar_geometry, compute_textarea_max_scroll_y, ScrollCallback,
    KEYBOARD_SCROLL_LINE_STEP_PX, KEYBOARD_SCROLL_PAGE_FRACTION,
};
use crate::view_tree::hit_test::{hit_test_any_node, hit_test_scrollable_node};
use crate::view_tree::node::ClickTarget;
use crate::view_tree::select_popup::try_handle_select_popup_scroll;
use crate::view_tree::style_bridge::world_geom::effective_node_world_matrix_and_rect;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::batch;
use krui_style::{DisplayMode, ScrollbarWidth};

pub(crate) fn try_start_scrollbar_pointer_down(
    inner: &mut ViewTreeInner,
    x: f32,
    y: f32,
) -> Option<Option<ScrollCallback>> {
    let nid = hit_test_scrollable_node(inner, x, y)?;
    let (aff, rect) = effective_node_world_matrix_and_rect(inner, nid);
    let (lx, ly) = aff.inverse()?.transform_point(x, y);
    let (scroll_y, max_scroll_y) = inner
        .scroll(nid)
        .map(|s| (s.scroll_y, s.cached_max_scroll_y))?;
    let sw = inner
        .node(nid)
        .map_or(ScrollbarWidth::Auto, |n| n.style.layout.scrollbar_width);
    let geom = compute_scrollbar_geometry(rect, scroll_y, max_scroll_y, sw)?;
    if !geom.hit_track_rect.contains(lx, ly) {
        return None;
    }
    if geom.hit_thumb_rect.contains(lx, ly) {
        let grab = (ly - geom.thumb_rect.y).clamp(0.0, geom.thumb_rect.height);
        inner.interaction.set_scrollbar_drag(Some((nid, grab)));
        return Some(None);
    }
    let grab = geom.thumb_rect.height * 0.5;
    let ratio = ((ly - geom.track_top - grab) / geom.movable_track_height.max(1.0)).clamp(0.0, 1.0);
    let new_scroll = (ratio * geom.max_scroll_y).clamp(0.0, geom.max_scroll_y);
    inner.interaction.set_scrollbar_drag(Some((nid, grab)));
    let mut scroll_delta = 0.0_f32;
    {
        let sc = inner.ensure_scroll(nid);
        if (sc.scroll_y - new_scroll).abs() > 0.01 {
            scroll_delta = new_scroll - sc.scroll_y;
            sc.scroll_y = new_scroll;
        }
    }
    if scroll_delta.abs() > 0.01 {
        inner.mark_scroll_dirty(nid, 0.0, scroll_delta);
        Some(inner.listeners(nid).and_then(|l| l.on_scroll.clone()))
    } else {
        Some(None)
    }
}

pub(crate) fn apply_scrollbar_pointer_drag(
    inner: &mut ViewTreeInner,
    x: f32,
    y: f32,
) -> Option<(Option<ScrollCallback>, bool)> {
    let (nid, grab) = inner.interaction.scrollbar_drag()?;
    let (aff, rect) = effective_node_world_matrix_and_rect(inner, nid);
    let (_lx, ly) = aff.inverse()?.transform_point(x, y);
    let (scroll_y, max_scroll_y) = inner
        .scroll(nid)
        .map(|s| (s.scroll_y, s.cached_max_scroll_y))?;
    let sw = inner
        .node(nid)
        .map_or(ScrollbarWidth::Auto, |n| n.style.layout.scrollbar_width);
    let geom = compute_scrollbar_geometry(rect, scroll_y, max_scroll_y, sw)?;
    let ratio = ((ly - geom.track_top - grab) / geom.movable_track_height.max(1.0)).clamp(0.0, 1.0);
    let new_scroll = (ratio * geom.max_scroll_y).clamp(0.0, geom.max_scroll_y);
    let mut scroll_delta = 0.0_f32;
    {
        let sc = inner.ensure_scroll(nid);
        if (sc.scroll_y - new_scroll).abs() > 0.01 {
            scroll_delta = new_scroll - sc.scroll_y;
            sc.scroll_y = new_scroll;
        }
    }
    if scroll_delta.abs() > 0.01 {
        inner.mark_scroll_dirty(nid, 0.0, scroll_delta);
        let cb = inner.listeners(nid).and_then(|l| l.on_scroll.clone());
        Some((cb, true))
    } else {
        Some((None, false))
    }
}

fn find_scrollable_ancestor_or_default(inner: &ViewTreeInner) -> Option<NodeId> {
    let modal = crate::view_tree::controls::semantics::active_modal_dialog(inner);
    let check_chain = |start: Option<NodeId>| -> Option<NodeId> {
        let mut cur = start;
        while let Some(nid) = cur {
            if modal.is_some()
                && !crate::view_tree::controls::semantics::is_node_within_active_modal(inner, nid)
            {
                return None;
            }
            let n = inner.node(nid)?;
            let is_scroll = n.style.layout.is_scroll_container();
            let max_y = inner
                .scroll(nid)
                .map(|s| s.cached_max_scroll_y)
                .unwrap_or(0.0);
            if is_scroll && max_y > 0.0 {
                return Some(nid);
            }
            cur = n.parent;
        }
        None
    };
    let focused_nid = inner
        .a11y_engine
        .focused_id()
        .and_then(|id| NodeId::try_from(id).ok());
    if let Some(found) =
        check_chain(focused_nid).or_else(|| check_chain(inner.interaction.hovered_node()))
    {
        return Some(found);
    }
    let mut stack: Vec<NodeId> = if let Some(dlg_id) = modal {
        vec![dlg_id]
    } else {
        inner.dom.roots().iter().rev().copied().collect()
    };
    while let Some(nid) = stack.pop() {
        let Some(n) = inner.node(nid) else {
            continue;
        };
        if n.style.layout.display == DisplayMode::None
            || crate::view_tree::controls::semantics::is_node_semantically_hidden(inner, nid)
        {
            continue;
        }
        let is_scroll = n.style.layout.is_scroll_container();
        let max_y = inner
            .scroll(nid)
            .map(|s| s.cached_max_scroll_y)
            .unwrap_or(0.0);
        if !n.is_anchor() && is_scroll && max_y > 0.0 {
            return Some(nid);
        }
        for &cid in n.children.iter().rev() {
            stack.push(cid);
        }
    }
    None
}

fn apply_scroll_step_on_node(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    remaining_delta: &mut f32,
) -> bool {
    let Some((role, is_disabled, is_scroll)) = inner.node(nid).map(|n| {
        (
            n.role,
            n.is_disabled(),
            n.style.layout.is_scroll_container(),
        )
    }) else {
        return false;
    };
    if role == SemanticRole::MultilineTextInput && !is_disabled {
        let max_scroll = compute_textarea_max_scroll_y(inner, nid);
        if max_scroll <= 0.0 {
            return false;
        }
        let ed = inner.ensure_text_edit(nid);
        let old_scroll = ed.scroll_y.clamp(0.0, max_scroll);
        let next_scroll = (old_scroll - *remaining_delta).clamp(0.0, max_scroll);
        let applied = next_scroll - old_scroll;
        if applied.abs() > 0.01 {
            ed.scroll_y = next_scroll;
            ed.needs_caret_scroll = false;
            *remaining_delta += applied;
            inner.mark_node_structure_dirty(nid);
            return true;
        }
        return false;
    }
    if is_scroll {
        let max_scroll = inner
            .scroll(nid)
            .map(|s| s.cached_max_scroll_y)
            .unwrap_or(0.0);
        if max_scroll <= 0.0 {
            return false;
        }
        let sc = inner.ensure_scroll(nid);
        let old_scroll = sc.scroll_y.clamp(0.0, max_scroll);
        let next_scroll = (old_scroll - *remaining_delta).clamp(0.0, max_scroll);
        let applied = next_scroll - old_scroll;
        if applied.abs() > 0.01 {
            sc.scroll_y = next_scroll;
            *remaining_delta += applied;
            inner.mark_scroll_dirty(nid, 0.0, applied);
            return true;
        }
    }
    false
}

fn apply_scroll_x_step_on_node(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    remaining_dx: &mut f32,
) -> bool {
    if !inner
        .node(nid)
        .is_some_and(|n| n.style.layout.is_scroll_container())
    {
        return false;
    }
    let max_scroll = inner
        .scroll(nid)
        .map(|s| s.cached_max_scroll_x)
        .unwrap_or(0.0);
    if max_scroll <= 0.0 {
        return false;
    }
    let sc = inner.ensure_scroll(nid);
    let old_scroll = sc.scroll_x.clamp(0.0, max_scroll);
    let next_scroll = (old_scroll - *remaining_dx).clamp(0.0, max_scroll);
    let applied = next_scroll - old_scroll;
    if applied.abs() > 0.01 {
        sc.scroll_x = next_scroll;
        *remaining_dx += applied;
        inner.mark_scroll_dirty(nid, applied, 0.0);
        return true;
    }
    false
}

#[derive(Clone, Copy)]
enum KeyboardScrollStep {
    PageDown,
    PageUp,
    LineDown,
    LineUp,
}

impl KeyboardScrollStep {
    fn is_page(self) -> bool {
        matches!(self, Self::PageDown | Self::PageUp)
    }

    fn is_down(self) -> bool {
        matches!(self, Self::PageDown | Self::LineDown)
    }
}

impl ViewTree {
    /// Attaches a scroll callback (`onscroll`) to `node_id`.
    pub fn set_on_scroll(&mut self, node_id: NodeId, callback: impl ClickTarget) {
        let cb = callback.into_click_fn();
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            inner.ensure_listeners(node_id).on_scroll = Some(cb);
        }
    }

    /// Returns the current vertical scroll offset (`scroll_y` in logical px) of `node_id`.
    pub fn scroll_offset_y(&self, node_id: NodeId) -> Option<f32> {
        let inner = self.inner.borrow();
        let node = inner.node(node_id)?;
        if node.role == SemanticRole::MultilineTextInput {
            Some(inner.text_edit(node_id).map(|e| e.scroll_y).unwrap_or(0.0))
        } else {
            Some(inner.scroll(node_id).map(|s| s.scroll_y).unwrap_or(0.0))
        }
    }

    /// Dispatches mouse wheel scrolling (`delta_y` in pixels) with ancestor scroll chaining:
    /// checks any open Top-Layer `<select>` popup first, then walks from the deepest hit node up
    /// its ancestor chain passing unconsumed wheel delta to outer scroll containers.
    pub fn dispatch_scroll(&mut self, x: f32, y: f32, delta_y: f32) -> bool {
        self.inner
            .borrow_mut()
            .interaction
            .touch_mut()
            .cancel_fling();
        self.dispatch_scroll_internal(x, y, delta_y)
    }

    pub(crate) fn dispatch_scroll_internal(&mut self, x: f32, y: f32, delta_y: f32) -> bool {
        self.dispatch_scroll_2d_internal(x, y, 0.0, delta_y)
    }

    pub(crate) fn dispatch_scroll_2d_internal(
        &mut self,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
    ) -> bool {
        let dx_valid = delta_x.is_finite() && delta_x.abs() > 0.001;
        let dy_valid = delta_y.is_finite() && delta_y.abs() > 0.001;
        if !dx_valid && !dy_valid {
            return false;
        }
        let (scroll_cbs, changed) = {
            let mut inner = self.inner.borrow_mut();
            if dy_valid {
                if let Some(popup_handled) =
                    try_handle_select_popup_scroll(&mut inner, x, y, delta_y)
                {
                    return popup_handled;
                }
            }
            let modal = crate::view_tree::semantics::active_modal_dialog(&inner);
            let mut cur =
                hit_test_any_node(&inner, x, y).or_else(|| hit_test_scrollable_node(&inner, x, y));
            if let (Some(_), Some(start)) = (modal, cur) {
                if !crate::view_tree::semantics::is_node_within_active_modal(&inner, start) {
                    return false;
                }
            }
            let mut rem_x = if dx_valid { delta_x } else { 0.0 };
            let mut rem_y = if dy_valid { delta_y } else { 0.0 };
            let mut cbs = Vec::new();
            let mut any_changed = false;
            while let Some(nid) = cur {
                if rem_x.abs() <= 0.01 && rem_y.abs() <= 0.01 {
                    break;
                }
                let moved_y =
                    rem_y.abs() > 0.01 && apply_scroll_step_on_node(&mut inner, nid, &mut rem_y);
                let moved_x =
                    rem_x.abs() > 0.01 && apply_scroll_x_step_on_node(&mut inner, nid, &mut rem_x);
                if moved_y || moved_x {
                    any_changed = true;
                    if let Some(cb) = inner.listeners(nid).and_then(|l| l.on_scroll.clone()) {
                        cbs.push(cb);
                    }
                }
                if modal == Some(nid) {
                    break;
                }
                cur = inner.node(nid).and_then(|n| n.parent);
            }
            if any_changed && !inner.is_paint_dirty() {
                inner.mark_dirty();
            }
            (cbs, any_changed)
        };
        for cb in scroll_cbs {
            batch(|| cb());
        }
        changed
    }

    fn apply_keyboard_scroll_by(&mut self, step_kind: KeyboardScrollStep) -> bool {
        let (scroll_cb, changed) = {
            let mut inner = self.inner.borrow_mut();
            let Some(nid) = find_scrollable_ancestor_or_default(&inner) else {
                return false;
            };
            let Some(rect_h) = inner.node(nid).map(|n| n.world_rect.height) else {
                return false;
            };
            let step = if step_kind.is_page() {
                (rect_h * KEYBOARD_SCROLL_PAGE_FRACTION).max(KEYBOARD_SCROLL_LINE_STEP_PX)
            } else {
                KEYBOARD_SCROLL_LINE_STEP_PX
            };
            let signed_delta = if step_kind.is_down() { step } else { -step };
            let mut scroll_delta = 0.0_f32;
            {
                let sc = inner.ensure_scroll(nid);
                let next_scroll = (sc.scroll_y + signed_delta).clamp(0.0, sc.cached_max_scroll_y);
                if (sc.scroll_y - next_scroll).abs() > 0.01 {
                    scroll_delta = next_scroll - sc.scroll_y;
                    sc.scroll_y = next_scroll;
                }
            }
            if scroll_delta.abs() > 0.01 {
                inner.mark_scroll_dirty(nid, 0.0, scroll_delta);
                (inner.listeners(nid).and_then(|l| l.on_scroll.clone()), true)
            } else {
                (None, false)
            }
        };
        if let Some(cb) = scroll_cb {
            batch(|| cb());
        }
        changed
    }

    /// Scrolls the active scroll container down by one page (`PageDown`) without moving keyboard focus.
    pub fn dispatch_page_down(&mut self) -> bool {
        self.apply_keyboard_scroll_by(KeyboardScrollStep::PageDown)
    }

    /// Scrolls the active scroll container up by one page (`PageUp`) without moving keyboard focus.
    pub fn dispatch_page_up(&mut self) -> bool {
        self.apply_keyboard_scroll_by(KeyboardScrollStep::PageUp)
    }

    /// Scrolls the active scroll container down by one line (`ArrowDown`) without moving keyboard focus.
    pub fn dispatch_scroll_down(&mut self) -> bool {
        self.apply_keyboard_scroll_by(KeyboardScrollStep::LineDown)
    }

    /// Scrolls the active scroll container up by one line (`ArrowUp`) without moving keyboard focus.
    pub fn dispatch_scroll_up(&mut self) -> bool {
        self.apply_keyboard_scroll_by(KeyboardScrollStep::LineUp)
    }
}
