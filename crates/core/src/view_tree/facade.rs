//! `ViewTree` queries, hotspot visibility, compiled node allocation, and focus/root setters.

use super::dom::dom_store::{CompiledNodeSparseInit, init_sparse_for_compiled_node};
use super::node::{ElementNode, resolve_tag_semantic_role};
use super::style_bridge::content_box::sync_node_text_context;
use super::style_bridge::sync::attach_compiled_node_to_parent;
use super::{
    A11yId, ElementAttrs, ElementRoleFlags, InputKind, NodeId, ViewTree, focus_pointer, node,
    semantics,
};
use krui_style::{CompiledStyle, ReducedMotionPreference};
use krui_ui_types::{ColorDepthBits, DisplayShape, RootProfileAttrs, TierProfile};
use std::rc::Rc;

impl ViewTree {
    /// Returns the number of alive element nodes in the view tree (excluding `<if>`/`<for>` anchors).
    pub fn node_count(&self) -> usize {
        self.inner
            .borrow()
            .dom
            .nodes()
            .iter()
            .filter(|n| n.alive() && !n.is_anchor())
            .count()
    }

    /// Returns the total number of alive retained node slots (including `<if>`/`<for>` anchors).
    pub fn retained_node_count(&self) -> usize {
        self.inner
            .borrow()
            .dom
            .nodes()
            .iter()
            .filter(|n| n.alive())
            .count()
    }

    /// Returns the allocated slot capacity of the internal retained DOM arena.
    pub fn retained_node_arena_capacity(&self) -> usize {
        self.inner.borrow().dom.node_arena_capacity()
    }

    /// Returns the total number of live Taffy layout nodes in the internal `LayoutEngine`.
    pub fn taffy_node_count(&self) -> usize {
        self.inner.borrow().layout_engine.total_node_count()
    }

    /// Returns the total number of Taffy layout passes performed on this tree.
    pub fn relayout_passes(&self) -> u64 {
        self.inner.borrow().layout_engine.relayout_passes()
    }

    /// Returns the number of shaped text layouts currently cached in the `TextEngine`.
    pub fn cached_text_layout_count(&self) -> usize {
        self.inner.borrow().text_engine.cached_layout_count()
    }

    /// Returns the number of retained nodes currently holding a cached shaped text layout.
    pub fn node_cached_text_layout_count(&self) -> usize {
        self.inner.borrow().dom.node_cached_text_layout_count()
    }

    /// Returns the visible, enabled, clip-intersected world rect of `node_id` for widget hotspots.
    pub(crate) fn visible_hotspot_rect(&self, node_id: NodeId) -> Option<krui_style::LayoutRect> {
        let inner = self.inner.borrow();
        let node = inner.node(node_id)?;
        let eff_opacity = inner
            .active_transition_paint(node_id, node.style.paint)
            .opacity;
        if node.is_disabled()
            || node.is_visibility_hidden()
            || node.is_pointer_events_none()
            || node.style.layout.display == krui_style::DisplayMode::None
            || !eff_opacity.is_finite()
            || eff_opacity <= 0.0
            || crate::view_tree::controls::semantics::is_node_semantically_hidden(&inner, node_id)
        {
            return None;
        }
        let mut anc = node.parent;
        let max_depth = inner.dom.nodes().len();
        for _ in 0..max_depth {
            let Some(aid) = anc else {
                break;
            };
            let Some(parent) = inner.node(aid) else {
                break;
            };
            let parent_opacity = inner
                .active_transition_paint(aid, parent.style.paint)
                .opacity;
            if parent.is_disabled()
                || parent.style.layout.display == krui_style::DisplayMode::None
                || !parent_opacity.is_finite()
                || parent_opacity <= 0.0
                || crate::view_tree::controls::semantics::is_node_semantically_hidden(&inner, aid)
            {
                return None;
            }
            anc = parent.parent;
        }
        let (world_affine, eff_rect, clip_bounds) =
            crate::view_tree::style_bridge::world_geom::effective_node_world_matrix_rect_and_clip(
                &inner, node_id,
            );
        if !eff_rect.width.is_finite()
            || !eff_rect.height.is_finite()
            || eff_rect.width <= 0.0
            || eff_rect.height <= 0.0
        {
            return None;
        }
        let mut rect = crate::view_tree::clip_shape::transform_rect_aabb(world_affine, eff_rect);
        if !rect.width.is_finite()
            || !rect.height.is_finite()
            || rect.width <= 0.0
            || rect.height <= 0.0
        {
            return None;
        }
        if let Some(clip) = clip_bounds {
            let x0 = rect.x.max(clip.x);
            let y0 = rect.y.max(clip.y);
            let x1 = (rect.x + rect.width).min(clip.x + clip.width);
            let y1 = (rect.y + rect.height).min(clip.y + clip.height);
            if x1 <= x0 || y1 <= y0 {
                return None;
            }
            rect = krui_style::LayoutRect {
                x: x0,
                y: y0,
                width: x1 - x0,
                height: y1 - y0,
            };
        }
        Some(rect)
    }

    /// Reclaims transient shaping, retained-paint, interner, and stale media caches while idle.
    pub fn trim_idle_memory(&mut self) {
        let mut inner = self.inner.borrow_mut();
        inner.dom.trim_idle_caches();
        inner.text_engine.trim_idle_caches();
        inner.style.trim_idle_caches();
        inner.dirty.trim_idle();
    }

    /// Allocates a retained node with pre-resolved `CompiledStyle` and semantic role flags.
    pub fn create_compiled_node(
        &mut self,
        parent: Option<NodeId>,
        tag: &'static str,
        attrs: ElementAttrs,
        style: CompiledStyle,
        flags: ElementRoleFlags,
    ) -> NodeId {
        let ElementAttrs {
            id: element_id,
            aria_label,
        } = attrs;
        let role = resolve_tag_semantic_role(tag, flags);
        let is_secret = flags.is_secret();
        let is_canvas = flags.is_canvas();
        let is_scroll = style.layout.is_scroll_container();
        let mut inner = self.inner.borrow_mut();
        let taffy_node = inner.layout_engine.create_node(&style.layout);
        let style_rc = Rc::new(style);
        let node_id = inner.dom.alloc_node(|node_id| {
            ElementNode::new_element(node::ElementNodeInit {
                id: node_id,
                parent,
                tag,
                element_id,
                role,
                is_secret,
                taffy_node,
                style: style_rc,
            })
        });
        if let Some(label) = aria_label {
            inner.dom.sparse_mut().aria_labels.insert(node_id, label);
        }
        if role.is_focusable() {
            inner
                .a11y_engine
                .register_focusable(A11yId::from(node_id).0);
        }
        init_sparse_for_compiled_node(
            &mut inner,
            node_id,
            CompiledNodeSparseInit {
                role,
                input_kind: is_secret.then_some(InputKind::Password),
                is_canvas,
                is_scroll,
            },
        );
        if !attach_compiled_node_to_parent(&mut inner, parent, node_id, taffy_node) {
            drop(inner);
            self.drain_deferred_disposals();
            return node_id;
        }
        semantics::sync_semantic_visibility(&mut inner, node_id);
        sync_node_text_context(&mut inner, node_id);
        inner.sync_node_stacking_counters(node_id);
        inner.dirty.push_unseeded_transition_node(node_id);
        inner.mark_node_structure_dirty(node_id);
        drop(inner);
        self.drain_deferred_disposals();
        node_id
    }

    /// Returns `true` if any visual state changed since the last `build_paint_scene`.
    pub fn is_paint_dirty(&self) -> bool {
        self.inner.borrow().is_paint_dirty()
    }

    /// Requests a single host redraw after `delay` (used by deferred GPU viewport resize convergence).
    pub fn schedule_deferred_redraw(&mut self, delay: std::time::Duration) {
        self.inner
            .borrow_mut()
            .dirty
            .schedule_deferred_redraw(delay);
    }

    /// Peeks any pending deferred redraw delay without clearing it.
    #[must_use]
    pub fn peek_deferred_redraw_delay(&self) -> Option<std::time::Duration> {
        self.inner.borrow().dirty.peek_deferred_redraw_delay()
    }

    /// Takes and clears any pending deferred redraw delay scheduled during the last frame.
    pub fn take_deferred_redraw_delay(&mut self) -> Option<std::time::Duration> {
        self.inner.borrow_mut().dirty.take_deferred_redraw_delay()
    }

    /// Sets whether the focused `<input>` caret is currently in the visible phase of its blink cycle.
    pub fn set_caret_visible(&mut self, visible: bool) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner.interaction.set_caret_visible(visible) {
            if let Some(fid) = inner
                .a11y_engine
                .focused_id()
                .and_then(|aid| NodeId::try_from(aid).ok())
            {
                inner.mark_node_paint_only_dirty(fid);
                return true;
            } else if inner.a11y_engine.focused_id().is_some() {
                inner.mark_dirty();
                return true;
            }
        }
        false
    }

    /// Updates the display HiDPI scale factor (`1.0..=4.0`), marking text layouts dirty when changed.
    pub fn set_scale_factor(&mut self, scale_factor: f32) {
        let mut inner = self.inner.borrow_mut();
        if inner.style.set_scale_factor(scale_factor) {
            inner.dom.mark_all_alive_text_dirty();
            inner.mark_dirty();
        }
    }

    /// Looks up an alive node by its HTML `id="..."` attribute.
    pub fn find_by_id(&self, element_id: &str) -> Option<NodeId> {
        self.inner
            .borrow()
            .dom
            .nodes()
            .iter()
            .find(|n| n.alive() && !n.is_anchor() && n.element_id.as_deref() == Some(element_id))
            .map(|n| n.id)
    }

    /// Returns the text content of `node_id`, or `None` if `node_id` is stale.
    pub fn node_text(&self, node_id: NodeId) -> Option<String> {
        self.inner.borrow().node(node_id).map(|n| n.text.clone())
    }

    /// Returns the caret character index of `node_id`, or `None` if `node_id` is stale.
    pub fn node_cursor_char_idx(&self, node_id: NodeId) -> Option<usize> {
        let inner = self.inner.borrow();
        let _ = inner.node(node_id)?;
        Some(
            inner
                .text_edit(node_id)
                .map(|e| e.cursor_char_idx)
                .unwrap_or(0),
        )
    }

    /// Updates CSS viewport dimensions, DPR, and media-query state on the Stylo engine.
    pub fn set_root_attribute(&mut self, name: &str, value: Option<&str>) {
        let mut inner = self.inner.borrow_mut();
        inner.style.set_root_attribute(name, value);
        inner.mark_dirty();
    }

    /// Synchronizes host tier, display silhouette, color depth, and reduced-motion attributes onto `:root`.
    pub fn apply_root_profile_attrs(&mut self, attrs: RootProfileAttrs) {
        let tier_val = match attrs.tier {
            TierProfile::FullGpu => "gpu",
            TierProfile::CpuKiosk => "cpu",
        };
        let shape_val = match attrs.shape {
            DisplayShape::Rectangular => "rect",
            DisplayShape::Round => "round",
        };
        let depth_val = match attrs.color_depth {
            ColorDepthBits::Bpp24OrMore => "24",
            ColorDepthBits::Bpp16Rgb565 => "16",
        };
        self.set_root_attribute("data-krui-tier", Some(tier_val));
        self.set_root_attribute("data-krui-shape", Some(shape_val));
        self.set_root_attribute("data-krui-color-depth", Some(depth_val));
        self.set_reduced_motion_preference(if attrs.reduced_motion {
            ReducedMotionPreference::Reduce
        } else {
            ReducedMotionPreference::NoPreference
        });
    }

    /// Programmatically sets accessibility/keyboard focus to `node_id` if it is alive, focusable, and enabled.
    pub fn set_focus_to_node(&mut self, node_id: NodeId) -> bool {
        let Some(focus_cbs) =
            focus_pointer::set_focus_to_node_inner(&mut self.inner.borrow_mut(), node_id)
        else {
            return false;
        };
        focus_cbs.invoke();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_hotspot_rect_respects_pointer_events_none_and_world_transform_scroll_clip() {
        let mut tree = ViewTree::new();
        tree.add_author_stylesheet(
            ".box { position: absolute; left: 0px; top: 0px; width: 200px; height: 100px; padding: 0px; border: 0px; margin: 0px; overflow: scroll; } \
             .btn { position: absolute; left: 10px; top: 80px; width: 40px; height: 50px; padding: 0px; border: 0px; margin: 0px; transform: translate(20px, 0px); } \
             .ghost { position: absolute; left: 0px; top: 0px; width: 20px; height: 20px; pointer-events: none; }",
        );
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(root, &["box"]);
        let btn =
            tree.create_element_node(Some(root), "button", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(btn, &["btn"]);
        let ghost =
            tree.create_element_node(Some(root), "button", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(ghost, &["ghost"]);

        drop(tree.build_paint_scene(300, 200));
        assert!(tree.visible_hotspot_rect(ghost).is_none());
        let before = tree.visible_hotspot_rect(btn).expect("visible btn hotspot");
        assert!((before.x - 30.0).abs() < 1e-2, "got {before:?}");
        assert!((before.y - 80.0).abs() < 1e-2, "got {before:?}");
        assert!(
            (before.height - 20.0).abs() < 1e-2,
            "clipped to 100px box: {before:?}"
        );

        assert!(tree.set_scroll_offsets(root, 0.0, 20.0));
        let after = tree
            .visible_hotspot_rect(btn)
            .expect("scrolled btn hotspot");
        assert!((after.y - 60.0).abs() < 1e-2, "got {after:?}");
        assert!((after.height - 40.0).abs() < 1e-2, "got {after:?}");
    }

    #[test]
    fn cold_queue_protects_and_prioritizes_remaining_system_fonts_sentinel() {
        use super::super::cold_queue::{
            ColdKey, ColdPayload, ColdPriority, ColdQueue, DEFAULT_COLD_QUEUE_CAP,
        };
        let mut q = ColdQueue::default();
        let star = "*".to_owned();
        drop(q.enqueue(
            ColdKey::FontFamily(star.clone()),
            ColdPriority::Visible,
            ColdPayload::FontFamily(star),
        ));
        for i in 0..DEFAULT_COLD_QUEUE_CAP {
            let name = format!("F{i}");
            drop(q.enqueue(
                ColdKey::FontFamily(name.clone()),
                ColdPriority::Visible,
                ColdPayload::FontFamily(name),
            ));
        }
        assert!(matches!(
            q.pop_highest_font_key(),
            Some(ColdKey::FontFamily(ref f)) if f == "*"
        ));
        // N1: incoming "*" at Prefetch must still enter a queue full of Visible fonts.
        let mut full = ColdQueue::default();
        for i in 0..DEFAULT_COLD_QUEUE_CAP {
            let name = format!("V{i}");
            drop(full.enqueue(
                ColdKey::FontFamily(name.clone()),
                ColdPriority::Visible,
                ColdPayload::FontFamily(name),
            ));
        }
        drop(full.enqueue(
            ColdKey::FontFamily("*".to_owned()),
            ColdPriority::Prefetch,
            ColdPayload::FontFamily("*".to_owned()),
        ));
        assert!(matches!(
            full.pop_highest_font_key(),
            Some(ColdKey::FontFamily(ref f)) if f == "*"
        ));
    }
}
