//! Automatic viewport-driven offscreen quarantine for large scrollable subtrees.

use super::content_visibility::read_content_box_size;
use super::restyle_sync::flush_pending_restyle;
#[cfg(not(target_arch = "wasm32"))]
use super::viewport_quarantine_geom::FALSE_TOKENS;
use super::viewport_quarantine_geom::{
    collect_container_items, collect_eligible_scroll_containers, collect_protected_ancestors,
    container_view_matches, container_view_snapshot, item_subtree_quarantinable, rects_close,
    resolve_container_view, should_item_sleep, ContainerViewSnapshot,
};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::{LayoutRect, QuarantineInvalidation};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug)]
struct QuarantinedEntry {
    sleeping: bool,
    deferred_layout_dirty: bool,
    scroll_container: NodeId,
}

#[derive(Clone, Copy, Default)]
#[must_use]
struct WakeOutcome {
    need_restyle: bool,
    need_relayout: bool,
}

impl WakeOutcome {
    fn merge(&mut self, other: Self) {
        self.need_restyle |= other.need_restyle;
        self.need_relayout |= other.need_relayout;
    }
}

#[derive(Debug)]
pub(crate) struct AutoQuarantineState {
    enabled: bool,
    entries: HashMap<NodeId, QuarantinedEntry>,
    cached_containers: Vec<(NodeId, Vec<NodeId>)>,
    last_scrolls: HashMap<NodeId, (f32, f32)>,
    last_container_rects: HashMap<NodeId, LayoutRect>,
    last_container_views: HashMap<NodeId, ContainerViewSnapshot>,
    last_viewport: (f32, f32),
    last_focus: Option<u64>,
    last_ime_target: Option<NodeId>,
    needs_rescan: bool,
}

impl Default for AutoQuarantineState {
    fn default() -> Self {
        Self {
            enabled: env_quarantine_default(),
            entries: HashMap::new(),
            cached_containers: Vec::new(),
            last_scrolls: HashMap::new(),
            last_container_rects: HashMap::new(),
            last_container_views: HashMap::new(),
            last_viewport: (0.0, 0.0),
            last_focus: None,
            last_ime_target: None,
            needs_rescan: true,
        }
    }
}

impl AutoQuarantineState {
    #[inline]
    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled
    }

    #[inline]
    pub(crate) fn mark_needs_rescan(&mut self) {
        self.needs_rescan = true;
    }

    pub(crate) fn remove_node(&mut self, id: NodeId) {
        self.entries.remove(&id);
        self.last_scrolls.remove(&id);
        self.last_container_rects.remove(&id);
        self.last_container_views.remove(&id);
        self.needs_rescan = true;
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.cached_containers.clear();
        self.last_scrolls.clear();
        self.last_container_rects.clear();
        self.last_container_views.clear();
        self.needs_rescan = true;
    }
}

fn env_quarantine_default() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(raw) = std::env::var("KRUI_AUTO_QUARANTINE") {
        let trimmed = raw.trim();
        if FALSE_TOKENS
            .iter()
            .any(|tok| trimmed.eq_ignore_ascii_case(tok))
        {
            return false;
        }
    }
    true
}

pub(crate) fn set_auto_quarantine_enabled(inner: &mut ViewTreeInner, enabled: bool) {
    if inner.style.auto_quarantine().enabled == enabled {
        return;
    }
    inner.style.auto_quarantine_mut().enabled = enabled;
    inner.style.auto_quarantine_mut().needs_rescan = true;
    if enabled {
        return;
    }
    let sleeping_ids: Vec<NodeId> = inner
        .style
        .auto_quarantine()
        .entries
        .iter()
        .filter(|(_, e)| e.sleeping)
        .map(|(&id, _)| id)
        .collect();
    inner.style.auto_quarantine_mut().entries.clear();
    inner.style.auto_quarantine_mut().cached_containers.clear();
    let mut need_restyle = false;
    for id in sleeping_ids {
        need_restyle |= wake_single_node(inner, id, true).need_restyle;
    }
    if need_restyle {
        flush_pending_restyle(inner);
    }
}

pub(crate) fn sync_auto_quarantine_for_viewport(
    inner: &mut ViewTreeInner,
    vw: f32,
    vh: f32,
    layout_ran: bool,
) -> bool {
    if !inner.style.auto_quarantine().enabled || vw <= 0.0 || vh <= 0.0 {
        return false;
    }
    if !layout_ran && can_fast_skip_scan(inner, vw, vh) {
        return false;
    }
    if layout_ran {
        mark_dirty_sleeping_containers(inner, vw, vh);
    }
    let stale = if inner.style.auto_quarantine().needs_rescan {
        rebuild_cached_topology(inner)
    } else {
        WakeOutcome::default()
    };
    record_scan_snapshot(inner, vw, vh);
    if inner.style.auto_quarantine().cached_containers.is_empty()
        && inner.style.auto_quarantine().entries.is_empty()
    {
        if stale.need_restyle {
            flush_pending_restyle(inner);
        }
        return stale.need_relayout;
    }
    let protected = collect_protected_ancestors(inner);
    let (to_wake, to_sleep) = plan_quarantine_deltas(inner, &protected, (vw, vh));
    apply_quarantine_deltas(inner, &to_wake, &to_sleep, stale)
}

fn mark_dirty_sleeping_containers(inner: &mut ViewTreeInner, vw: f32, vh: f32) {
    let vp_changed = inner.style.auto_quarantine().last_viewport != (vw, vh);
    let dirty_cids: HashSet<NodeId> = inner
        .style
        .auto_quarantine()
        .last_container_rects
        .iter()
        .filter(|(&cid, prev)| {
            vp_changed
                || inner.node(cid).is_none_or(|n| {
                    let cb = crate::view_tree::content_box::content_box_rect(
                        n.world_rect,
                        &n.style.layout,
                    );
                    !rects_close(cb, **prev)
                })
        })
        .map(|(&cid, _)| cid)
        .collect();
    if dirty_cids.is_empty() {
        return;
    }
    for entry in inner.style.auto_quarantine_mut().entries.values_mut() {
        if entry.sleeping && dirty_cids.contains(&entry.scroll_container) {
            entry.deferred_layout_dirty = true;
        }
    }
}

fn can_fast_skip_scan(inner: &ViewTreeInner, vw: f32, vh: f32) -> bool {
    let aq = inner.style.auto_quarantine();
    if aq.needs_rescan
        || aq.last_viewport != (vw, vh)
        || aq.last_focus != inner.a11y_engine.focused_id()
        || aq.last_ime_target != inner.interaction.ime_target()
    {
        return false;
    }
    let scrolls_ok = aq.last_scrolls.iter().all(|(&cid, &(sx, sy))| {
        inner
            .scroll(cid)
            .is_some_and(|s| (s.scroll_x - sx).abs() < 0.05 && (s.scroll_y - sy).abs() < 0.05)
    });
    let root_clip = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: vw,
        height: vh,
    };
    scrolls_ok
        && aq.last_container_views.iter().all(|(&cid, &prev)| {
            container_view_snapshot(inner, cid, root_clip)
                .is_some_and(|cur| container_view_matches(cur, prev))
        })
}

fn rebuild_cached_topology(inner: &mut ViewTreeInner) -> WakeOutcome {
    let containers = collect_eligible_scroll_containers(inner);
    let mut cached = Vec::with_capacity(containers.len());
    for cid in containers {
        let mut raw_items = Vec::new();
        collect_container_items(inner, cid, 0, &mut raw_items);
        raw_items.retain(|&id| item_subtree_quarantinable(inner, id));
        if !raw_items.is_empty() {
            cached.push((cid, raw_items));
        }
    }
    let live_items: HashSet<NodeId> = cached
        .iter()
        .flat_map(|(_, items)| items.iter().copied())
        .collect();
    let stale_sleeping: Vec<NodeId> = inner
        .style
        .auto_quarantine()
        .entries
        .iter()
        .filter(|(&id, e)| e.sleeping && !live_items.contains(&id))
        .map(|(&id, _)| id)
        .collect();
    let mut stale = WakeOutcome::default();
    for id in stale_sleeping {
        stale.merge(wake_single_node(inner, id, true));
    }
    let aq = inner.style.auto_quarantine_mut();
    aq.entries.retain(|id, _| live_items.contains(id));
    aq.cached_containers = cached;
    aq.needs_rescan = false;
    stale
}

fn record_scan_snapshot(inner: &mut ViewTreeInner, vw: f32, vh: f32) {
    let scrolls: HashMap<NodeId, (f32, f32)> = inner
        .style
        .auto_quarantine()
        .cached_containers
        .iter()
        .map(|(cid, _)| {
            (
                *cid,
                inner
                    .scroll(*cid)
                    .map_or((0.0, 0.0), |s| (s.scroll_x, s.scroll_y)),
            )
        })
        .collect();
    let root_clip = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: vw,
        height: vh,
    };
    let views: HashMap<NodeId, ContainerViewSnapshot> = inner
        .style
        .auto_quarantine()
        .cached_containers
        .iter()
        .filter_map(|(cid, _)| container_view_snapshot(inner, *cid, root_clip).map(|v| (*cid, v)))
        .collect();
    let rects: HashMap<NodeId, LayoutRect> = views.iter().map(|(&cid, v)| (cid, v.cb)).collect();
    let (focus, ime) = (
        inner.a11y_engine.focused_id(),
        inner.interaction.ime_target(),
    );
    let aq = inner.style.auto_quarantine_mut();
    aq.last_scrolls = scrolls;
    aq.last_container_rects = rects;
    aq.last_container_views = views;
    aq.last_viewport = (vw, vh);
    aq.last_focus = focus;
    aq.last_ime_target = ime;
}

fn plan_quarantine_deltas(
    inner: &ViewTreeInner,
    protected: &HashSet<NodeId>,
    (vw, vh): (f32, f32),
) -> (Vec<NodeId>, Vec<(NodeId, NodeId)>) {
    let root_clip = LayoutRect {
        x: 0.0,
        y: 0.0,
        width: vw,
        height: vh,
    };
    let (mut to_wake, mut to_sleep) = (Vec::new(), Vec::new());
    for (cid, items) in &inner.style.auto_quarantine().cached_containers {
        let view = resolve_container_view(inner, *cid, root_clip);
        for &item_id in items {
            let Some(node) = inner.node(item_id) else {
                continue;
            };
            let was_sleeping = node.is_quarantined();
            let mut scrolled = node.world_rect;
            scrolled.x -= view.scroll.0;
            scrolled.y -= view.scroll.1;
            let item_paint = inner.active_transition_paint(item_id, node.style.paint);
            let item_has_3d = super::viewport_quarantine_geom::paint_uses_3d(&item_paint, scrolled);
            let item_aff = view.affine
                * item_paint.effective_affine_for_rect(
                    scrolled.x,
                    scrolled.y,
                    scrolled.width,
                    scrolled.height,
                );
            let screen_rect = crate::view_tree::hit_test::transform_rect_aabb(item_aff, scrolled);
            let want_sleep = !view.has_3d
                && !item_has_3d
                && !protected.contains(&item_id)
                && !node.has_fixed_or_top_layer_descendant()
                && !inner.style.content_visibility().contains(item_id)
                && should_item_sleep(screen_rect, (0.0, 0.0), view.clip, was_sleeping);
            if was_sleeping && !want_sleep {
                to_wake.push(item_id);
            } else if !was_sleeping && want_sleep {
                to_sleep.push((item_id, *cid));
            }
        }
    }
    (to_wake, to_sleep)
}

fn apply_quarantine_deltas(
    inner: &mut ViewTreeInner,
    to_wake: &[NodeId],
    to_sleep: &[(NodeId, NodeId)],
    mut outcome: WakeOutcome,
) -> bool {
    for &id in to_wake {
        outcome.merge(wake_single_node(inner, id, false));
    }
    for &(id, scroll_container) in to_sleep {
        sleep_single_node(inner, id, scroll_container);
    }
    if outcome.need_restyle {
        flush_pending_restyle(inner);
    }
    let (vw, vh) = inner.style.last_viewport();
    let need_relayout = outcome.need_relayout || inner.layout_engine.needs_layout(vw, vh);
    if !need_relayout && !to_wake.is_empty() {
        for root_id in inner.dom.roots().to_vec() {
            crate::view_tree::hit_test::update_world_rects_recursive(inner, root_id, 0.0, 0.0);
        }
    }
    need_relayout
}

fn sleep_single_node(inner: &mut ViewTreeInner, id: NodeId, scroll_container: NodeId) {
    let Some((taffy_node, stylo_node)) = inner.node(id).map(|n| (n.taffy_node, n.stylo_node))
    else {
        return;
    };
    let Some((cw, ch)) = read_content_box_size(inner, taffy_node) else {
        return;
    };
    if cw <= 0.0 && ch <= 0.0 {
        return;
    }
    if let Some(n) = inner.node_mut(id) {
        n.set_quarantined(true);
    }
    inner.dom.clear_subtree_cached_text_layouts(id);
    if let Some(sid) = stylo_node {
        let _ = inner.style.stylo_mut().set_subtree_quarantined(sid, true);
    }
    if let Some(tn) = taffy_node {
        let _ = inner.layout_engine.set_quarantine_skip(
            tn,
            true,
            (Some(cw), Some(ch)),
            QuarantineInvalidation::PreserveLayout,
        );
        inner.layout_engine.evict_subtree_caches(tn);
    }
    inner.style.auto_quarantine_mut().entries.insert(
        id,
        QuarantinedEntry {
            sleeping: true,
            deferred_layout_dirty: false,
            scroll_container,
        },
    );
}

#[must_use = "Callers must propagate restyle and relayout flags from woken nodes"]
fn wake_single_node(inner: &mut ViewTreeInner, id: NodeId, force_relayout: bool) -> WakeOutcome {
    let prev = inner.style.auto_quarantine_mut().entries.remove(&id);
    let deferred_layout = force_relayout || prev.is_some_and(|e| e.deferred_layout_dirty);
    let Some((taffy_node, stylo_node)) = inner.node(id).map(|n| (n.taffy_node, n.stylo_node))
    else {
        return WakeOutcome::default();
    };
    if let Some(n) = inner.node_mut(id) {
        n.set_quarantined(false);
    }
    let need_restyle =
        stylo_node.is_some_and(|sid| inner.style.stylo_mut().set_subtree_quarantined(sid, false));
    if need_restyle {
        inner.style.mark_stylo_dirty();
    }
    if let Some(tn) = taffy_node {
        let invalidation = if deferred_layout {
            QuarantineInvalidation::MarkDirty
        } else {
            QuarantineInvalidation::PreserveLayout
        };
        let _ = inner
            .layout_engine
            .set_quarantine_skip(tn, false, (None, None), invalidation);
    }
    inner.mark_node_structure_dirty(id);
    WakeOutcome {
        need_restyle,
        need_relayout: deferred_layout,
    }
}

#[cfg(test)]
mod tests {
    use crate::scene::PaintScene;
    use crate::view_tree::{Mods, NodeId, ViewTree};
    use krui_style::Color;

    fn mount_long_list(count: usize, extra_attr: &str) -> (ViewTree, NodeId, Vec<NodeId>) {
        let mut tree = ViewTree::new();
        tree.set_unstyled(true);
        tree.set_document_stylesheets(&[
            ".sc { width: 400px; height: 400px; overflow-y: auto; display: flex; flex-direction: column; }
             .row { width: 400px; height: 80px; flex-shrink: 0; display: flex; flex-direction: row; background: #1e293b; color: #f8fafc; }
             .lbl { font-size: 14px; }"
        ]);
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let sc = tree.create_element_node(
            Some(root),
            "div",
            Some("sc".into()),
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(sc, &["sc"]);
        if !extra_attr.is_empty() {
            tree.set_node_attr(sc, extra_attr, "true");
        }
        let mut rows = Vec::with_capacity(count);
        for i in 0..count {
            let row = tree.create_element_node(
                Some(sc),
                "div",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            tree.set_element_classes(row, &["row"]);
            let lbl = tree.create_element_node(
                Some(row),
                "span",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            tree.set_element_classes(lbl, &["lbl"]);
            tree.set_static_text(lbl, &format!("Row {i}"));
            rows.push(row);
        }
        (tree, sc, rows)
    }

    #[test]
    fn offscreen_quarantine_engages_and_preserves_exact_scroll_extent() {
        let (mut tree, sc, rows) = mount_long_list(160, "");
        let mut scene = PaintScene::new(400, 400, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(400, 400, &mut scene));
        let expected_max = 160.0 * 80.0 - 400.0;
        let actual_max = tree
            .inner
            .borrow()
            .scroll(sc)
            .map_or(0.0, |s| s.cached_max_scroll_y);
        assert!(
            (actual_max - expected_max).abs() <= 1.0,
            "expected {expected_max}, got {actual_max}"
        );
        let inner = tree.inner.borrow();
        assert!(!inner.dom.node_flags_quarantined(rows[0]));
        assert!(inner.dom.node_flags_quarantined(rows[150]));
    }

    #[test]
    fn scrolling_wakes_offscreen_items_with_zero_relayouts() {
        let (mut tree, _sc, rows) = mount_long_list(160, "");
        let mut scene = PaintScene::new(400, 400, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(400, 400, &mut scene));
        let base_relayouts = tree.relayout_passes();
        for _ in 0..20 {
            let _ = tree.dispatch_wheel(100.0, 100.0, 0.0, -560.0, Mods::default());
            let (did_relayout, _) = tree.build_paint_scene_with_damage_into(400, 400, &mut scene);
            assert!(!did_relayout, "clean scroll must trigger 0 relayouts");
        }
        assert_eq!(tree.relayout_passes(), base_relayouts);
        assert!(!tree.inner.borrow().dom.node_flags_quarantined(rows[135]));
    }

    #[test]
    fn deferred_style_update_applies_upon_scrolling_into_view() {
        let (mut tree, _sc, rows) = mount_long_list(160, "");
        let mut scene = PaintScene::new(400, 400, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(400, 400, &mut scene));
        tree.set_document_stylesheets(&[
            ".sc { width: 400px; height: 400px; overflow-y: auto; display: flex; flex-direction: column; }
             .row { width: 400px; height: 80px; flex-shrink: 0; display: flex; flex-direction: row; background: #22c55e; color: #f8fafc; }
             .lbl { font-size: 14px; }"
        ]);
        drop(tree.build_paint_scene_with_damage_into(400, 400, &mut scene));
        assert!(tree.inner.borrow().dom.node_flags_quarantined(rows[150]));
        for _ in 0..24 {
            let _ = tree.dispatch_wheel(100.0, 100.0, 0.0, -560.0, Mods::default());
            drop(tree.build_paint_scene_with_damage_into(400, 400, &mut scene));
        }
        let st = tree.node_computed_style(rows[150]).expect("woken style");
        assert_eq!(
            st.paint.background_color,
            Color {
                r: 0x22,
                g: 0xc5,
                b: 0x5e,
                a: 255,
            }
        );
    }

    #[test]
    fn opt_out_api_and_attribute_disable_quarantine() {
        let (mut tree, _sc, rows) = mount_long_list(160, "");
        tree.set_auto_quarantine_enabled(false);
        let mut scene = PaintScene::new(400, 400, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(400, 400, &mut scene));
        assert!(!tree.inner.borrow().dom.node_flags_quarantined(rows[150]));

        let (mut tree2, _sc2, rows2) = mount_long_list(160, "data-krui-no-quarantine");
        drop(tree2.build_paint_scene_with_damage_into(400, 400, &mut scene));
        assert!(!tree2.inner.borrow().dom.node_flags_quarantined(rows2[150]));
    }

    #[test]
    fn sectioned_scroll_container_quarantines_sections_not_individual_cards() {
        let mut tree = ViewTree::new();
        tree.set_unstyled(true);
        tree.set_document_stylesheets(&[
            ".sc { width: 400px; height: 400px; overflow-y: auto; display: flex; flex-direction: column; }
             .sec { width: 400px; height: 160px; flex-shrink: 0; display: flex; flex-direction: row; flex-wrap: wrap; }
             .card { width: 48px; height: 76px; flex-shrink: 0; background: #1e293b; }"
        ]);
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let sc = tree.create_element_node(
            Some(root),
            "div",
            Some("sc".into()),
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(sc, &["sc"]);
        let mut sections = Vec::with_capacity(150);
        let mut last_sec_first_card = None;
        for sec_idx in 0..150 {
            let sec = tree.create_element_node(
                Some(sc),
                "div",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            tree.set_element_classes(sec, &["sec"]);
            for card_idx in 0..16 {
                let card = tree.create_element_node(
                    Some(sec),
                    "div",
                    None,
                    None,
                    crate::view_tree::ElementRoleFlags::NONE,
                );
                tree.set_element_classes(card, &["card"]);
                if sec_idx == 149 && card_idx == 0 {
                    last_sec_first_card = Some(card);
                }
            }
            sections.push(sec);
        }
        let mut scene = PaintScene::new(400, 400, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(400, 400, &mut scene));
        let expected_max = 150.0 * 160.0 - 400.0;
        {
            let inner = tree.inner.borrow();
            let actual_max = inner.scroll(sc).map_or(0.0, |s| s.cached_max_scroll_y);
            assert!(
                (actual_max - expected_max).abs() <= 1.0,
                "expected {expected_max}, got {actual_max}"
            );
            assert!(!inner.dom.node_flags_quarantined(sections[0]));
            assert!(inner.dom.node_flags_quarantined(sections[149]));
            let card0 = last_sec_first_card.expect("last section card");
            assert!(
                !inner.dom.node_flags_quarantined(card0),
                "section must be the quarantine unit rather than individual descendant cards"
            );
        }
        let base_relayouts = tree.relayout_passes();
        for _ in 0..42 {
            let _ = tree.dispatch_wheel(100.0, 100.0, 0.0, -560.0, Mods::default());
            let (did_relayout, _) = tree.build_paint_scene_with_damage_into(400, 400, &mut scene);
            assert!(!did_relayout, "clean scroll must trigger 0 relayouts");
        }
        assert_eq!(tree.relayout_passes(), base_relayouts);
        assert!(!tree
            .inner
            .borrow()
            .dom
            .node_flags_quarantined(sections[148]));
    }

    #[test]
    fn disabling_quarantine_container_restyles_and_relayouts_stale_nodes_same_frame() {
        let (mut tree, sc, rows) = mount_long_list(160, "");
        let mut scene = PaintScene::new(400, 400, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(400, 400, &mut scene));
        assert!(tree.inner.borrow().dom.node_flags_quarantined(rows[150]));

        tree.set_document_stylesheets(&[
            ".sc { width: 400px; height: 400px; overflow-y: auto; display: flex; flex-direction: column; }
             .row { width: 400px; height: 100px; flex-shrink: 0; display: flex; flex-direction: row; background: #ef4444; color: #f8fafc; }
             .lbl { font-size: 14px; }"
        ]);
        drop(tree.build_paint_scene_with_damage_into(400, 400, &mut scene));
        assert!(tree.inner.borrow().dom.node_flags_quarantined(rows[150]));

        tree.set_node_attr(sc, "data-krui-no-quarantine", "true");
        let relayouts_before = tree.relayout_passes();
        let (did_relayout, _) = tree.build_paint_scene_with_damage_into(400, 400, &mut scene);

        assert!(!tree.inner.borrow().dom.node_flags_quarantined(rows[150]));
        assert!(did_relayout);
        assert!(tree.relayout_passes() > relayouts_before);
        let st = tree
            .node_computed_style(rows[150])
            .expect("restyled stale row");
        assert_eq!(
            st.paint.background_color,
            Color {
                r: 0xef,
                g: 0x44,
                b: 0x44,
                a: 255,
            }
        );
        let layout = tree.node_layout(rows[150]).expect("relayout stale row");
        assert!(
            (layout.height - 100.0).abs() <= 0.5,
            "got {}",
            layout.height
        );
    }

    #[test]
    fn padding_and_border_scroll_container_does_not_dirty_sleeping_entries() {
        let (mut tree, _sc, rows) = mount_long_list(160, "");
        tree.set_document_stylesheets(&[
            ".sc { width: 400px; height: 400px; padding: 12px; border: 4px solid #333333; overflow-y: auto; display: flex; flex-direction: column; }
             .row { width: 360px; height: 100px; flex-shrink: 0; display: flex; flex-direction: row; }
             .lbl { font-size: 14px; }"
        ]);
        let mut scene = PaintScene::new(400, 400, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(400, 400, &mut scene));
        let mut inner = tree.inner.borrow_mut();
        assert!(inner
            .style
            .auto_quarantine()
            .entries
            .contains_key(&rows[150]));
        for entry in inner.style.auto_quarantine_mut().entries.values_mut() {
            entry.deferred_layout_dirty = false;
        }
        super::mark_dirty_sleeping_containers(&mut inner, 400.0, 400.0);
        assert!(inner
            .style
            .auto_quarantine()
            .entries
            .values()
            .filter(|e| e.sleeping)
            .all(|e| !e.deferred_layout_dirty));
    }
}
