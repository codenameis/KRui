//! Central pointer capture, focus-origin tracking (`:focus-visible`), selection ownership,
//! `Tab` anchor continuation, multi-click detection, and drag-outside autoscroll ticks.

use crate::view_tree::focus_pointer::{apply_pointer_down_at_opts, PointerCallback};
use crate::view_tree::hit_test::node_contains_screen_point;
use crate::view_tree::key_routing::Mods;
use crate::view_tree::node::{is_node_text_selectable, FocusOrigin, NodeId};
use crate::view_tree::paint_text_decorations::apply_text_selection_drag;
use crate::view_tree::pointer_events::{
    build_pointer_event_for_node, PointerButton, PointerEventMeta,
};
use crate::view_tree::scroll::try_start_scrollbar_pointer_down;
use crate::view_tree::select_popup::hit_select_popup_row;
use crate::view_tree::text_selection_granularity::compute_drag_autoscroll_step;
use crate::view_tree::{A11yId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::batch;
use krui_style::DisplayMode;

const MULTI_CLICK_MAX_MS: u64 = 500;
const MULTI_CLICK_MAX_DIST_PX: f32 = 4.0;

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

/// Platform-agnostic click cadence tracker for double- and triple-click selection.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct MultiClickTracker {
    last_pos: (f32, f32),
    last_ms: u64,
    last_node: Option<NodeId>,
    count: u8,
}

impl MultiClickTracker {
    #[inline]
    pub(super) fn last_node(&self) -> Option<NodeId> {
        self.last_node
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn record_click(
        &mut self,
        node: Option<NodeId>,
        x: f32,
        y: f32,
        timestamp_ms: Option<u64>,
    ) -> u8 {
        let Some(ts) = timestamp_ms else {
            self.reset();
            return 1;
        };
        let within_time = ts.saturating_sub(self.last_ms) <= MULTI_CLICK_MAX_MS;
        let within_dist =
            (x - self.last_pos.0).hypot(y - self.last_pos.1) <= MULTI_CLICK_MAX_DIST_PX;
        if node.is_some() && node == self.last_node && within_time && within_dist {
            self.count = if self.count >= 3 { 1 } else { self.count + 1 };
        } else {
            self.count = 1;
        }
        self.last_node = node;
        self.last_pos = (x, y);
        self.last_ms = ts;
        self.count
    }
}

impl ViewTreeInner {
    pub(crate) fn is_node_focus_visible(&self, id: NodeId) -> bool {
        if self.a11y_engine.focused_id() != Some(A11yId::from(id).0) {
            return false;
        }
        self.node(id).is_some_and(|n| {
            !n.is_disabled()
                && (self.interaction.focus_origin() == FocusOrigin::Keyboard
                    || n.role.is_text_editable())
        })
    }

    pub(crate) fn is_node_active_visual(&self, id: NodeId) -> bool {
        let direct = self.interaction.pressed_node() == Some(id);
        let forwarded =
            !direct
                && self.interaction.pressed_node().and_then(|pid| {
                    crate::view_tree::controls::resolve_label_target_node(self, pid)
                }) == Some(id);
        if !direct && !forwarded {
            return false;
        }
        let Some(n) = self.node(id) else {
            return false;
        };
        if n.is_disabled() {
            return false;
        }
        if direct && self.interaction.pointer_capture() == Some(id) {
            self.interaction.pointer_inside_captured()
                || n.role == SemanticRole::Slider
                || self.interaction.selecting_node() == Some(id)
                || self
                    .interaction
                    .scrollbar_drag()
                    .is_some_and(|(sid, _)| sid == id)
        } else {
            true
        }
    }

    pub(crate) fn clear_selection_on_node(&mut self, id: NodeId) -> bool {
        if let Some(ed) = self.dom.text_edit_mut(id) {
            if ed.selection_anchor_char_idx.take().is_some() {
                self.mark_node_paint_only_dirty(id);
                return true;
            }
        }
        false
    }

    pub(crate) fn clear_other_text_selections(&mut self, keep: Option<NodeId>) -> bool {
        let mut changed = false;
        for (&id, ed) in self.dom.text_edits_iter_mut() {
            if Some(id) != keep && ed.selection_anchor_char_idx.take().is_some() {
                changed = true;
            }
        }
        if changed {
            self.mark_dirty();
        }
        changed
    }

    pub(crate) fn apply_captured_pointer_move_opts(
        &mut self,
        cap_id: NodeId,
        x: f32,
        y: f32,
        delta: (f32, f32),
        mods: Mods,
    ) -> (Option<PointerCallback>, bool) {
        let inside = node_contains_screen_point(self, cap_id, x, y);
        let mut changed = false;
        if self.interaction.pointer_capture() == Some(cap_id)
            && self.interaction.pointer_inside_captured() != inside
        {
            self.interaction.set_pointer_inside_captured(inside);
            crate::view_tree::sync::notify_selector_state_change(self, cap_id);
            changed = true;
        }
        let new_hover = inside.then_some(cap_id);
        if set_hovered_node_and_notify(self, new_hover) {
            changed = true;
        }
        crate::view_tree::pointer_vars::update_hover_pointer_coords(
            self,
            self.interaction.hovered_node(),
            x,
            y,
        );
        if changed {
            self.mark_hover_state_changed();
        }
        let cb = self
            .node(cap_id)
            .is_some_and(|n| !n.is_disabled())
            .then(|| {
                let ev = build_pointer_event_for_node(
                    self,
                    cap_id,
                    (x, y),
                    delta,
                    PointerEventMeta {
                        button: PointerButton::Primary,
                        click_count: 0,
                        mods,
                    },
                );
                self.listeners(cap_id)
                    .and_then(|l| l.on_pointer_move.clone())
                    .map(|cb| (cb, ev))
            })
            .flatten();
        (cb, changed)
    }

    /// Synchronizes `focus_origin`, `tab_anchor_node`, and `selection_owner` after focus transition.
    pub(crate) fn sync_focus_origin_and_selection(
        &mut self,
        new_focus: Option<NodeId>,
        origin: FocusOrigin,
    ) {
        if let Some(nid) = new_focus {
            self.interaction.set_focus_origin(origin);
            self.interaction.set_tab_anchor_node(Some(nid));
            if self.interaction.selection_owner() != Some(nid) {
                if let Some(prev_sel) = self.interaction.take_selection_owner() {
                    self.clear_selection_on_node(prev_sel);
                }
                if self.node(nid).is_some_and(is_node_text_selectable) {
                    self.interaction.set_selection_owner(Some(nid));
                }
            }
            self.mark_node_paint_only_dirty(nid);
        } else if origin != FocusOrigin::Pointer {
            self.interaction.set_focus_origin(FocusOrigin::Programmatic);
        }
    }

    /// Assigns `selection_owner` and `tab_anchor_node` after pointer-down without stealing keyboard focus for non-focusable selectable nodes.
    pub(crate) fn apply_pointer_selection_ownership(
        &mut self,
        target: NodeId,
        selectable: bool,
        new_focus: Option<NodeId>,
    ) {
        self.interaction.set_tab_anchor_node(Some(target));
        if selectable && new_focus.is_none() {
            if self.interaction.selection_owner() != Some(target) {
                if let Some(prev) = self.interaction.take_selection_owner() {
                    self.clear_selection_on_node(prev);
                }
                self.interaction.set_selection_owner(Some(target));
            }
            self.mark_dirty();
        } else if !selectable && new_focus.is_none() {
            if let Some(prev) = self.interaction.take_selection_owner() {
                self.clear_selection_on_node(prev);
            }
        }
    }

    pub(crate) fn resolve_tab_target_from_anchor(&self, shift: bool) -> Option<NodeId> {
        let anchor = self.interaction.tab_anchor_node()?;
        let mut scan = TabAnchorScan {
            anchor,
            seen_anchor: false,
            first: None,
            last: None,
            last_before: None,
            first_after: None,
        };
        for &root_id in self.dom.roots() {
            scan_tab_anchor_subtree(self, root_id, &mut scan);
        }
        if !scan.seen_anchor {
            return None;
        }
        if shift {
            scan.last_before.or(scan.last)
        } else {
            scan.first_after.or(scan.first)
        }
    }
}

struct TabAnchorScan {
    anchor: NodeId,
    seen_anchor: bool,
    first: Option<NodeId>,
    last: Option<NodeId>,
    last_before: Option<NodeId>,
    first_after: Option<NodeId>,
}

fn scan_tab_anchor_subtree(inner: &ViewTreeInner, node_id: NodeId, scan: &mut TabAnchorScan) {
    let Some(n) = inner.node(node_id) else {
        return;
    };
    if n.is_anchor() || n.style.layout.display == DisplayMode::None {
        return;
    }
    if node_id == scan.anchor {
        scan.seen_anchor = true;
    }
    if !n.is_disabled() && n.role.is_focusable() {
        if scan.first.is_none() {
            scan.first = Some(node_id);
        }
        scan.last = Some(node_id);
        if scan.seen_anchor && node_id != scan.anchor && scan.first_after.is_none() {
            scan.first_after = Some(node_id);
        } else if !scan.seen_anchor {
            scan.last_before = Some(node_id);
        }
    }
    for &child_id in &n.children {
        scan_tab_anchor_subtree(inner, child_id, scan);
    }
}

pub(crate) fn run_pointer_down(
    tree: &ViewTree,
    x: f32,
    y: f32,
    mods: Mods,
    timestamp_ms: Option<u64>,
) -> bool {
    let mut scroll_cb = None;
    let (focus_cbs, slider_act, ptr_down_cb, changed) = {
        let mut inner = tree.inner.borrow_mut();
        if hit_select_popup_row(&inner, x, y).is_none() {
            if let Some(scb) = try_start_scrollbar_pointer_down(&mut inner, x, y) {
                inner.interaction.set_last_pointer_pos(Some((x, y)));
                if let Some((sid, _)) = inner.interaction.scrollbar_drag() {
                    inner.interaction.set_pointer_capture(Some(sid));
                    inner.interaction.set_pointer_inside_captured(true);
                }
                scroll_cb = scb;
                (Default::default(), None, None, true)
            } else {
                apply_pointer_down_at_opts(&mut inner, x, y, mods, timestamp_ms)
            }
        } else {
            apply_pointer_down_at_opts(&mut inner, x, y, mods, timestamp_ms)
        }
    };
    if let Some(cb) = scroll_cb {
        batch(|| cb());
    }
    focus_cbs.invoke();
    if let Some(act) = slider_act {
        act.invoke();
    }
    if let Some((cb, ev)) = ptr_down_cb {
        batch(|| cb(ev));
    }
    changed
}

impl ViewTree {
    /// Returns the node currently holding pointer capture, if any.
    pub fn captured_pointer_node(&self) -> Option<NodeId> {
        self.inner.borrow().interaction.pointer_capture()
    }

    /// Assigns pointer capture to `node_id` if it is live and not disabled.
    pub fn set_pointer_capture(&mut self, node_id: NodeId) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner
            .node(node_id)
            .is_none_or(|n| n.is_anchor() || n.is_disabled())
        {
            return false;
        }
        inner.interaction.set_pointer_capture(Some(node_id));
        let inside = inner
            .interaction
            .last_pointer_pos()
            .is_some_and(|(x, y)| node_contains_screen_point(&inner, node_id, x, y));
        inner.interaction.set_pointer_inside_captured(inside);
        true
    }

    /// Releases active pointer capture without emitting a click event.
    pub fn release_pointer_capture(&mut self) -> bool {
        let mut inner = self.inner.borrow_mut();
        let cap_opt = inner.interaction.take_pointer_capture();
        let had = cap_opt.is_some();
        if inner.interaction.pointer_inside_captured() || had {
            inner.interaction.set_pointer_inside_captured(false);
            if let Some(cid) = cap_opt {
                crate::view_tree::sync::notify_selector_state_change(&mut inner, cid);
            }
            inner.mark_dirty();
        }
        had
    }

    /// Returns the node that currently owns text selection (`<input>`, `<textarea>`, or selectable `<p>`).
    pub fn selection_owner(&self) -> Option<NodeId> {
        self.inner.borrow().interaction.selection_owner()
    }

    /// Returns `true` when `node_id` matches `:focus-visible` (keyboard `Tab` or text-editable focus).
    pub fn is_focus_visible(&self, node_id: NodeId) -> bool {
        self.inner.borrow().is_node_focus_visible(node_id)
    }

    /// Dispatches a pointer-down with modifier flags (supporting `Shift+Click` selection extension).
    pub fn dispatch_pointer_down_with_mods(&mut self, x: f32, y: f32, mods: Mods) -> bool {
        run_pointer_down(self, x, y, mods, None)
    }

    /// Dispatches a pointer-down with modifier flags and millisecond timestamp (enabling double/triple click).
    pub fn dispatch_pointer_down_with_mods_at_time(
        &mut self,
        x: f32,
        y: f32,
        mods: Mods,
        timestamp_ms: u64,
    ) -> bool {
        run_pointer_down(self, x, y, mods, Some(timestamp_ms))
    }

    /// Handles pointer leaving the viewport (`CursorLeft`), clearing non-captured hover state.
    pub fn dispatch_pointer_leave(&mut self) -> bool {
        let mut inner = self.inner.borrow_mut();
        let mut changed = set_hovered_node_and_notify(&mut inner, None);
        crate::view_tree::pointer_vars::update_hover_pointer_coords(
            &mut inner, None, -10_000.0, -10_000.0,
        );
        if let Some(cid) = inner.interaction.pointer_capture() {
            if inner.interaction.pointer_inside_captured() {
                inner.interaction.set_pointer_inside_captured(false);
                crate::view_tree::sync::notify_selector_state_change(&mut inner, cid);
                changed = true;
            }
        }
        if changed {
            if inner.dirty.tooltip_drawn_last_frame() {
                inner.mark_dirty();
            } else {
                inner.mark_restyle_pending();
            }
        }
        changed
    }

    /// Cancels active pointer capture, pressed controls, and drag states without activating clicks.
    pub fn dispatch_pointer_cancel(&mut self) -> bool {
        let mut inner = self.inner.borrow_mut();
        let changed = inner.interaction.cancel_pointer_interactions();
        if changed {
            inner.mark_dirty();
        }
        changed
    }

    /// Returns `true` while an active pointer-captured text selection drag is in progress.
    pub fn is_text_drag_selecting(&self) -> bool {
        let inner = self.inner.borrow();
        let Some(nid) = inner.interaction.selecting_node() else {
            return false;
        };
        inner.interaction.pointer_capture() == Some(nid)
            && inner.node(nid).is_some_and(is_node_text_selectable)
    }

    /// Advances edge autoscroll and extends text selection while pointer drag pauses outside bounds.
    pub fn tick_pointer_drag_autoscroll(&mut self, dt_secs: f32) -> bool {
        let dt = dt_secs.clamp(0.0, 0.1);
        if dt <= 0.0 {
            return false;
        }
        let mut inner = self.inner.borrow_mut();
        let Some(nid) = inner.interaction.selecting_node() else {
            return false;
        };
        let Some((px, py)) = inner.interaction.last_pointer_pos() else {
            return false;
        };
        let (dx, dy) = compute_drag_autoscroll_step(&mut inner, nid, (px, py), dt);
        if dx == 0.0 && dy == 0.0 {
            return false;
        }
        let _ = apply_text_selection_drag(&mut inner, px, py);
        inner.mark_dirty();
        true
    }
}

fn collect_hover_chain(inner: &ViewTreeInner, start: Option<NodeId>) -> Vec<NodeId> {
    let mut chain = Vec::with_capacity(8);
    let mut cur = start;
    for _ in 0..64 {
        let Some(nid) = cur else { break };
        chain.push(nid);
        cur = inner.node(nid).and_then(|n| n.parent);
    }
    chain
}

/// Updates `inner.hovered_node` and invalidates selectors for every ancestor/leaf entering or
/// leaving the hovered ancestor chain (needed for CSS `group-hover` / ancestor `:hover` rules).
pub(crate) fn set_hovered_node_and_notify(
    inner: &mut ViewTreeInner,
    new_hover: Option<NodeId>,
) -> bool {
    let prev = inner.interaction.hovered_node();
    if prev == new_hover {
        return false;
    }
    let old_chain = collect_hover_chain(inner, prev);
    let new_chain = collect_hover_chain(inner, new_hover);
    inner.interaction.set_hovered_node(new_hover);
    if old_chain.len() < 64 && new_chain.len() < 64 {
        let common_suffix = old_chain
            .iter()
            .rev()
            .zip(new_chain.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let old_diff = &old_chain[..old_chain.len() - common_suffix];
        let new_diff = &new_chain[..new_chain.len() - common_suffix];
        for &nid in old_diff.iter().chain(new_diff.iter()) {
            crate::view_tree::transitions::commit_node_transitions_from_style(inner, nid, None);
        }
        for &nid in old_diff.iter().chain(new_diff.iter()) {
            let _ = crate::view_tree::sync::notify_single_node_selector_state(inner, nid);
        }
    } else {
        for &nid in old_chain.iter().chain(new_chain.iter()) {
            if !(old_chain.contains(&nid) && new_chain.contains(&nid)) {
                crate::view_tree::transitions::commit_node_transitions_from_style(inner, nid, None);
            }
        }
        for &nid in &old_chain {
            if !new_chain.contains(&nid) {
                crate::view_tree::sync::notify_selector_state_change(inner, nid);
            }
        }
        for &nid in &new_chain {
            if !old_chain.contains(&nid) {
                crate::view_tree::sync::notify_selector_state_change(inner, nid);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use crate::scene::PaintScene;
    use crate::view_tree::ViewTree;

    #[test]
    fn hover_diff_updates_divergent_sibling_branches_and_preserves_shared_ancestors() {
        let mut tree = ViewTree::new();
        tree.add_author_stylesheet(
            r#"
            .root { display: flex; gap: 10px; background-color: #101010; }
            .root:hover { background-color: #202020; }
            .btn { width: 80px; height: 40px; background-color: #303030; }
            .btn:hover { background-color: #909090; }
            "#,
        );
        let root = tree.create_element_node(None, "div", None, None, false, false, false, false);
        tree.set_element_classes(root, &["root"]);
        let left =
            tree.create_element_node(Some(root), "button", None, None, true, false, false, false);
        tree.set_element_classes(left, &["btn"]);
        let right =
            tree.create_element_node(Some(root), "button", None, None, true, false, false, false);
        tree.set_element_classes(right, &["btn"]);

        let mut scene = PaintScene::new(300, 120, krui_style::Color::BLACK);
        let _ = tree.build_paint_scene_with_damage_into(300, 120, &mut scene);

        assert!(tree.dispatch_pointer_move(20.0, 20.0));
        let _ = tree.build_paint_scene_with_damage_into(300, 120, &mut scene);
        assert!(tree.dispatch_pointer_move(110.0, 20.0));
        let _ = tree.build_paint_scene_with_damage_into(300, 120, &mut scene);
        let inner = tree.inner.borrow();
        assert_eq!(inner.interaction.hovered_node(), Some(right));
        assert!(inner
            .node(root)
            .unwrap()
            .last_stylo_state
            .intersects(krui_css_engine::DomElementState::HOVER));
        assert!(inner
            .node(right)
            .unwrap()
            .last_stylo_state
            .intersects(krui_css_engine::DomElementState::HOVER));
        assert!(!inner
            .node(left)
            .unwrap()
            .last_stylo_state
            .intersects(krui_css_engine::DomElementState::HOVER));
    }
}
