//! Shared headless DOM, layout, and accessibility probe helpers for `headless_verify`,
//! `geometry_gates`, and `interaction_gates`.

use super::services::{ComponentCategory, ShowcasePage, ShowcaseServices};
use super::{step_showcase_frame, WINDOW_HEIGHT, WINDOW_WIDTH};
use krui::*;

pub(crate) const FRAME_DT_120HZ: f32 = 1.0 / 120.0;

pub(crate) fn find_id(session: &EngineSession, id: &str) -> NodeId {
    session
        .tree
        .find_by_id(id)
        .unwrap_or_else(|| panic!("missing element `#{id}`"))
}

pub(crate) fn rect_of(session: &EngineSession, id: &str) -> LayoutRect {
    let nid = find_id(session, id);
    session
        .tree
        .node_layout(nid)
        .unwrap_or_else(|| panic!("missing layout for `#{id}`"))
}

pub(crate) fn switch_category(
    session: &mut EngineSession,
    services: &ShowcaseServices,
    cat: ComponentCategory,
) {
    let vp_id = find_id(session, "m3-doc-viewport");
    let _ = session.tree.set_scroll_offsets(vp_id, 0.0, 0.0);
    services.shell.select_category(cat);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
}

pub(crate) fn switch_page(
    session: &mut EngineSession,
    services: &ShowcaseServices,
    page: ShowcasePage,
) {
    let vp_id = find_id(session, "m3-doc-viewport");
    let _ = session.tree.set_scroll_offsets(vp_id, 0.0, 0.0);
    services.shell.select_page(page);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
}

pub(crate) fn ensure_node_visible_in_viewport(session: &mut EngineSession, nid: NodeId) {
    let vp_id = find_id(session, "m3-doc-viewport");
    let vp = session.tree.node_layout(vp_id).expect("viewport layout");
    let r = session.tree.node_layout(nid).expect("target node layout");
    let cy = r.y + r.height * 0.5;
    if cy < vp.y + 8.0 || cy > vp.y + vp.height - 8.0 {
        let cur_scroll = session.tree.scroll_offset_y(vp_id).unwrap_or(0.0);
        let desired = (cy + cur_scroll - (vp.y + vp.height * 0.5)).max(0.0);
        let _ = session.tree.set_scroll_offsets(vp_id, 0.0, desired);
        let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    }
}

pub(crate) fn screen_point_for(
    session: &mut EngineSession,
    id: &str,
    fx: f32,
    fy: f32,
) -> (f32, f32) {
    let nid = find_id(session, id);
    ensure_node_visible_in_viewport(session, nid);
    let r = rect_of(session, id);
    (r.x + r.width * fx, r.y + r.height * fy)
}

pub(crate) fn click_xy(session: &mut EngineSession, x: f32, y: f32, label: &str) {
    assert!(
        session.tree.dispatch_pointer_down(x, y),
        "pointer down failed on `{label}` at ({x:.1}, {y:.1})"
    );
    assert!(
        session.tree.dispatch_pointer_up_at(x, y),
        "pointer up failed on `{label}` at ({x:.1}, {y:.1})"
    );
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
}

pub(crate) fn click_id(session: &mut EngineSession, id: &str) {
    let (x, y) = screen_point_for(session, id, 0.5, 0.5);
    click_xy(session, x, y, id);
}

pub(crate) fn try_find_a11y_node_by_name(
    session: &mut EngineSession,
    exact_name: &str,
) -> Option<NodeId> {
    let update = session
        .tree
        .build_accessibility_tree(WINDOW_WIDTH as f32, WINDOW_HEIGHT as f32);
    for (ak_id, node) in update.nodes {
        if node.label() == Some(exact_name) {
            if let Ok(nid) = NodeId::try_from(ak_id.0) {
                if session.tree.node_layout(nid).is_some() {
                    return Some(nid);
                }
            }
        }
    }
    None
}

pub(crate) fn find_a11y_node_by_name(session: &mut EngineSession, exact_name: &str) -> NodeId {
    try_find_a11y_node_by_name(session, exact_name)
        .unwrap_or_else(|| panic!("missing accessibility node named `{exact_name}`"))
}

pub(crate) fn find_a11y_node_containing(
    session: &mut EngineSession,
    needle: &str,
) -> Option<NodeId> {
    let update = session
        .tree
        .build_accessibility_tree(WINDOW_WIDTH as f32, WINDOW_HEIGHT as f32);
    for (ak_id, node) in update.nodes {
        let hit = node.label().is_some_and(|n| n.contains(needle))
            || node.value().is_some_and(|v| v.contains(needle));
        if hit {
            if let Ok(nid) = NodeId::try_from(ak_id.0) {
                if session.tree.node_layout(nid).is_some() {
                    return Some(nid);
                }
            }
        }
    }
    None
}

pub(crate) fn click_a11y_name(session: &mut EngineSession, exact_name: &str) {
    let nid = find_a11y_node_by_name(session, exact_name);
    ensure_node_visible_in_viewport(session, nid);
    let r = session
        .tree
        .node_layout(nid)
        .unwrap_or_else(|| panic!("missing layout for `{exact_name}`"));
    click_xy(
        session,
        r.x + r.width * 0.5,
        r.y + r.height * 0.5,
        exact_name,
    );
}

pub(crate) fn click_a11y_containing(session: &mut EngineSession, needle: &str) {
    let nid = find_a11y_node_containing(session, needle)
        .unwrap_or_else(|| panic!("missing accessibility node containing `{needle}`"));
    ensure_node_visible_in_viewport(session, nid);
    let r = session
        .tree
        .node_layout(nid)
        .unwrap_or_else(|| panic!("missing layout for node containing `{needle}`"));
    click_xy(session, r.x + r.width * 0.5, r.y + r.height * 0.5, needle);
}

pub(crate) fn focus_and_type_in_searchbar(
    session: &mut EngineSession,
    container_id: &str,
    query: &str,
) {
    let (ix, iy) = screen_point_for(session, container_id, 0.35, 0.5);
    click_xy(session, ix, iy, container_id);
    assert!(
        session.tree.dispatch_text_input(query),
        "text input failed on `#{container_id}`"
    );
    for _ in 0..30 {
        let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    }
}

pub(crate) fn settle_overlay(session: &mut EngineSession) {
    let _ = step_showcase_frame(session, 0.45);
}
