//! Text click granularity (single/double/triple-click, Shift+Click) and drag-edge autoscroll helpers.

use crate::view_tree::content_box::{compute_text_origin_x_offset, content_box_rect};
use crate::view_tree::grapheme::{prev_grapheme_char_idx, snap_char_to_grapheme_boundary};
use crate::view_tree::node::is_node_text_selectable;
use crate::view_tree::style_bridge::world_geom::effective_node_world_matrix_and_rect;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_layout::LayoutRect;
use unicode_segmentation::UnicodeSegmentation;

/// Selection expansion mode recorded on pointer-down (single / double / triple click).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SelectionGranularity {
    #[default]
    Char,
    Word {
        anchor_start: usize,
        anchor_end: usize,
    },
    Line {
        anchor_start: usize,
        anchor_end: usize,
    },
}

pub(crate) fn apply_text_selection_drag(inner: &mut ViewTreeInner, x: f32, y: f32) -> bool {
    let Some(nid) = inner.interaction.selecting_node() else {
        return false;
    };
    if !inner.node(nid).is_some_and(is_node_text_selectable) {
        return false;
    }
    let (world_affine, local_rect) = effective_node_world_matrix_and_rect(inner, nid);
    let Some((lx, ly)) = world_affine.inverse().map(|inv| inv.transform_point(x, y)) else {
        return false;
    };
    let Some((drag_char, char_count, text, is_single_line)) =
        hit_test_node_char_at_local(inner, nid, lx, ly, local_rect)
    else {
        return false;
    };
    let is_secret = inner.node(nid).is_some_and(|n| n.is_secret());
    let gran = inner.interaction.selection_granularity();
    let ed = inner.ensure_text_edit(nid);
    let target = DragSelectionTarget {
        drag_char,
        char_count,
        text: &text,
        is_single_line,
        is_secret,
    };
    let (next_anchor, next_cursor) =
        resolve_drag_selection_range(gran, &target, ed.selection_anchor_char_idx);
    if ed.selection_anchor_char_idx != next_anchor || ed.cursor_char_idx != next_cursor {
        ed.selection_anchor_char_idx = next_anchor;
        ed.cursor_char_idx = next_cursor;
        ed.preferred_x = None;
        ed.needs_caret_scroll = true;
        let _ = inner.interaction.set_caret_visible(true);
        inner.mark_dirty();
        true
    } else {
        false
    }
}

struct DragSelectionTarget<'a> {
    drag_char: usize,
    char_count: usize,
    text: &'a str,
    is_single_line: bool,
    is_secret: bool,
}

fn resolve_drag_selection_range(
    gran: SelectionGranularity,
    target: &DragSelectionTarget<'_>,
    current_anchor: Option<usize>,
) -> (Option<usize>, usize) {
    match gran {
        SelectionGranularity::Char => (current_anchor, target.drag_char),
        SelectionGranularity::Word {
            anchor_start,
            anchor_end,
        } => {
            if target.is_secret {
                return (Some(0), target.char_count);
            }
            let span = word_bounds_for_char(target.text, target.drag_char);
            compute_granularity_drag_span((anchor_start, anchor_end), span)
        }
        SelectionGranularity::Line {
            anchor_start,
            anchor_end,
        } => {
            if target.is_single_line {
                (Some(0), target.char_count)
            } else {
                let span = line_bounds_for_char(target.text, target.drag_char);
                compute_granularity_drag_span((anchor_start, anchor_end), span)
            }
        }
    }
}

fn compute_granularity_drag_span(
    (anchor_start, anchor_end): (usize, usize),
    (span_start, span_end): (usize, usize),
) -> (Option<usize>, usize) {
    if span_start < anchor_start {
        (Some(anchor_end), span_start)
    } else if span_end > anchor_end {
        (Some(anchor_start), span_end)
    } else {
        (Some(anchor_start), anchor_end)
    }
}

const AUTOSCROLL_GAIN: f32 = 6.0;
const AUTOSCROLL_MIN_PX_PER_SEC: f32 = 64.0;
const AUTOSCROLL_MAX_PX_PER_SEC: f32 = 640.0;

/// Returns `(start_char, end_char)` word boundaries enclosing `ch_idx`.
pub(crate) fn word_bounds_for_char(text: &str, ch_idx: usize) -> (usize, usize) {
    let char_count = text.chars().count();
    if char_count == 0 {
        return (0, 0);
    }
    let snapped = snap_char_to_grapheme_boundary(text, ch_idx.min(char_count));
    let idx = if snapped == char_count {
        prev_grapheme_char_idx(text, char_count)
    } else {
        snapped
    };
    let mut cur_char = 0_usize;
    for (_, seg) in text.split_word_bound_indices() {
        let end_char = cur_char + seg.chars().count();
        if idx < end_char {
            let start = snap_char_to_grapheme_boundary(text, cur_char);
            let end = snap_char_to_grapheme_boundary(text, end_char);
            return (start, end.max(start));
        }
        cur_char = end_char;
    }
    (0, char_count)
}

/// Returns `(start_char, end_char)` line boundaries enclosing `ch_idx`.
pub(crate) fn line_bounds_for_char(text: &str, ch_idx: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let idx = ch_idx.min(len);
    let mut start = idx;
    while start > 0 && chars[start - 1] != '\n' {
        start -= 1;
    }
    let mut end = idx;
    while end < len && chars[end] != '\n' {
        end += 1;
    }
    (start, end)
}

/// Maps node-local coordinates `(lx, ly)` plus scroll offsets to the snapped grapheme char index,
/// returning `(char_idx, total_char_count, text_clone, is_single_line)`.
pub(crate) fn hit_test_node_char_at_local(
    inner: &ViewTreeInner,
    nid: NodeId,
    lx: f32,
    ly: f32,
    local_rect: LayoutRect,
) -> Option<(usize, usize, String, bool)> {
    let (scroll_x, scroll_y) = inner
        .text_edit(nid)
        .map_or((0.0, 0.0), |e| (e.scroll_x, e.scroll_y));
    inner.node(nid).map(|node| {
        let cb = content_box_rect(local_rect, &node.style.layout);
        let origin_x_off = node
            .cached_text_layout
            .as_ref()
            .map(|s| {
                compute_text_origin_x_offset(
                    &node.style,
                    node.role,
                    local_rect.width,
                    s.shaped.measured_width,
                )
            })
            .unwrap_or(cb.x - local_rect.x);
        let local_x = lx - (local_rect.x + origin_x_off) + scroll_x;
        let local_y = ly - cb.y + scroll_y;
        let count = node.text.chars().count();
        let raw_clicked = node.cached_text_layout.as_ref().map_or(count, |cached| {
            cached.shaped.hit_test(local_x, local_y).min(count)
        });
        (
            snap_char_to_grapheme_boundary(&node.text, raw_clicked),
            count,
            node.text.clone(),
            node.role.is_single_line_input(),
        )
    })
}

#[derive(Clone, Copy)]
pub(crate) enum ClickSelectionBehavior {
    CaretOnly,
    Selectable,
    SelectAllOnSingleClick,
}

impl ClickSelectionBehavior {
    fn is_selectable(self) -> bool {
        !matches!(self, Self::CaretOnly)
    }

    fn is_select_all(self) -> bool {
        matches!(self, Self::SelectAllOnSingleClick)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ClickSelectionRequest {
    pub(crate) local_xy: (f32, f32),
    pub(crate) local_rect: LayoutRect,
    pub(crate) behavior: ClickSelectionBehavior,
    pub(crate) preserve_shift: bool,
    pub(crate) click_count: u8,
}

struct ClickedCharHit {
    clicked_char: usize,
    char_count: usize,
    text: String,
    is_single_line: bool,
    is_secret: bool,
}

/// Hits text layout at local `(lx, ly)` and applies single/double/triple-click or `Shift+Click` selection.
pub(crate) fn apply_click_selection_from_local_coords(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    req: ClickSelectionRequest,
) {
    let ClickSelectionRequest {
        local_xy: (lx, ly),
        local_rect,
        behavior,
        preserve_shift,
        click_count,
    } = req;
    let Some((clicked_char, char_count, text, is_single_line)) =
        hit_test_node_char_at_local(inner, nid, lx, ly, local_rect)
    else {
        return;
    };
    let prev_anchor = preserve_shift.then(|| {
        inner
            .text_edit(nid)
            .map(|e| e.selection_anchor_char_idx.unwrap_or(e.cursor_char_idx))
            .unwrap_or(clicked_char)
    });
    if let Some(anchor) = prev_anchor {
        inner
            .interaction
            .set_selection_granularity(SelectionGranularity::Char);
        inner.interaction.set_selecting_node(Some(nid));
        set_edit_cursor_and_anchor(inner, nid, Some(anchor), clicked_char);
        return;
    }
    let is_secret = inner.node(nid).is_some_and(|n| n.is_secret());
    let hit = ClickedCharHit {
        clicked_char,
        char_count,
        text,
        is_single_line,
        is_secret,
    };
    apply_unshifted_click_granularity(inner, nid, &hit, behavior, click_count);
}

fn apply_unshifted_click_granularity(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    hit: &ClickedCharHit,
    behavior: ClickSelectionBehavior,
    click_count: u8,
) {
    let ClickedCharHit {
        clicked_char,
        char_count,
        text,
        is_single_line,
        is_secret,
    } = hit;
    let selectable = behavior.is_selectable();
    if selectable && click_count == 2 {
        let (ws, we) = if *is_secret {
            (0, *char_count)
        } else {
            word_bounds_for_char(text, *clicked_char)
        };
        inner
            .interaction
            .set_selection_granularity(SelectionGranularity::Word {
                anchor_start: ws,
                anchor_end: we,
            });
        inner.interaction.set_selecting_node(Some(nid));
        set_edit_cursor_and_anchor(inner, nid, Some(ws), we);
    } else if selectable && click_count >= 3 {
        let (ls, le) = if *is_single_line {
            (0, *char_count)
        } else {
            line_bounds_for_char(text, *clicked_char)
        };
        inner
            .interaction
            .set_selection_granularity(SelectionGranularity::Line {
                anchor_start: ls,
                anchor_end: le,
            });
        inner.interaction.set_selecting_node(Some(nid));
        set_edit_cursor_and_anchor(inner, nid, Some(ls), le);
    } else if selectable && behavior.is_select_all() {
        inner
            .interaction
            .set_selection_granularity(SelectionGranularity::Char);
        set_edit_cursor_and_anchor(inner, nid, Some(0), *char_count);
    } else {
        inner
            .interaction
            .set_selection_granularity(SelectionGranularity::Char);
        inner
            .interaction
            .set_selecting_node(selectable.then_some(nid));
        set_edit_cursor_and_anchor(
            inner,
            nid,
            selectable.then_some(*clicked_char),
            *clicked_char,
        );
    }
}

fn set_edit_cursor_and_anchor(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    anchor: Option<usize>,
    cursor: usize,
) {
    let ed = inner.ensure_text_edit(nid);
    ed.preferred_x = None;
    ed.needs_caret_scroll = true;
    ed.selection_anchor_char_idx = anchor;
    ed.cursor_char_idx = cursor;
}

/// Computes `(dx, dy)` autoscroll step when dragging text selection outside node content bounds.
pub(crate) fn compute_drag_autoscroll_step(
    inner: &mut ViewTreeInner,
    nid: NodeId,
    (px, py): (f32, f32),
    dt: f32,
) -> (f32, f32) {
    let (aff, rect) = effective_node_world_matrix_and_rect(inner, nid);
    let Some((lx, ly)) = aff.inverse().map(|inv| inv.transform_point(px, py)) else {
        return (0.0, 0.0);
    };
    let Some(node) = inner.node(nid) else {
        return (0.0, 0.0);
    };
    if !is_node_text_selectable(node) {
        return (0.0, 0.0);
    }
    let cb = content_box_rect(rect, &node.style.layout);
    let (left, right) = (cb.x, cb.x + cb.width);
    let (top, bottom) = (cb.y, cb.y + cb.height);
    let (mw, mh) = node.cached_text_layout.as_ref().map_or((0.0, 0.0), |s| {
        (s.shaped.measured_width, s.shaped.measured_height)
    });
    let single_line = node.role.is_single_line_input();
    let multi_line = node.role == SemanticRole::MultilineTextInput;
    let max_sx = (mw - (right - left)).max(0.0);
    let max_sy = (mh - (bottom - top)).max(0.0);
    let ed = inner.ensure_text_edit(nid);
    let mut moved_x = 0.0;
    if single_line && max_sx > 0.0 {
        let next = (ed.scroll_x + overshoot_velocity(lx, left, right) * dt).clamp(0.0, max_sx);
        moved_x = next - ed.scroll_x;
        ed.scroll_x = next;
    }
    let mut moved_y = 0.0;
    if multi_line && max_sy > 0.0 {
        let next = (ed.scroll_y + overshoot_velocity(ly, top, bottom) * dt).clamp(0.0, max_sy);
        moved_y = next - ed.scroll_y;
        ed.scroll_y = next;
    }
    (moved_x, moved_y)
}

fn overshoot_velocity(coord: f32, min_edge: f32, max_edge: f32) -> f32 {
    if coord < min_edge {
        let over = min_edge - coord;
        -(over * AUTOSCROLL_GAIN).clamp(AUTOSCROLL_MIN_PX_PER_SEC, AUTOSCROLL_MAX_PX_PER_SEC)
    } else if coord > max_edge {
        let over = coord - max_edge;
        (over * AUTOSCROLL_GAIN).clamp(AUTOSCROLL_MIN_PX_PER_SEC, AUTOSCROLL_MAX_PX_PER_SEC)
    } else {
        0.0
    }
}
