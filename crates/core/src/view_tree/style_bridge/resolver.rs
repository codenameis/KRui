//! W3C `@container` size feedback synchronization between layout and `krui-css-engine`.

use super::restyle_sync::flush_pending_restyle;
use crate::view_tree::ViewTreeInner;
use krui_css_engine::CssNodeId;

type ContainerUpdate = (CssNodeId, Option<f32>, Option<f32>);

fn collect_container_updates(inner: &ViewTreeInner, force_all: bool) -> Vec<ContainerUpdate> {
    inner
        .style
        .size_container_nodes()
        .iter()
        .copied()
        .filter_map(|nid| {
            let n = inner.node(nid)?;
            if !n.alive() || n.is_anchor() {
                return None;
            }
            let sid = n.stylo_node?;
            let tn = n.taffy_node?;
            let (track_inline, track_block) = inner.style.stylo().container_type_axes(sid);
            let had_size = inner.style.stylo().has_container_size(sid);
            if !track_inline && !track_block && !had_size {
                return None;
            }
            let recomputed =
                force_all || !had_size || inner.layout_engine.was_recomputed_in_last_pass(tn);
            if !recomputed {
                return None;
            }
            let rect = inner.layout_engine.local_rect(tn);
            let pad = inner.layout_engine.resolved_padding(tn);
            let brd = inner.layout_engine.resolved_border(tn);
            let cw = (rect.width - pad[1] - pad[3] - brd[1] - brd[3]).max(0.0);
            let ch = (rect.height - pad[0] - pad[2] - brd[0] - brd[2]).max(0.0);
            Some((sid, track_inline.then_some(cw), track_block.then_some(ch)))
        })
        .collect()
}

/// Feeds laid-out content-box dimensions of CSS `container-type` elements back into
/// `CssEngine::set_container_size` and flushes descendant restyles only when needed.
pub(crate) fn sync_container_sizes_and_restyle(inner: &mut ViewTreeInner, force_all: bool) -> bool {
    if !inner.style.stylo().has_container_queries()
        && !inner.style.stylo().has_size_containers()
        && !inner.style.has_tracked_size_containers()
    {
        return false;
    }
    let updates = collect_container_updates(inner, force_all);
    if updates.is_empty() {
        return false;
    }
    let mut any_changed = false;
    for (sid, w_opt, h_opt) in updates {
        if inner
            .style
            .stylo_mut()
            .set_container_size(sid, w_opt, h_opt)
        {
            any_changed = true;
        }
    }
    if any_changed {
        inner.style.mark_stylo_dirty();
        flush_pending_restyle(inner);
    }
    any_changed
}
