//! Accessibility ID conversion (`A11yId` <-> `NodeId`), neutral `AccessTree` generation, and optional `accesskit` bridge.

use crate::view_tree::clip_shape::transform_rect_aabb;
use crate::view_tree::controls::{
    activate_control_node, format_range_value, quantize_range_value, sanitize_range_bounds,
};
use crate::view_tree::form_submit::invoke_post_activation_actions;
use crate::view_tree::grapheme::{push_undo_snapshot, sanitize_single_line_text};
use crate::view_tree::ime_actions::resolve_ime_local_caret_rect;
pub(crate) use crate::view_tree::node::A11yId;
use crate::view_tree::style_bridge::content_box::sync_node_text_context;
use crate::view_tree::style_bridge::semantic_visibility::{
    is_node_a11y_visible, refresh_control_validity_if_needed,
};
use crate::view_tree::style_bridge::world_geom::{
    effective_node_world_matrix_and_rect, effective_node_world_matrix_rect_and_clip,
};
use crate::view_tree::{NodeId, ViewTree};
#[cfg(feature = "accesskit")]
use krui_a11y::accesskit;
use krui_a11y::{
    A11yAction, A11yActionData, A11yActionRequest, A11yNodeDescriptor, AccessTree,
    AccessibilityEngine, SemanticRole,
};
use krui_signals::{Effect, batch};
use krui_style::LayoutRect;
use krui_style::sanitize_untrusted_text;
use std::rc::Rc;

mod tree_build;
use tree_build::{collect_a11y_child_ids, collect_visible_a11y_descriptors};

const DEFAULT_CARET_WIDTH_PX: f32 = 2.0;

impl ViewTree {
    /// Returns the `NodeId` of the currently focused widget, if any.
    pub fn focused_node_id(&self) -> Option<NodeId> {
        let inner = self.inner.borrow();
        let ak_id = inner.a11y_engine.focused_id()?;
        let nid = NodeId::try_from(ak_id).ok()?;
        inner.node(nid).map(|n| n.id)
    }

    /// Returns the world-space axis-aligned bounding box (`LayoutRect`) of `node_id` after layout.
    pub fn node_layout(&self, node_id: NodeId) -> Option<LayoutRect> {
        let inner = self.inner.borrow();
        let _ = inner.node(node_id)?;
        let (world_affine, rect) = effective_node_world_matrix_and_rect(&inner, node_id);
        Some(transform_rect_aabb(world_affine, rect))
    }

    /// Returns the world bounding box of the currently focused `<input>` widget, if any.
    pub fn focused_input_rect(&self) -> Option<LayoutRect> {
        let inner = self.inner.borrow();
        let ak_id = inner.a11y_engine.focused_id()?;
        let nid = NodeId::try_from(ak_id).ok()?;
        let node = inner.node(nid)?;
        if node.role.is_text_editable() {
            let (world_affine, rect) = effective_node_world_matrix_and_rect(&inner, nid);
            Some(transform_rect_aabb(world_affine, rect))
        } else {
            None
        }
    }

    /// Computes and returns the viewport-space logical-pixel caret rectangle (`LayoutRect`) for
    /// the currently focused `<input>` / `<textarea>` widget (or `ime_target` if an in-progress
    /// preedit is active), incorporating ancestor `(scroll_x, scroll_y)`, CSS `transform` matrices,
    /// and ancestor scroll/overflow clip bounds.
    pub fn focused_ime_cursor_area(&self) -> Option<LayoutRect> {
        let inner = self.inner.borrow();
        let nid = crate::view_tree::ime_host::resolve_host_input_node_id(&inner)?;
        let (world_affine, eff_rect, clip_bounds) =
            effective_node_world_matrix_rect_and_clip(&inner, nid);
        let caret_w = DEFAULT_CARET_WIDTH_PX;
        let local_caret = resolve_ime_local_caret_rect(&inner, nid, eff_rect, caret_w)?;
        let mut world_caret = transform_rect_aabb(world_affine, local_caret);
        if let Some(clip) = clip_bounds.filter(|c| c.width > 0.0 && c.height > 0.0) {
            let w = world_caret.width.clamp(1.0_f32.min(clip.width), clip.width);
            let h = world_caret
                .height
                .clamp(1.0_f32.min(clip.height), clip.height);
            world_caret.x = world_caret
                .x
                .clamp(clip.x, (clip.x + clip.width - w).max(clip.x));
            world_caret.y = world_caret
                .y
                .clamp(clip.y, (clip.y + clip.height - h).max(clip.y));
            world_caret.width = w;
            world_caret.height = h;
        }
        Some(world_caret)
    }

    /// Sets a static `aria-label` string on `node_id`.
    pub fn set_aria_label(&mut self, node_id: NodeId, label: &str) {
        let mut inner = self.inner.borrow_mut();
        if inner.node(node_id).is_some() {
            let clean = sanitize_untrusted_text(label);
            if clean.is_empty() {
                inner.dom.sparse_mut().aria_labels.remove(&node_id);
            } else {
                inner.dom.sparse_mut().aria_labels.insert(node_id, clean);
            }
            inner.dirty.mark_a11y_dirty();
        }
    }

    /// Returns the current `aria-label` string on `node_id`, or `None` if unset or `node_id` is stale.
    pub fn node_aria_label(&self, node_id: NodeId) -> Option<String> {
        let inner = self.inner.borrow();
        let _ = inner.node(node_id)?;
        inner.dom.sparse().aria_labels.get(&node_id).cloned()
    }

    /// Binds a reactive `aria-label` formatting closure directly to `node_id`.
    pub fn bind_dynamic_aria_label(
        &mut self,
        node_id: NodeId,
        formatter: impl Fn() -> String + 'static,
    ) {
        self.bind_dynamic_aria_label_rc(node_id, Rc::new(formatter));
    }

    fn bind_dynamic_aria_label_rc(&mut self, node_id: NodeId, formatter: Rc<dyn Fn() -> String>) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let new_label = sanitize_untrusted_text(&formatter());
            if let Some(rc) = tree_weak.upgrade() {
                let mut inner = rc.borrow_mut();
                if inner.node(node_id).is_some() {
                    if new_label.is_empty() {
                        inner.dom.sparse_mut().aria_labels.remove(&node_id);
                    } else {
                        inner
                            .dom
                            .sparse_mut()
                            .aria_labels
                            .insert(node_id, new_label);
                    }
                    inner.dirty.mark_a11y_dirty();
                }
            }
        });
        self.attach_effect(node_id, effect);
    }

    /// Reactively binds a whitespace-separated dynamic `class="..."` formatter to `node_id`.
    pub fn bind_dynamic_class(
        &mut self,
        node_id: NodeId,
        formatter: impl Fn() -> String + 'static,
    ) {
        self.bind_dynamic_class_rc(node_id, Rc::new(formatter));
    }

    fn bind_dynamic_class_rc(&mut self, node_id: NodeId, formatter: Rc<dyn Fn() -> String>) {
        if self.inner.borrow().node(node_id).is_none() {
            return;
        }
        let tree_weak = Rc::downgrade(&self.inner);
        let effect = Effect::new(move || {
            let class_str = formatter();
            let classes: Vec<&str> = class_str.split_whitespace().collect();
            if let Some(rc) = tree_weak.upgrade() {
                let mut inner = rc.borrow_mut();
                crate::view_tree::sync::set_element_classes_inner(&mut inner, node_id, &classes);
            }
        });
        self.attach_effect(node_id, effect);
    }

    /// Returns `true` when accessibility structure, labels, values, or bounds changed since the last build.
    #[must_use]
    pub fn needs_a11y_update(&self) -> bool {
        self.inner.borrow().dirty.is_a11y_dirty()
    }

    /// Builds and returns the current platform-neutral [`AccessTree`] using the latest viewport dimensions.
    pub fn build_current_access_tree(&mut self) -> AccessTree {
        let (vw, vh) = self.inner.borrow().style.last_viewport();
        self.build_access_tree(vw, vh)
    }

    /// Builds and returns the current platform-neutral [`AccessTree`] (with secret masking enforced).
    pub fn build_access_tree(&mut self, viewport_w: f32, viewport_h: f32) -> AccessTree {
        let mut inner = self.inner.borrow_mut();
        inner.style.set_last_viewport((viewport_w, viewport_h));
        let mut descriptors = Vec::with_capacity(inner.dom.nodes().len() + 1);
        let mut root_children = Vec::new();
        let active_roots = if let Some(dlg_id) =
            crate::view_tree::controls::semantics::active_modal_dialog(&inner)
        {
            vec![dlg_id]
        } else {
            inner.dom.roots().to_vec()
        };
        for &r in &active_roots {
            collect_a11y_child_ids(&inner, r, &mut root_children);
        }
        descriptors.push(A11yNodeDescriptor {
            id: AccessibilityEngine::ROOT_A11Y_ID,
            role: SemanticRole::Window,
            label: Some("KRui Application".to_string()),
            value: None,
            url: None,
            is_checked: None,
            label_origin: krui_a11y::LabelOrigin::Fallback,
            is_secret: false,
            is_disabled: false,
            focusability: krui_a11y::Focusability::NotFocusable,
            bounds: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: viewport_w,
                height: viewport_h,
            },
            children: root_children,
        });
        for root_id in active_roots {
            collect_visible_a11y_descriptors(&inner, root_id, &mut descriptors);
        }
        let tree = inner
            .a11y_engine
            .build_access_tree(&descriptors, AccessibilityEngine::ROOT_A11Y_ID);
        let order = crate::view_tree::focus_transition::collect_enabled_focusable_order(&inner);
        inner.a11y_engine.sync_focusable_order(order);
        inner.dirty.clear_a11y_dirty();
        tree
    }

    /// Builds and returns the current `accesskit::TreeUpdate` using the latest viewport dimensions.
    #[cfg(feature = "accesskit")]
    pub fn build_a11y_tree_update(&mut self) -> accesskit::TreeUpdate {
        self.build_current_access_tree().into_accesskit_update()
    }

    /// Builds and returns the current `accesskit::TreeUpdate` (with secret masking enforced).
    #[cfg(feature = "accesskit")]
    pub fn build_accessibility_tree(
        &mut self,
        viewport_w: f32,
        viewport_h: f32,
    ) -> accesskit::TreeUpdate {
        self.build_access_tree(viewport_w, viewport_h)
            .into_accesskit_update()
    }

    /// Dispatches a platform-neutral [`A11yActionRequest`] (`Focus`, `Click`, `SetValue`) into the `ViewTree`.
    pub fn dispatch_neutral_a11y_action(&mut self, req: &A11yActionRequest) -> bool {
        let Ok(nid) = NodeId::try_from(req.target) else {
            return false;
        };
        {
            let inner = self.inner.borrow();
            if !is_node_a11y_visible(&inner, nid)
                || !crate::view_tree::controls::semantics::is_node_within_active_modal(&inner, nid)
                || inner.node(nid).is_none_or(|n| n.is_disabled())
            {
                return false;
            }
        }
        match req.action {
            A11yAction::Focus => self.set_focus_to_node(nid),
            A11yAction::Click => self.apply_accesskit_click(nid),
            A11yAction::SetValue => {
                let raw_val = match &req.data {
                    Some(A11yActionData::Value(v)) => v.clone(),
                    Some(A11yActionData::NumericValue(n)) => {
                        let v = *n as f32;
                        if !n.is_finite() || !v.is_finite() {
                            return false;
                        }
                        format_range_value(v)
                    }
                    None => return false,
                };
                self.apply_accesskit_set_value(nid, &raw_val)
            }
        }
    }

    /// Dispatches an owned `accesskit_winit` [`accesskit::ActionRequest`] into the `ViewTree`.
    #[cfg(feature = "accesskit")]
    pub fn dispatch_a11y_action(&mut self, req: accesskit::ActionRequest) -> bool {
        self.dispatch_accesskit_action(&req)
    }

    /// Dispatches an OS assistive-technology [`accesskit::ActionRequest`] (`Focus`, `Click`, `SetValue`)
    /// into the `ViewTree`.
    #[cfg(feature = "accesskit")]
    pub fn dispatch_accesskit_action(&mut self, req: &accesskit::ActionRequest) -> bool {
        let Some(neutral) = A11yActionRequest::from_accesskit(req) else {
            return false;
        };
        self.dispatch_neutral_a11y_action(&neutral)
    }

    fn apply_accesskit_click(&mut self, nid: NodeId) -> bool {
        let _ = self.set_focus_to_node(nid);
        let (ctrl_act, click_cb, fwd_click_cb, post_target) = {
            let mut inner = self.inner.borrow_mut();
            let act = activate_control_node(&mut inner, nid);
            let alive = inner.node(nid).is_some_and(|n| !n.is_disabled());
            let cb = alive
                .then(|| inner.listeners(nid).and_then(|l| l.on_click.clone()))
                .flatten();
            let fcb = alive
                .then(|| crate::view_tree::semantics::take_forwarded_label_click(&inner, nid))
                .flatten();
            let pt = tree_build::resolve_a11y_label_click_target(&inner, nid).unwrap_or(nid);
            (act, cb, fcb, pt)
        };
        let mut handled = false;
        if let Some(act) = ctrl_act {
            act.invoke();
            handled = true;
        }
        for cb in [click_cb, fwd_click_cb].into_iter().flatten() {
            batch(|| cb());
            handled = true;
        }
        handled |= invoke_post_activation_actions(self, post_target);
        handled
    }

    fn apply_accesskit_set_value(&mut self, nid: NodeId, raw_val: &str) -> bool {
        let (input_cb, change_cb) = {
            let mut inner = self.inner.borrow_mut();
            let Some((role, is_disabled)) = inner.node(nid).map(|n| (n.role, n.is_disabled()))
            else {
                return false;
            };
            if is_disabled || !(role.is_text_editable() || role == SemanticRole::Slider) {
                return false;
            }
            let Some(new_text) = normalize_accesskit_value(&inner, nid, role, raw_val) else {
                return false;
            };
            let had_ime = inner.dom.sparse().text_edits.get(&nid).is_some_and(|e| {
                !e.ime_state.preedit.is_empty() || e.ime_state.pending_blur_commit.is_some()
            }) || inner.interaction.ime_target() == Some(nid);
            let same_text = inner.node(nid).is_some_and(|n| n.text == new_text);
            if same_text && !had_ime {
                return true;
            }
            let defer_blur_chg = tree_build::has_deferred_blur_change(&inner, nid);
            if !same_text
                && role.is_text_editable()
                && let Some(mut ctx) = inner.node_edit_mut(nid)
            {
                push_undo_snapshot(&mut ctx);
            }
            if let Some(node) = inner.node_mut(nid) {
                node.text = new_text.clone();
                node.set_text_dirty(true);
            }
            if role.is_text_editable() || inner.dom.sparse().text_edits.contains_key(&nid) {
                let ed = inner.ensure_text_edit(nid);
                ed.committed_value_on_focus = new_text.clone();
                ed.cursor_char_idx = new_text.chars().count();
                ed.selection_anchor_char_idx = None;
                ed.ime_state.preedit.clear();
                ed.ime_state.preedit_cursor = None;
                ed.ime_state.pending_blur_commit = None;
                ed.needs_caret_scroll = true;
            }
            if inner.interaction.ime_target() == Some(nid) {
                inner.interaction.set_ime_target(None);
            }
            let icb = (!same_text)
                .then(|| inner.listeners(nid).and_then(|l| l.on_input.clone()))
                .flatten()
                .map(|cb| (cb, new_text.clone()));
            let ccb = (!same_text || defer_blur_chg)
                .then(|| inner.listeners(nid).and_then(|l| l.on_change.clone()))
                .flatten()
                .map(|cb| (cb, new_text));
            refresh_control_validity_if_needed(&mut inner, nid);
            crate::view_tree::sync::notify_selector_state_change(&mut inner, nid);
            sync_node_text_context(&mut inner, nid);
            inner.mark_dirty();
            (icb, ccb)
        };
        if let Some((cb, v)) = input_cb {
            batch(|| cb(v));
        }
        if let Some((cb, v)) = change_cb {
            batch(|| cb(v));
        }
        true
    }
}

fn normalize_accesskit_value(
    inner: &crate::view_tree::ViewTreeInner,
    nid: NodeId,
    role: SemanticRole,
    raw_val: &str,
) -> Option<String> {
    if role == SemanticRole::Slider {
        let parsed = raw_val
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())?;
        let bounds = sanitize_range_bounds(
            inner
                .control(nid)
                .map(|c| c.range_bounds)
                .unwrap_or((0.0, 100.0, 1.0)),
        );
        return Some(format_range_value(quantize_range_value(parsed, bounds)));
    }
    Some(if role.is_single_line_input() {
        sanitize_single_line_text(raw_val)
    } else {
        sanitize_untrusted_text(raw_val)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modal_dialog_rejects_neutral_a11y_action_on_background_node() {
        let mut tree = ViewTree::new();
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let bg_btn = tree.create_element_node(
            Some(root),
            "button",
            None,
            Some("BG".into()),
            crate::view_tree::ElementRoleFlags::BUTTON,
        );
        let dlg = tree.create_element_node(
            Some(root),
            "dialog",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        drop(tree.build_paint_scene(300, 200));
        assert!(tree.show_modal_dialog(dlg));
        drop(tree.build_paint_scene(300, 200));
        let req = A11yActionRequest {
            action: A11yAction::Focus,
            target: A11yId::from(bg_btn).0,
            data: None,
        };
        assert!(!tree.dispatch_neutral_a11y_action(&req));
    }

    #[cfg(feature = "accesskit")]
    #[test]
    fn modal_dialog_rejects_accesskit_action_on_background_node() {
        let mut tree = ViewTree::new();
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let bg_btn = tree.create_element_node(
            Some(root),
            "button",
            None,
            Some("BG".into()),
            crate::view_tree::ElementRoleFlags::BUTTON,
        );
        let dlg = tree.create_element_node(
            Some(root),
            "dialog",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        drop(tree.build_paint_scene(300, 200));
        assert!(tree.show_modal_dialog(dlg));
        drop(tree.build_paint_scene(300, 200));
        let req = accesskit::ActionRequest {
            action: accesskit::Action::Focus,
            target: accesskit::NodeId(A11yId::from(bg_btn).0),
            data: None,
        };
        assert!(!tree.dispatch_accesskit_action(&req));
    }
}
