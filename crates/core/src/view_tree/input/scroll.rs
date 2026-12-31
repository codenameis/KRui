//! Scrollbar hit-testing/dragging, mouse wheel scroll chaining (`<textarea>` & `overflow: scroll`),
//! Top-Layer `<select>` popup wheel scrolling, `onscroll` callbacks, and keyboard scroll.

mod bar_drag;
pub(crate) use self::bar_drag::{apply_scrollbar_pointer_drag, try_start_scrollbar_pointer_down};
pub(crate) use crate::view_tree::style_bridge::world_geom::{
    compute_max_scroll_x, compute_max_scroll_y,
};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_style::LayoutRect;
use krui_style::ScrollbarWidth;
use std::rc::Rc;

/// Minimum scroll container height (logical px) required to display a vertical scrollbar.
pub const SCROLLBAR_MIN_CONTAINER_HEIGHT_PX: f32 = 24.0;
/// Minimum `max_scroll_y` threshold (logical px) required to display a vertical scrollbar.
pub const SCROLLBAR_MIN_MAX_SCROLL_PX: f32 = 0.5;
/// Top and bottom inset (logical px) of the scrollbar track inside the scroll container.
pub const SCROLLBAR_TRACK_VERTICAL_INSET_PX: f32 = 6.0;
/// Minimum visual height (logical px) of the scrollbar thumb.
pub const SCROLLBAR_THUMB_MIN_HEIGHT_PX: f32 = 18.0;
/// Opacity multiplier applied to the scrollbar thumb relative to the container's opacity.
pub const SCROLLBAR_THUMB_OPACITY_FACTOR: f32 = 0.75;
/// Extra horizontal hit-testing slop (logical px) around the scrollbar track and thumb.
pub const SCROLLBAR_HIT_SLOP_PX: f32 = 6.0;

/// Vertical scroll step (logical px) for keyboard `ArrowUp` / `ArrowDown` inside a scroll container.
pub const KEYBOARD_SCROLL_LINE_STEP_PX: f32 = 28.0;
/// Viewport height fraction scrolled by `PageUp` / `PageDown`.
pub const KEYBOARD_SCROLL_PAGE_FRACTION: f32 = 0.85;

pub(crate) type ScrollCallback = Rc<dyn Fn()>;

/// Shared geometry for vertical scrollbar rendering and pointer hit-testing/dragging.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollbarGeometry {
    pub(crate) track_top: f32,
    pub(crate) track_rect: LayoutRect,
    pub(crate) thumb_rect: LayoutRect,
    pub(crate) thumb_radius: f32,
    pub(crate) hit_track_rect: LayoutRect,
    pub(crate) hit_thumb_rect: LayoutRect,
    pub(crate) movable_track_height: f32,
    pub(crate) max_scroll_y: f32,
}

pub(crate) fn compute_scrollbar_geometry(
    world_rect: LayoutRect,
    scroll_y: f32,
    max_scroll_y: f32,
    scrollbar_width: ScrollbarWidth,
) -> Option<ScrollbarGeometry> {
    let (thumb_w, thumb_radius, right_inset) = scrollbar_width.metrics()?;
    if world_rect.height <= SCROLLBAR_MIN_CONTAINER_HEIGHT_PX
        || max_scroll_y <= SCROLLBAR_MIN_MAX_SCROLL_PX
    {
        return None;
    }
    let track_h = (world_rect.height - SCROLLBAR_TRACK_VERTICAL_INSET_PX * 2.0).max(1.0);
    let thumb_h = (track_h * (world_rect.height / (world_rect.height + max_scroll_y)))
        .clamp(SCROLLBAR_THUMB_MIN_HEIGHT_PX.min(track_h), track_h);
    let movable_h = (track_h - thumb_h).max(0.0);
    let ratio = (scroll_y / max_scroll_y).clamp(0.0, 1.0);
    let track_top = world_rect.y + SCROLLBAR_TRACK_VERTICAL_INSET_PX;
    let thumb_x = world_rect.x + world_rect.width - right_inset;
    let thumb_y = track_top + movable_h * ratio;
    let track_rect = LayoutRect {
        x: thumb_x,
        y: track_top,
        width: thumb_w,
        height: track_h,
    };
    let thumb_rect = LayoutRect {
        x: thumb_x,
        y: thumb_y,
        width: thumb_w,
        height: thumb_h,
    };
    let hit_x = thumb_x - SCROLLBAR_HIT_SLOP_PX;
    let hit_w = thumb_w + SCROLLBAR_HIT_SLOP_PX * 2.0;
    Some(ScrollbarGeometry {
        track_top,
        track_rect,
        thumb_rect,
        thumb_radius,
        hit_track_rect: LayoutRect {
            x: hit_x,
            y: world_rect.y,
            width: hit_w,
            height: world_rect.height,
        },
        hit_thumb_rect: LayoutRect {
            x: hit_x,
            y: thumb_y,
            width: hit_w,
            height: thumb_h,
        },
        movable_track_height: movable_h,
        max_scroll_y,
    })
}

pub(crate) fn compute_textarea_max_scroll_y(inner: &mut ViewTreeInner, nid: NodeId) -> f32 {
    let Some((world_rect, style, text, cached_h)) = inner.node(nid).map(|n| {
        (
            n.world_rect,
            Rc::clone(&n.style),
            n.text.clone(),
            n.cached_text_layout
                .as_ref()
                .map(|s| s.shaped.measured_height),
        )
    }) else {
        return 0.0;
    };
    if world_rect.height <= 0.0 {
        return 0.0;
    }
    let eff_b = style.layout.effective_border_edges();
    let inner_h = (world_rect.height
        - style.layout.padding.top
        - style.layout.padding.bottom
        - eff_b.top.max(0.0)
        - eff_b.bottom.max(0.0))
    .max(1.0);
    let measured_h = match cached_h {
        Some(h) => h,
        None if text.is_empty() => 0.0,
        None => {
            let cb = crate::view_tree::content_box::content_box_rect(world_rect, &style.layout);
            let max_w = (world_rect.width > 0.0).then(|| cb.width.max(1.0));
            inner
                .text_engine
                .measure_styled_text(&text, &style.text, max_w)
                .1
        }
    };
    (measured_h - inner_h).max(0.0)
}

fn nearest_scroll_axis(t0: f32, t_len: f32, v0: f32, v_len: f32, cur_s: f32, max_s: f32) -> f32 {
    if max_s <= 0.0 {
        return cur_s;
    }
    let view_start = v0 + cur_s;
    let view_end = view_start + v_len;
    if t0 < view_start {
        (t0 - v0).clamp(0.0, max_s)
    } else if t0 + t_len > view_end {
        (t0 + t_len - v0 - v_len).clamp(0.0, max_s)
    } else {
        cur_s
    }
}

pub(crate) fn apply_scroll_into_view_locked(inner: &mut ViewTreeInner, node_id: NodeId) -> bool {
    let Some(node) = inner.node(node_id) else {
        return false;
    };
    if node.is_anchor()
        || node.style.layout.position == krui_style::PositionMode::Fixed
        || !crate::view_tree::style_bridge::semantic_visibility::is_node_a11y_visible(
            inner, node_id,
        )
    {
        return false;
    }
    let mut target_rect = node.world_rect;
    let mut cur = node.parent;
    let mut scrolled = false;
    while let Some(anc_id) = cur {
        let Some((anc_rect, is_scroll, is_fixed, next_parent)) = inner.node(anc_id).map(|n| {
            (
                n.world_rect,
                n.style.layout.is_scroll_container(),
                n.style.layout.position == krui_style::PositionMode::Fixed,
                n.parent,
            )
        }) else {
            break;
        };
        if is_scroll {
            let max_x = compute_max_scroll_x(inner, anc_id);
            let max_y = compute_max_scroll_y(inner, anc_id);
            let (cur_sx, cur_sy) = inner
                .scroll(anc_id)
                .map_or((0.0, 0.0), |s| (s.scroll_x, s.scroll_y));
            let nx = nearest_scroll_axis(
                target_rect.x,
                target_rect.width,
                anc_rect.x,
                anc_rect.width,
                cur_sx,
                max_x,
            );
            let ny = nearest_scroll_axis(
                target_rect.y,
                target_rect.height,
                anc_rect.y,
                anc_rect.height,
                cur_sy,
                max_y,
            );
            let dx = nx - cur_sx;
            let dy = ny - cur_sy;
            if max_x > 0.0 || max_y > 0.0 || dx.abs() > 0.01 || dy.abs() > 0.01 {
                let sc = inner.ensure_scroll(anc_id);
                sc.cached_max_scroll_x = max_x;
                sc.cached_max_scroll_y = max_y;
                if dx.abs() > 0.01 || dy.abs() > 0.01 {
                    sc.scroll_x = nx;
                    sc.scroll_y = ny;
                    inner.mark_scroll_dirty(anc_id, dx, dy);
                    scrolled = true;
                }
            }
            target_rect.x -= nx;
            target_rect.y -= ny;
        }
        if is_fixed {
            break;
        }
        cur = next_parent;
    }
    scrolled
}

impl crate::view_tree::ViewTree {
    /// Scrolls ancestor containers so `node_id` becomes visible (deferring until layout if dirty).
    pub fn scroll_into_view(&mut self, node_id: NodeId) -> bool {
        let mut inner = self.inner.borrow_mut();
        let Some(needs_layout) = inner.node(node_id).filter(|n| !n.is_anchor()).map(|n| {
            inner.style.needs_restyle()
                || inner.dirty.is_scene_structure_dirty()
                || inner.layout_engine.relayout_passes() == 0
                || n.taffy_node
                    .is_some_and(|tn| !inner.layout_engine.has_ever_laid_out(tn))
        }) else {
            return false;
        };
        if needs_layout {
            inner
                .interaction
                .set_pending_scroll_into_view(Some(node_id));
            inner.mark_dirty();
            true
        } else {
            apply_scroll_into_view_locked(&mut inner, node_id)
        }
    }

    /// Programmatically sets `(scroll_x, scroll_y)` (clamped to `[0, max_scroll]`) on an
    /// `overflow-x`/`overflow-y` scroll container `node_id`.
    pub fn set_scroll_offsets(&mut self, node_id: NodeId, scroll_x: f32, scroll_y: f32) -> bool {
        if !scroll_x.is_finite() || !scroll_y.is_finite() {
            return false;
        }
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_none_or(|n| n.is_anchor()) {
            return false;
        }
        let max_x = compute_max_scroll_x(&inner, node_id);
        let max_y = compute_max_scroll_y(&inner, node_id);
        let sc = inner.ensure_scroll(node_id);
        sc.cached_max_scroll_x = max_x;
        sc.cached_max_scroll_y = max_y;
        let nx = scroll_x.clamp(0.0, max_x);
        let ny = scroll_y.clamp(0.0, max_y);
        let dx = nx - sc.scroll_x;
        let dy = ny - sc.scroll_y;
        if dx.abs() > 0.01 || dy.abs() > 0.01 {
            sc.scroll_x = nx;
            sc.scroll_y = ny;
            inner.mark_scroll_dirty(node_id, dx, dy);
            true
        } else {
            false
        }
    }
}
