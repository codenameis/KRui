//! Viewport-driven `content-visibility: auto | hidden` layout/paint skip tracking.

use crate::view_tree::clip_shape::compute_padding_box_clip;
use crate::view_tree::hit_test::transform_rect_aabb;
use crate::view_tree::paint::intersect_rects;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_css_engine::BoxMeta;
use krui_layout::{LayoutNodeId, LayoutRect};
use krui_style::{
    Affine2, ContainIntrinsicSize, ContentVisibility, DisplayMode, PositionMode, Transform2D,
};
use std::collections::HashMap;

/// Viewport wake-up hysteresis margin (logical px) for entering `content-visibility: auto` subtrees.
pub(crate) const CV_ENTER_MARGIN_PX: f32 = 200.0;

/// Viewport sleep hysteresis margin (logical px) beyond [`CV_ENTER_MARGIN_PX`] to avoid thrashing.
pub(crate) const CV_EXIT_MARGIN_PX: f32 = 400.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct CvEntry {
    mode: ContentVisibility,
    intrinsic_size: ContainIntrinsicSize,
    skipped: bool,
    remembered_content_size: Option<(f32, f32)>,
}

/// Per-tree tracker for `content-visibility: auto | hidden` nodes owned by `StyleSyncState`.
#[derive(Debug, Default)]
pub(crate) struct ContentVisibilityTracker {
    entries: HashMap<NodeId, CvEntry>,
    auto_count: usize,
    hidden_count: usize,
}

impl ContentVisibilityTracker {
    /// Returns `true` when at least one live node uses `content-visibility: auto`.
    #[inline]
    pub(crate) fn has_auto(&self) -> bool {
        self.auto_count > 0
    }

    /// Returns `true` if `id` is currently skipping child layout/painting.
    #[inline]
    pub(crate) fn is_skipped(&self, id: NodeId) -> bool {
        if self.auto_count == 0 && self.hidden_count == 0 {
            return false;
        }
        self.entries.get(&id).is_some_and(|e| e.skipped)
    }

    #[inline]
    pub(crate) fn contains(&self, id: NodeId) -> bool {
        self.entries.contains_key(&id)
    }

    /// Removes `id` on unmount and updates active mode counters.
    pub(crate) fn remove_node(&mut self, id: NodeId) {
        if let Some(prev) = self.entries.remove(&id) {
            self.adjust_counter(prev.mode, -1);
        }
    }

    /// Returns all currently tracked node IDs (used to clear Taffy skip flags on stylesheet reset).
    pub(crate) fn tracked_nodes(&self) -> Vec<NodeId> {
        self.entries.keys().copied().collect()
    }

    /// Clears all tracked entries on full tree replacement.
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.auto_count = 0;
        self.hidden_count = 0;
    }

    fn adjust_counter(&mut self, mode: ContentVisibility, delta: isize) {
        let target = match mode {
            ContentVisibility::Visible => return,
            ContentVisibility::Auto => &mut self.auto_count,
            ContentVisibility::Hidden => &mut self.hidden_count,
        };
        if delta >= 0 {
            *target = target.saturating_add(delta as usize);
        } else {
            *target = target.saturating_sub(delta.unsigned_abs());
        }
    }
}

/// Fast-path check used by paint, hit-testing, and scroll bounds traversal.
#[inline]
pub(crate) fn is_node_cv_skipped(inner: &ViewTreeInner, id: NodeId) -> bool {
    inner.style.content_visibility().is_skipped(id) || inner.dom.node_flags_quarantined(id)
}

/// Synchronizes `content-visibility` and `contain-intrinsic-size` from extracted Stylo `BoxMeta`.
pub(crate) fn sync_node_content_visibility_meta(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    meta: Option<BoxMeta>,
) {
    let Some(m) = meta else {
        return;
    };
    let mode = m.content_visibility;
    let intrinsic_size = m.contain_intrinsic_size;
    if mode == ContentVisibility::Visible && !inner.style.content_visibility().contains(vid) {
        return;
    }
    let taffy_node = inner.node(vid).and_then(|n| n.taffy_node);
    if mode == ContentVisibility::Visible {
        let tracker = inner.style.content_visibility_mut();
        let was_skipped = tracker.entries.remove(&vid).is_some_and(|prev| {
            tracker.adjust_counter(prev.mode, -1);
            prev.skipped
        });
        if let Some(tn) = taffy_node {
            inner
                .layout_engine
                .set_content_visibility_skip(tn, false, (None, None));
        }
        if was_skipped {
            inner.mark_node_structure_dirty(vid);
        }
        return;
    }
    let (next_skipped, skip_dims, state_changed) = {
        let tracker = inner.style.content_visibility_mut();
        let mut mode_transition = None;
        let out = match tracker.entries.get_mut(&vid) {
            Some(entry) => {
                let prev_mode = entry.mode;
                let prev_skipped = entry.skipped;
                let prev_intrinsic = entry.intrinsic_size;
                if prev_mode != mode {
                    mode_transition = Some((prev_mode, mode));
                    entry.mode = mode;
                }
                entry.intrinsic_size = intrinsic_size;
                if mode == ContentVisibility::Hidden {
                    entry.skipped = true;
                }
                let dims = entry
                    .intrinsic_size
                    .resolve_skip_size(entry.remembered_content_size);
                let changed = prev_mode != mode
                    || prev_skipped != entry.skipped
                    || (entry.skipped && prev_intrinsic != intrinsic_size);
                (entry.skipped, dims, changed)
            }
            None => {
                // Start `Auto` nodes skipped before first layout so offscreen subtrees avoid
                // initial shaping; `sync_content_visibility_for_viewport` wakes visible subtrees.
                tracker.adjust_counter(mode, 1);
                let dims = intrinsic_size.resolve_skip_size(None);
                tracker.entries.insert(
                    vid,
                    CvEntry {
                        mode,
                        intrinsic_size,
                        skipped: true,
                        remembered_content_size: None,
                    },
                );
                (true, dims, true)
            }
        };
        if let Some((old_mode, new_mode)) = mode_transition {
            tracker.adjust_counter(old_mode, -1);
            tracker.adjust_counter(new_mode, 1);
        }
        out
    };
    let mut layout_changed = false;
    if let Some(tn) = taffy_node {
        layout_changed =
            inner
                .layout_engine
                .set_content_visibility_skip(tn, next_skipped, skip_dims);
    }
    if state_changed || layout_changed {
        inner.mark_node_structure_dirty(vid);
    }
}

#[derive(Clone, Copy)]
struct ParentViewClip {
    scroll: (f32, f32),
    clip: LayoutRect,
}

#[derive(Clone, Copy)]
struct CvViewportUpdate {
    id: NodeId,
    next_skipped: bool,
    remembered: Option<(f32, f32)>,
    skip_dims: (Option<f32>, Option<f32>),
}

fn evaluate_cv_candidate(
    inner: &ViewTreeInner,
    id: NodeId,
    entry: CvEntry,
    root_clip: LayoutRect,
    parent_memo: &mut HashMap<NodeId, ParentViewClip>,
) -> Option<CvViewportUpdate> {
    let node = inner.node(id)?;
    if !node.alive() || node.is_anchor() || node.style.layout.display == DisplayMode::None {
        return None;
    }
    let view = if node.style.layout.position == PositionMode::Fixed {
        ParentViewClip {
            scroll: (0.0, 0.0),
            clip: root_clip,
        }
    } else if let Some(pid) = node.parent {
        resolve_parent_view_clip(inner, pid, root_clip, parent_memo)
    } else {
        ParentViewClip {
            scroll: (0.0, 0.0),
            clip: root_clip,
        }
    };
    let screen_rect = compute_node_screen_rect(node, view.scroll);
    let margin = if entry.skipped {
        CV_ENTER_MARGIN_PX
    } else {
        CV_EXIT_MARGIN_PX
    };
    let next_skipped = !rect_intersects_expanded_clip(screen_rect, view.clip, margin);
    if next_skipped == entry.skipped {
        return None;
    }
    let next_remembered = if next_skipped && entry.intrinsic_size.remembers_last_size() {
        read_content_box_size(inner, node.taffy_node).or(entry.remembered_content_size)
    } else {
        entry.remembered_content_size
    };
    let dims = entry.intrinsic_size.resolve_skip_size(next_remembered);
    Some(CvViewportUpdate {
        id,
        next_skipped,
        remembered: next_remembered,
        skip_dims: dims,
    })
}

/// Evaluates all `content-visibility: auto` subtrees against viewport/scroll clips with hysteresis.
/// Returns `true` if any subtree toggled skipped state (requiring incremental relayout).
pub(crate) fn sync_content_visibility_for_viewport(
    inner: &mut ViewTreeInner,
    vw: f32,
    vh: f32,
) -> bool {
    if !inner.style.has_content_visibility_auto() || vw <= 0.0 || vh <= 0.0 {
        return false;
    }
    let root_clip = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: vw,
        height: vh,
    };
    let candidates: Vec<(NodeId, CvEntry)> = inner
        .style
        .content_visibility()
        .entries
        .iter()
        .filter(|(_, e)| e.mode == ContentVisibility::Auto)
        .map(|(&id, &e)| (id, e))
        .collect();
    if candidates.is_empty() {
        return false;
    }
    let mut parent_memo: HashMap<NodeId, ParentViewClip> = HashMap::new();
    let updates: Vec<CvViewportUpdate> = candidates
        .into_iter()
        .filter_map(|(id, entry)| {
            evaluate_cv_candidate(inner, id, entry, root_clip, &mut parent_memo)
        })
        .collect();
    if updates.is_empty() {
        return false;
    }
    for upd in updates {
        if let Some(entry) = inner
            .style
            .content_visibility_mut()
            .entries
            .get_mut(&upd.id)
        {
            entry.skipped = upd.next_skipped;
            entry.remembered_content_size = upd.remembered;
        }
        if let Some(tn) = inner.node(upd.id).and_then(|n| n.taffy_node) {
            inner
                .layout_engine
                .set_content_visibility_skip(tn, upd.next_skipped, upd.skip_dims);
        }
        inner.mark_node_structure_dirty(upd.id);
    }
    true
}

/// Records laid-out content dimensions for visible `contain-intrinsic-size: auto <len>` nodes.
pub(crate) fn capture_visible_remembered_sizes(inner: &mut ViewTreeInner) {
    if !inner.style.has_content_visibility_auto() {
        return;
    }
    let targets: Vec<(NodeId, Option<LayoutNodeId>)> = inner
        .style
        .content_visibility()
        .entries
        .iter()
        .filter(|(_, e)| {
            e.mode == ContentVisibility::Auto
                && !e.skipped
                && e.intrinsic_size.remembers_last_size()
        })
        .filter_map(|(&id, _)| inner.node(id).map(|n| (id, n.taffy_node)))
        .collect();
    if targets.is_empty() {
        return;
    }
    let updates: Vec<(NodeId, (f32, f32))> = targets
        .into_iter()
        .filter_map(|(id, tn)| read_content_box_size(inner, tn).map(|sz| (id, sz)))
        .collect();
    let entries = &mut inner.style.content_visibility_mut().entries;
    for (id, sz) in updates {
        if let Some(entry) = entries.get_mut(&id) {
            entry.remembered_content_size = Some(sz);
        }
    }
}

fn resolve_parent_view_clip(
    inner: &ViewTreeInner,
    pid: NodeId,
    root_clip: LayoutRect,
    memo: &mut HashMap<NodeId, ParentViewClip>,
) -> ParentViewClip {
    if let Some(&cached) = memo.get(&pid) {
        return cached;
    }
    let Some(pnode) = inner.node(pid) else {
        return ParentViewClip {
            scroll: (0.0, 0.0),
            clip: root_clip,
        };
    };
    let anc = if pnode.style.layout.position == PositionMode::Fixed || pnode.parent.is_none() {
        ParentViewClip {
            scroll: (0.0, 0.0),
            clip: root_clip,
        }
    } else if let Some(gp) = pnode.parent {
        resolve_parent_view_clip(inner, gp, root_clip, memo)
    } else {
        ParentViewClip {
            scroll: (0.0, 0.0),
            clip: root_clip,
        }
    };
    let mut clip = anc.clip;
    if pnode.style.layout.display != DisplayMode::Contents && pnode.style.layout.clips_overflow() {
        let mut p_rect = pnode.world_rect;
        p_rect.x -= anc.scroll.0;
        p_rect.y -= anc.scroll.1;
        let (pad_clip, _) =
            compute_padding_box_clip(p_rect, &pnode.style.paint, &pnode.style.layout);
        clip = intersect_rects(clip, pad_clip);
    }
    let scroll = if pnode.style.layout.is_scroll_container() {
        let delta = inner
            .scroll(pid)
            .map_or((0.0, 0.0), |s| (s.scroll_x, s.scroll_y));
        (anc.scroll.0 + delta.0, anc.scroll.1 + delta.1)
    } else {
        anc.scroll
    };
    let res = ParentViewClip { scroll, clip };
    memo.insert(pid, res);
    res
}

fn compute_node_screen_rect(
    node: &crate::view_tree::node::ElementNode,
    anc_scroll: (f32, f32),
) -> LayoutRect {
    let mut rect = LayoutRect {
        x: node.world_rect.x - anc_scroll.0,
        y: node.world_rect.y - anc_scroll.1,
        width: node.world_rect.width,
        height: node.world_rect.height,
    };
    let tf = node.style.paint.transform;
    if tf != Transform2D::IDENTITY {
        let affine =
            Affine2::from_transform2d_for_rect(tf, rect.x, rect.y, rect.width, rect.height);
        rect = transform_rect_aabb(affine, rect);
    }
    rect
}

#[inline]
fn rect_intersects_expanded_clip(rect: LayoutRect, clip: LayoutRect, margin: f32) -> bool {
    if clip.width <= 0.0 || clip.height <= 0.0 {
        return false;
    }
    let min_x = clip.x - margin;
    let min_y = clip.y - margin;
    let max_x = clip.x + clip.width + margin;
    let max_y = clip.y + clip.height + margin;
    rect.x <= max_x
        && rect.x + rect.width >= min_x
        && rect.y <= max_y
        && rect.y + rect.height >= min_y
}

pub(super) fn read_content_box_size(
    inner: &ViewTreeInner,
    taffy_node: Option<LayoutNodeId>,
) -> Option<(f32, f32)> {
    let tn = taffy_node?;
    let r = inner.layout_engine.local_rect(tn);
    if !r.width.is_finite() || !r.height.is_finite() {
        return None;
    }
    let p = inner.layout_engine.resolved_padding(tn);
    let b = inner.layout_engine.resolved_border(tn);
    let cw = (r.width - p[1] - p[3] - b[1] - b[3]).max(0.0);
    let ch = (r.height - p[0] - p[2] - b[0] - b[2]).max(0.0);
    (cw.is_finite() && ch.is_finite()).then_some((cw, ch))
}
