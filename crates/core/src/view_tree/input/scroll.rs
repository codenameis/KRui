//! Scrollbar hit-testing/dragging, mouse wheel scroll chaining (`<textarea>` & `overflow: scroll`),
//! Top-Layer `<select>` popup wheel scrolling, `onscroll` callbacks, and keyboard scroll.

mod bar_drag;
pub(crate) use self::bar_drag::{apply_scrollbar_pointer_drag, try_start_scrollbar_pointer_down};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{DisplayMode, ScrollbarWidth};
use std::rc::Rc;

/// Sparse scroll offsets and cached content overflow bounds for `overflow: scroll` and `<ul>` containers.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ScrollData {
    pub(crate) scroll_x: f32,
    pub(crate) scroll_y: f32,
    pub(crate) cached_max_scroll_x: f32,
    pub(crate) cached_max_scroll_y: f32,
}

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

pub(crate) fn compute_max_scroll_y(inner: &ViewTreeInner, nid: NodeId) -> f32 {
    let Some(container) = inner.node(nid) else {
        return 0.0;
    };
    let top = container.world_rect.y;
    let vh = container.world_rect.height;
    if vh <= 0.0 {
        return 0.0;
    }
    let edges = container.style.layout.effective_border_edges();
    let trail_y = container.style.layout.padding.bottom.max(0.0) + edges.bottom.max(0.0);
    let mut max_bottom = top + vh;
    let mut stack = container.children.clone();
    while let Some(cid) = stack.pop() {
        let Some(ch) = inner.node(cid) else {
            continue;
        };
        if ch.is_anchor()
            || ch.style.layout.display == DisplayMode::None
            || ch.style.layout.position == krui_style::PositionMode::Fixed
            || crate::view_tree::controls::semantics::is_node_semantically_hidden(inner, cid)
        {
            continue;
        }
        let child_mb = if ch.parent == Some(nid) {
            ch.style.layout.margin.bottom.max(0.0)
        } else {
            0.0
        };
        max_bottom = max_bottom.max(ch.world_rect.y + ch.world_rect.height + child_mb + trail_y);
        if !ch.style.layout.clips_overflow()
            && !crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, cid)
        {
            stack.extend_from_slice(&ch.children);
        }
    }
    (max_bottom - (top + vh)).max(0.0)
}

pub(crate) fn compute_max_scroll_x(inner: &ViewTreeInner, nid: NodeId) -> f32 {
    let Some(container) = inner.node(nid) else {
        return 0.0;
    };
    let left = container.world_rect.x;
    let vw = container.world_rect.width;
    if vw <= 0.0 {
        return 0.0;
    }
    let edges = container.style.layout.effective_border_edges();
    let trail_x = container.style.layout.padding.right.max(0.0) + edges.right.max(0.0);
    let mut max_right = left + vw;
    let mut stack = container.children.clone();
    while let Some(cid) = stack.pop() {
        let Some(ch) = inner.node(cid) else {
            continue;
        };
        if ch.is_anchor()
            || ch.style.layout.display == DisplayMode::None
            || ch.style.layout.position == krui_style::PositionMode::Fixed
            || crate::view_tree::controls::semantics::is_node_semantically_hidden(inner, cid)
        {
            continue;
        }
        let child_mr = if ch.parent == Some(nid) {
            ch.style.layout.margin.right.max(0.0)
        } else {
            0.0
        };
        max_right = max_right.max(ch.world_rect.x + ch.world_rect.width + child_mr + trail_x);
        if !ch.style.layout.clips_overflow()
            && !crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, cid)
        {
            stack.extend_from_slice(&ch.children);
        }
    }
    (max_right - (left + vw)).max(0.0)
}

pub(crate) fn compute_textarea_max_scroll_y(inner: &mut ViewTreeInner, nid: NodeId) -> f32 {
    let Some((world_rect, style, text, cached_h)) = inner.node(nid).map(|n| {
        (
            n.world_rect,
            Rc::clone(&n.style),
            n.text.clone(),
            n.cached_text_layout.as_ref().map(|s| s.measured_height),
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

impl crate::view_tree::ViewTree {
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
