//! Safe-area & software-keyboard (`IME`) viewport insets for mobile and notched displays.

use crate::view_tree::scroll::compute_max_scroll_y;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_layout::LayoutRect;

const IME_FOCUS_CLEARANCE_PX: f32 = 8.0;

/// Screen-edge safe-area and software keyboard obstruction insets in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewportInsets {
    /// Top system bar or display cutout inset (logical px).
    pub top: f32,
    /// Right system edge or display cutout inset (logical px).
    pub right: f32,
    /// Bottom navigation bar or home indicator inset (logical px).
    pub bottom: f32,
    /// Left system edge or display cutout inset (logical px).
    pub left: f32,
    /// Software keyboard (`IME`) height from the bottom edge of the viewport (logical px).
    pub ime_bottom: f32,
}

#[inline]
fn sanitize_non_neg_finite(v: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        0.0
    }
}

impl ViewportInsets {
    /// Returns the total bottom obstruction in logical pixels (`max(bottom, ime_bottom)`).
    pub fn bottom_obstruction(&self) -> f32 {
        sanitize_non_neg_finite(self.bottom).max(sanitize_non_neg_finite(self.ime_bottom))
    }
}

#[inline]
fn merge_finite_non_neg(prev: f32, next: f32) -> f32 {
    if next.is_finite() {
        next.max(0.0)
    } else {
        prev
    }
}

impl ViewTree {
    /// Returns the current [`ViewportInsets`] stored on this `ViewTree`.
    pub fn viewport_insets(&self) -> ViewportInsets {
        self.inner.borrow().style.viewport_insets()
    }

    /// Updates safe-area and IME insets for `viewport_height` (logical px) and auto-scrolls
    /// any scrollable ancestor so a focused text input stays visible above `ime_bottom`.
    pub fn set_viewport_insets(&mut self, insets: ViewportInsets, viewport_height: f32) {
        let callbacks = {
            let mut inner = self.inner.borrow_mut();
            let prev = inner.style.viewport_insets();
            let sanitized = ViewportInsets {
                top: merge_finite_non_neg(prev.top, insets.top),
                right: merge_finite_non_neg(prev.right, insets.right),
                bottom: merge_finite_non_neg(prev.bottom, insets.bottom),
                left: merge_finite_non_neg(prev.left, insets.left),
                ime_bottom: merge_finite_non_neg(prev.ime_bottom, insets.ime_bottom),
            };
            if inner.style.set_viewport_insets(sanitized) {
                inner.mark_dirty();
            }
            if sanitized.ime_bottom > 0.0 {
                if viewport_height.is_finite() && viewport_height > 0.0 {
                    scroll_focused_input_above_ime(&mut inner, sanitized, viewport_height)
                } else {
                    sync_ime_scroll_padding(&mut inner)
                }
            } else {
                clamp_over_scrolled_containers(&mut inner)
            }
        };
        for cb in callbacks {
            krui_signals::batch(|| cb());
        }
    }
}

fn find_focused_input(inner: &ViewTreeInner) -> Option<(NodeId, LayoutRect, Option<NodeId>)> {
    let ak_id = inner.a11y_engine.focused_id()?;
    let nid = NodeId::try_from(ak_id).ok()?;
    let node = inner.node(nid)?;
    if !node.role.is_text_editable()
        || node.style.layout.position == krui_style::PositionMode::Fixed
    {
        return None;
    }
    Some((nid, node.world_rect, node.parent))
}

pub(in crate::view_tree) fn focused_input_nearest_scroll_ancestor(
    inner: &ViewTreeInner,
) -> Option<NodeId> {
    let (_, _, start_parent) = find_focused_input(inner)?;
    find_nearest_scrollable_ancestor(inner, start_parent).map(|(id, _)| id)
}

fn find_nearest_scrollable_ancestor(
    inner: &ViewTreeInner,
    start_parent: Option<NodeId>,
) -> Option<(NodeId, f32)> {
    let mut nearest: Option<NodeId> = None;
    let mut total_scroll_y = 0.0_f32;
    let mut cur = start_parent;
    while let Some(anc_id) = cur {
        let Some(anc) = inner.node(anc_id) else {
            break;
        };
        if anc.style.layout.is_scroll_container() {
            if nearest.is_none() {
                nearest = Some(anc_id);
            }
            total_scroll_y += inner.scroll(anc_id).map(|s| s.scroll_y).unwrap_or(0.0);
        }
        if anc.style.layout.position == krui_style::PositionMode::Fixed {
            break;
        }
        cur = anc.parent;
    }
    nearest.map(|id| (id, total_scroll_y))
}

pub(in crate::view_tree) fn sync_ime_scroll_padding(
    inner: &mut ViewTreeInner,
) -> Vec<std::rc::Rc<dyn Fn()>> {
    let ime_bottom = inner.style.viewport_insets().ime_bottom;
    let new_target = (ime_bottom > 0.0)
        .then(|| focused_input_nearest_scroll_ancestor(inner))
        .flatten();
    let prev_target = inner.style.ime_padded_scroll_node();
    let mut callbacks = Vec::new();
    if prev_target != new_target {
        if let Some(old_id) = prev_target {
            if inner.node(old_id).is_some() {
                let natural_max = compute_max_scroll_y(inner, old_id);
                let sc = inner.ensure_scroll(old_id);
                sc.cached_max_scroll_y = natural_max;
                if sc.scroll_y > natural_max {
                    sc.scroll_y = natural_max;
                    inner.mark_dirty();
                    if let Some(cb) = inner.listeners(old_id).and_then(|l| l.on_scroll.clone()) {
                        callbacks.push(cb);
                    }
                }
            }
        }
        inner.style.set_ime_padded_scroll_node(new_target);
    }
    if let Some(cur_id) = new_target {
        let max_scroll = compute_max_scroll_y(inner, cur_id) + ime_bottom;
        inner.ensure_scroll(cur_id).cached_max_scroll_y = max_scroll;
    }
    callbacks
}

fn scroll_focused_input_above_ime(
    inner: &mut ViewTreeInner,
    insets: ViewportInsets,
    viewport_height: f32,
) -> Vec<std::rc::Rc<dyn Fn()>> {
    let mut callbacks = sync_ime_scroll_padding(inner);
    let Some((_, focused_rect, start_parent)) = find_focused_input(inner) else {
        return callbacks;
    };
    let Some((anc_id, total_anc_scroll_y)) = find_nearest_scrollable_ancestor(inner, start_parent)
    else {
        return callbacks;
    };
    let visible_bottom = (viewport_height - insets.bottom_obstruction()).max(0.0);
    let screen_bottom = focused_rect.y + focused_rect.height - total_anc_scroll_y;
    if screen_bottom <= visible_bottom {
        return callbacks;
    }
    let needed = screen_bottom + IME_FOCUS_CLEARANCE_PX - visible_bottom;
    let max_scroll = compute_max_scroll_y(inner, anc_id) + insets.ime_bottom;
    let sc = inner.ensure_scroll(anc_id);
    sc.cached_max_scroll_y = max_scroll;
    let next_scroll = (sc.scroll_y + needed).clamp(0.0, max_scroll);
    if (sc.scroll_y - next_scroll).abs() <= 0.01 {
        return callbacks;
    }
    sc.scroll_y = next_scroll;
    inner.mark_dirty();
    if let Some(cb) = inner.listeners(anc_id).and_then(|l| l.on_scroll.clone()) {
        callbacks.push(cb);
    }
    callbacks
}

fn clamp_over_scrolled_containers(inner: &mut ViewTreeInner) -> Vec<std::rc::Rc<dyn Fn()>> {
    inner.style.set_ime_padded_scroll_node(None);
    let scroll_ids: Vec<NodeId> = inner.dom.sparse().scrolls.keys().copied().collect();
    let mut callbacks = Vec::new();
    for nid in scroll_ids {
        let natural_max = compute_max_scroll_y(inner, nid);
        let sc = inner.ensure_scroll(nid);
        sc.cached_max_scroll_y = natural_max;
        if sc.scroll_y > natural_max {
            sc.scroll_y = natural_max;
            inner.mark_dirty();
            if let Some(cb) = inner.listeners(nid).and_then(|l| l.on_scroll.clone()) {
                callbacks.push(cb);
            }
        }
    }
    callbacks
}
