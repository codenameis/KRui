//! Pure geometry and DOM-topology inspection helpers for automatic offscreen quarantine.

use crate::view_tree::clip_shape::compute_padding_box_clip;
use crate::view_tree::paint::intersect_rects;
use crate::view_tree::{A11yId, NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{DisplayMode, PositionMode};
use std::collections::HashSet;

const MIN_CONTAINER_DESCENDANTS: usize = 64;
const WRAPPER_MIN_DESCENDANTS: usize = 32;
const WRAPPER_MIN_CHILDREN: usize = 8;
const MIN_ITEM_RUN_CHILDREN: usize = 8;
const MAX_DESCENT_DEPTH: u8 = 3;
const WAKE_PRE_BANDS: f32 = 1.0;
const WAKE_POST_BANDS: f32 = 2.0;
const SLEEP_PRE_BANDS: f32 = 1.5;
const SLEEP_POST_BANDS: f32 = 2.5;
const NO_QUARANTINE_ATTR: &str = "data-krui-no-quarantine";
pub(super) const FALSE_TOKENS: &[&str] = &["0", "false", "off", "no"];

#[inline]
pub(super) fn rects_close(a: LayoutRect, b: LayoutRect) -> bool {
    (a.x - b.x).abs() < 0.05
        && (a.y - b.y).abs() < 0.05
        && (a.width - b.width).abs() < 0.05
        && (a.height - b.height).abs() < 0.05
}

pub(super) fn collect_protected_ancestors(inner: &ViewTreeInner) -> HashSet<NodeId> {
    let mut out = HashSet::new();
    mark_ancestor_chain(inner, inner.interaction.ime_target(), &mut out);
    if let Some(raw) = inner.a11y_engine.focused_id() {
        let found = inner
            .dom
            .nodes()
            .iter()
            .find(|n| n.alive() && A11yId::from(n.id).0 == raw)
            .map(|n| n.id);
        mark_ancestor_chain(inner, found, &mut out);
    }
    out
}

fn mark_ancestor_chain(inner: &ViewTreeInner, mut cur: Option<NodeId>, out: &mut HashSet<NodeId>) {
    while let Some(id) = cur {
        if !out.insert(id) {
            break;
        }
        cur = inner.node(id).and_then(|n| n.parent);
    }
}

fn node_has_opt_out_attr(inner: &ViewTreeInner, id: NodeId) -> bool {
    inner.dom.sparse().pseudo_pointer.get(&id).is_some_and(|e| {
        e.attrs.iter().any(|(k, v)| {
            k == NO_QUARANTINE_ATTR
                && !FALSE_TOKENS
                    .iter()
                    .any(|tok| v.trim().eq_ignore_ascii_case(tok))
        })
    })
}

fn has_at_least_descendants(inner: &ViewTreeInner, root: NodeId, min_count: usize) -> bool {
    let mut stack = Vec::with_capacity(min_count);
    let mut seen = 0_usize;
    if let Some(n) = inner.node(root) {
        stack.extend_from_slice(&n.children);
    }
    while let Some(cid) = stack.pop() {
        let Some(cnode) = inner.node(cid) else {
            continue;
        };
        if !cnode.alive() {
            continue;
        }
        if !cnode.is_anchor() {
            seen += 1;
            if seen >= min_count {
                return true;
            }
        }
        stack.extend_from_slice(&cnode.children);
    }
    false
}

pub(super) fn collect_eligible_scroll_containers(inner: &ViewTreeInner) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = inner.dom.roots().to_vec();
    while let Some(id) = stack.pop() {
        let Some(node) = inner.node(id) else {
            continue;
        };
        if !node.alive() || node.style.layout.display == DisplayMode::None {
            continue;
        }
        if !node.is_anchor()
            && node.style.layout.is_scroll_container()
            && !node_has_opt_out_attr(inner, id)
            && has_at_least_descendants(inner, id, MIN_CONTAINER_DESCENDANTS)
        {
            out.push(id);
        }
        stack.extend_from_slice(&node.children);
    }
    out
}

pub(super) fn resolve_container_view(
    inner: &ViewTreeInner,
    cid: NodeId,
    root_clip: LayoutRect,
) -> (LayoutRect, (f32, f32)) {
    let mut chain = Vec::new();
    let mut cur = Some(cid);
    while let Some(id) = cur {
        let Some(n) = inner.node(id) else {
            break;
        };
        chain.push(id);
        if n.style.layout.position == PositionMode::Fixed {
            break;
        }
        cur = n.parent;
    }
    let (mut clip, mut sx, mut sy) = (root_clip, 0.0_f32, 0.0_f32);
    for id in chain.into_iter().rev() {
        let Some(n) = inner.node(id) else {
            continue;
        };
        if n.style.layout.display != DisplayMode::Contents && n.style.layout.clips_overflow() {
            let mut r = n.world_rect;
            r.x -= sx;
            r.y -= sy;
            let (pad_clip, _) = compute_padding_box_clip(r, &n.style.paint, &n.style.layout);
            clip = intersect_rects(clip, pad_clip);
        }
        if n.style.layout.is_scroll_container() {
            let d = inner
                .scroll(id)
                .map_or((0.0, 0.0), |s| (s.scroll_x, s.scroll_y));
            sx += d.0;
            sy += d.1;
        }
    }
    (clip, (sx, sy))
}

fn collect_direct_flow_children(inner: &ViewTreeInner, parent: NodeId, out: &mut Vec<NodeId>) {
    let Some(pnode) = inner.node(parent) else {
        return;
    };
    for &cid in &pnode.children {
        let Some(cn) = inner.node(cid) else {
            continue;
        };
        if !cn.alive() {
            continue;
        }
        if cn.is_anchor() {
            collect_direct_flow_children(inner, cid, out);
            continue;
        }
        if cn.style.layout.display == DisplayMode::None
            || matches!(
                cn.style.layout.position,
                PositionMode::Fixed | PositionMode::Sticky | PositionMode::Absolute
            )
        {
            continue;
        }
        out.push(cid);
    }
}

pub(super) fn collect_container_items(
    inner: &ViewTreeInner,
    parent: NodeId,
    depth: u8,
    out: &mut Vec<NodeId>,
) {
    let mut direct_flow = Vec::new();
    collect_direct_flow_children(inner, parent, &mut direct_flow);
    let can_descend_wrappers =
        depth < MAX_DESCENT_DEPTH && direct_flow.len() < MIN_ITEM_RUN_CHILDREN;
    let mut candidates = Vec::new();
    for cid in direct_flow {
        let Some(cn) = inner.node(cid) else {
            continue;
        };
        if can_descend_wrappers
            && !cn.style.layout.is_scroll_container()
            && !node_has_opt_out_attr(inner, cid)
            && cn.children.len() >= WRAPPER_MIN_CHILDREN
            && has_at_least_descendants(inner, cid, WRAPPER_MIN_DESCENDANTS)
        {
            collect_container_items(inner, cid, depth + 1, out);
        } else {
            candidates.push(cid);
        }
    }
    if candidates.len() >= MIN_ITEM_RUN_CHILDREN || depth > 0 {
        out.extend(candidates);
    }
}

pub(super) fn item_subtree_quarantinable(inner: &ViewTreeInner, item_id: NodeId) -> bool {
    let Some(node) = inner.node(item_id) else {
        return false;
    };
    if inner.style.content_visibility().contains(item_id)
        || !node.alive()
        || node.is_anchor()
        || node.has_fixed_or_top_layer_descendant()
        || node_has_opt_out_attr(inner, item_id)
    {
        return false;
    }
    let mut stack = node.children.clone();
    while let Some(cid) = stack.pop() {
        let Some(cn) = inner.node(cid) else {
            continue;
        };
        if !cn.alive() {
            continue;
        }
        if cn.has_fixed_or_top_layer_descendant()
            || matches!(
                cn.style.layout.position,
                PositionMode::Fixed | PositionMode::Sticky
            )
            || cn.style.layout.is_scroll_container()
            || inner.style.content_visibility().contains(cid)
            || node_has_opt_out_attr(inner, cid)
        {
            return false;
        }
        stack.extend_from_slice(&cn.children);
    }
    true
}

pub(super) fn should_item_sleep(
    rect: LayoutRect,
    scroll: (f32, f32),
    clip: LayoutRect,
    was_sleeping: bool,
) -> bool {
    if clip.width <= 0.0 || clip.height <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return false;
    }
    let (sx, sy) = (rect.x - scroll.0, rect.y - scroll.1);
    let (pre, post) = if was_sleeping {
        (WAKE_PRE_BANDS, WAKE_POST_BANDS)
    } else {
        (SLEEP_PRE_BANDS, SLEEP_POST_BANDS)
    };
    let (mw, mh) = (clip.width.max(100.0), clip.height.max(100.0));
    let near_x = sx <= clip.x + clip.width + mw * post && sx + rect.width >= clip.x - mw * pre;
    let near_y = sy <= clip.y + clip.height + mh * post && sy + rect.height >= clip.y - mh * pre;
    !(near_x && near_y)
}
