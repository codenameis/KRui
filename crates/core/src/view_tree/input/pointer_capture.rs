//! Central pointer capture, focus-origin tracking (`:focus-visible`), selection ownership,
//! `Tab` anchor continuation, multi-click detection, and drag-outside autoscroll ticks.

mod focus_tab;
pub(crate) use self::focus_tab::{run_pointer_down, set_hovered_node_and_notify};
use crate::view_tree::focus_pointer::PointerCallback;
use crate::view_tree::hit_test::node_contains_screen_point;
use crate::view_tree::key_routing::Mods;
use crate::view_tree::node::{is_node_text_selectable, FocusOrigin, NodeId};
use crate::view_tree::pointer_events::{
    build_pointer_event_for_node, PointerButton, PointerEventMeta,
};
use crate::view_tree::{A11yId, ViewTreeInner};
use krui_a11y::SemanticRole;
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
        let allowed_order = crate::view_tree::focus_pointer::collect_enabled_focusable_order(self);
        if allowed_order.is_empty() {
            return None;
        }
        let allowed: std::collections::HashSet<u64> = allowed_order.iter().copied().collect();
        let mut topmost_modal = None;
        for &root_id in self.dom.roots() {
            crate::view_tree::controls::semantics::find_last_visible_modal_dialog(
                self,
                root_id,
                &mut topmost_modal,
            );
        }
        let mut scan = TabAnchorScan {
            anchor,
            seen_anchor: false,
            first: None,
            last: None,
            last_before: None,
            first_after: None,
        };
        if let Some(dlg_id) = topmost_modal {
            scan_tab_anchor_subtree(self, dlg_id, &allowed, &mut scan);
        } else {
            for &root_id in self.dom.roots() {
                scan_tab_anchor_subtree(self, root_id, &allowed, &mut scan);
            }
        }
        if !scan.seen_anchor {
            return if topmost_modal.is_some() {
                if shift {
                    scan.last
                } else {
                    scan.first
                }
            } else {
                None
            };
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

fn scan_tab_anchor_subtree(
    inner: &ViewTreeInner,
    node_id: NodeId,
    allowed: &std::collections::HashSet<u64>,
    scan: &mut TabAnchorScan,
) {
    let Some(n) = inner.node(node_id) else {
        return;
    };
    if n.is_anchor()
        || n.style.layout.display == DisplayMode::None
        || crate::view_tree::controls::semantics::is_node_semantically_hidden(inner, node_id)
    {
        return;
    }
    if node_id == scan.anchor {
        scan.seen_anchor = true;
    }
    if allowed.contains(&A11yId::from(node_id).0) {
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
        scan_tab_anchor_subtree(inner, child_id, allowed, scan);
    }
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
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(root, &["root"]);
        let left = tree.create_element_node(
            Some(root),
            "button",
            None,
            None,
            crate::view_tree::ElementRoleFlags::BUTTON,
        );
        tree.set_element_classes(left, &["btn"]);
        let right = tree.create_element_node(
            Some(root),
            "button",
            None,
            None,
            crate::view_tree::ElementRoleFlags::BUTTON,
        );
        tree.set_element_classes(right, &["btn"]);

        let mut scene = PaintScene::new(300, 120, krui_style::Color::BLACK);
        drop(tree.build_paint_scene_with_damage_into(300, 120, &mut scene));

        assert!(tree.dispatch_pointer_move(20.0, 20.0));
        drop(tree.build_paint_scene_with_damage_into(300, 120, &mut scene));
        assert!(tree.dispatch_pointer_move(110.0, 20.0));
        drop(tree.build_paint_scene_with_damage_into(300, 120, &mut scene));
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
