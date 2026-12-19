//! Retained subtree paint cache, O(1) stacking counter sync, and viewport culling checks.

use crate::scene::{CanvasRedrawMode, DrawPrimitive, PaintScene};
use crate::view_tree::node::ElementNode;
use crate::view_tree::paint::{intersect_rects, NodePaintFrame};
use crate::view_tree::paint_scene::slot_patch::{PaintSlotRecord, SlotModeFlags};
use crate::view_tree::stacking::{
    creates_stacking_context, is_top_layer_node, StackEnv, StackingNodeRole,
};
use crate::view_tree::{A11yId, NodeId, ViewTreeInner};
use krui_style::{Affine2, Color, DisplayMode, PositionMode};
use std::collections::HashMap;

const MAX_RETAINED_SUBTREE_ENTRIES: usize = 1_536;
const MAX_PRIMS_PER_SUBTREE: usize = 512;
const MAX_TOTAL_CACHED_PRIMS: usize = 12_288;
const LOW_MEM_MAX_RETAINED_SUBTREE_ENTRIES: usize = 512;
const LOW_MEM_MAX_TOTAL_CACHED_PRIMS: usize = 4_096;
const FLAG_SC_ENTRY: u8 = 1 << 0;
const FLAG_PARENT_FLEX_GRID: u8 = 1 << 1;
const FLAG_ANY_TOP_LAYER: u8 = 1 << 2;
const FLAG_ANY_NEG_Z: u8 = 1 << 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SubtreeEnvKey {
    pub(crate) flags_bits: u8,
    pub(crate) scroll_x_bits: u32,
    pub(crate) scroll_y_bits: u32,
    pub(crate) clip_rect_bits: Option<[u32; 4]>,
    pub(crate) clip_radii_bits: [u32; 4],
    pub(crate) affine_bits: [u32; 6],
    pub(crate) opacity_bits: u32,
    pub(crate) inherited_color_rgba: Option<[u8; 4]>,
    pub(crate) scale_factor_bits: u32,
    pub(crate) viewport_bits: [u32; 4],
    pub(crate) propagated_canvas_idx: Option<u32>,
}

impl SubtreeEnvKey {
    pub(crate) fn from_env(
        inner: &ViewTreeInner,
        env: &StackEnv,
        is_sc_entry: bool,
    ) -> Option<Self> {
        if env.hoisted_clip.is_some() || env.parent_3d.is_some() {
            return None;
        }
        let vp = inner.dirty.current_paint_viewport();
        let mut flags_bits = 0u8;
        if is_sc_entry {
            flags_bits |= FLAG_SC_ENTRY;
        }
        if env.parent_is_flex_or_grid {
            flags_bits |= FLAG_PARENT_FLEX_GRID;
        }
        if env.scene_flags.any_top_layer {
            flags_bits |= FLAG_ANY_TOP_LAYER;
        }
        if env.scene_flags.any_neg_z {
            flags_bits |= FLAG_ANY_NEG_Z;
        }
        Some(Self {
            flags_bits,
            scroll_x_bits: env.scroll.0.to_bits(),
            scroll_y_bits: env.scroll.1.to_bits(),
            clip_rect_bits: env.clip.rect.map(|r| {
                [
                    r.x.to_bits(),
                    r.y.to_bits(),
                    r.width.to_bits(),
                    r.height.to_bits(),
                ]
            }),
            clip_radii_bits: env.clip.radii.map(f32::to_bits),
            affine_bits: [
                env.affine.a,
                env.affine.b,
                env.affine.c,
                env.affine.d,
                env.affine.tx,
                env.affine.ty,
            ]
            .map(f32::to_bits),
            opacity_bits: env.opacity.to_bits(),
            inherited_color_rgba: env.inherited_color.map(|c| [c.r, c.g, c.b, c.a]),
            scale_factor_bits: inner.style.scale_factor().to_bits(),
            viewport_bits: [
                vp.x.to_bits(),
                vp.y.to_bits(),
                vp.width.to_bits(),
                vp.height.to_bits(),
            ],
            propagated_canvas_idx: inner.style.propagated_canvas_node().map(|n| n.index),
        })
    }
}

struct CachedSubtreeEntry {
    env_key: SubtreeEnvKey,
    primitives: Vec<DrawPrimitive>,
}

/// Caches clean emitted `DrawPrimitive` slices per non-dirty subtree `NodeId`.
pub(crate) struct RetainedPaintCache {
    entries: HashMap<NodeId, CachedSubtreeEntry>,
    total_prims: usize,
    max_entries: usize,
    max_total_prims: usize,
    frame_vp: (u32, u32),
    frame_scale_bits: u32,
    frame_clear: Color,
    capture_reusable_stack: Vec<bool>,
}

impl Default for RetainedPaintCache {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            total_prims: 0,
            max_entries: MAX_RETAINED_SUBTREE_ENTRIES,
            max_total_prims: MAX_TOTAL_CACHED_PRIMS,
            frame_vp: (0, 0),
            frame_scale_bits: 0,
            frame_clear: Color::TRANSPARENT,
            capture_reusable_stack: Vec::new(),
        }
    }
}

impl RetainedPaintCache {
    pub(crate) fn set_memory_budget(&mut self, budget: crate::scene::ResolvedMemoryBudget) {
        let (max_entries, max_total_prims) = if budget.is_low_memory {
            (
                LOW_MEM_MAX_RETAINED_SUBTREE_ENTRIES,
                LOW_MEM_MAX_TOTAL_CACHED_PRIMS,
            )
        } else {
            (MAX_RETAINED_SUBTREE_ENTRIES, MAX_TOTAL_CACHED_PRIMS)
        };
        if self.max_entries != max_entries || self.max_total_prims != max_total_prims {
            self.max_entries = max_entries;
            self.max_total_prims = max_total_prims;
            if self.entries.len() > max_entries || self.total_prims > max_total_prims {
                self.invalidate_all();
            }
        }
    }
    pub(crate) fn begin_frame(&mut self, vw: u32, vh: u32, scale: f32, clear: Color) {
        self.capture_reusable_stack.clear();
        let sb = scale.to_bits();
        if self.frame_vp != (vw, vh) || self.frame_scale_bits != sb || self.frame_clear != clear {
            self.invalidate_all();
            self.frame_vp = (vw, vh);
            self.frame_scale_bits = sb;
            self.frame_clear = clear;
        }
    }

    pub(crate) fn invalidate_all(&mut self) {
        self.entries.clear();
        self.total_prims = 0;
        self.capture_reusable_stack.clear();
    }

    pub(crate) fn remove_node(&mut self, id: NodeId) {
        if let Some(old) = self.entries.remove(&id) {
            self.total_prims = self.total_prims.saturating_sub(old.primitives.len());
        }
    }

    pub(crate) fn mark_current_capture_unreusable(&mut self) {
        self.capture_reusable_stack.fill(false);
    }

    pub(crate) fn push_capture_scope(&mut self, initially_reusable: bool) {
        if !initially_reusable {
            self.mark_current_capture_unreusable();
        }
        self.capture_reusable_stack.push(initially_reusable);
    }

    pub(crate) fn pop_capture_scope(&mut self) -> bool {
        self.capture_reusable_stack.pop().unwrap_or(false)
    }

    pub(crate) fn try_get(&self, id: NodeId, env_key: &SubtreeEnvKey) -> Option<&[DrawPrimitive]> {
        let entry = self.entries.get(&id)?;
        (entry.env_key == *env_key).then_some(entry.primitives.as_slice())
    }

    pub(crate) fn insert(&mut self, id: NodeId, env_key: SubtreeEnvKey, slice: &[DrawPrimitive]) {
        self.remove_node(id);
        if slice.len() > MAX_PRIMS_PER_SUBTREE
            || self.entries.len() >= self.max_entries
            || self.total_prims + slice.len() > self.max_total_prims
        {
            return;
        }
        self.total_prims += slice.len();
        self.entries.insert(
            id,
            CachedSubtreeEntry {
                env_key,
                primitives: slice.to_vec(),
            },
        );
    }
}

pub(crate) fn node_is_cache_hostile(inner: &ViewTreeInner, id: NodeId) -> bool {
    let Some(node) = inner.node(id) else {
        return true;
    };
    if !node.alive()
        || node.is_anchor()
        || node.has_fixed_or_top_layer_descendant()
        || node.style.layout.display == DisplayMode::None
        || matches!(
            node.style.layout.position,
            PositionMode::Fixed | PositionMode::Sticky
        )
        || is_top_layer_node(inner, id)
        || inner.a11y_engine.focused_id() == Some(A11yId::from(id).0)
        || inner.dom.sparse().active_transitions.contains_key(&id)
        || inner.style.has_keyframe_node(id)
    {
        return true;
    }
    inner
        .dom
        .sparse()
        .canvases
        .get(&id)
        .is_some_and(|c| c.canvas_mode == CanvasRedrawMode::PerFrame)
}

pub(crate) fn try_replay_cached_subtree(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    env: &StackEnv,
    is_sc_entry: bool,
    scene: &mut PaintScene,
) -> bool {
    let Some(node) = inner.node(node_id) else {
        return false;
    };
    if node.is_subtree_paint_dirty()
        || node.has_fixed_or_top_layer_descendant()
        || node.children.is_empty()
    {
        return false;
    }
    let Some(env_key) = SubtreeEnvKey::from_env(inner, env, is_sc_entry) else {
        return false;
    };
    if node_is_cache_hostile(inner, node_id) {
        inner.dirty.mark_current_capture_unreusable();
        return false;
    }
    let Some(slice) = inner.dirty.try_get_cached_subtree(node_id, &env_key) else {
        return false;
    };
    scene.primitives.extend_from_slice(slice);
    inner.dirty.record_cached_subtree_replay();
    true
}

#[derive(Clone, Copy)]
pub(crate) enum CaptureEntryKind {
    StackingContext,
    NonStackingSubtree,
}

#[derive(Clone, Copy)]
pub(crate) struct SubtreeCaptureSpan {
    pub(crate) node_id: NodeId,
    pub(crate) kind: CaptureEntryKind,
    pub(crate) start_len: usize,
    pub(crate) queues_clean: bool,
}

pub(crate) fn finish_subtree_capture(
    inner: &mut ViewTreeInner,
    env: &StackEnv,
    capture: SubtreeCaptureSpan,
    scene: &PaintScene,
) {
    let scope_reusable = inner.dirty.pop_capture_scope();
    let child_len = inner.node(capture.node_id).map_or(0, |n| n.children.len());
    if let Some(node) = inner.node_mut(capture.node_id) {
        node.set_subtree_paint_dirty(false);
    }
    if child_len == 0 || !capture.queues_clean || !scope_reusable {
        inner.dirty.remove_cached_node(capture.node_id);
        if !capture.queues_clean {
            inner.dirty.mark_current_capture_unreusable();
        }
        return;
    }
    let is_sc_entry = matches!(capture.kind, CaptureEntryKind::StackingContext);
    if let Some(env_key) = SubtreeEnvKey::from_env(inner, env, is_sc_entry) {
        let slice = &scene.primitives[capture.start_len..];
        inner
            .dirty
            .insert_cached_subtree(capture.node_id, env_key, slice);
    } else {
        inner.dirty.remove_cached_node(capture.node_id);
    }
}

/// Returns `true` if `node_id` and its entire subtree lie strictly outside the visible clipped viewport.
pub(crate) fn subtree_culled_by_viewport(
    inner: &ViewTreeInner,
    node_id: NodeId,
    env: &StackEnv,
) -> bool {
    if env.parent_3d.is_some() || env.affine != Affine2::IDENTITY {
        return false;
    }
    let Some(node) = inner.node(node_id) else {
        return false;
    };
    if !node.alive()
        || node.is_anchor()
        || node.has_fixed_or_top_layer_descendant()
        || node.has_unbounded_visual()
        || matches!(
            node.style.layout.position,
            PositionMode::Fixed | PositionMode::Sticky
        )
        || (env.scene_flags.any_top_layer && is_top_layer_node(inner, node_id))
    {
        return false;
    }
    let vp = inner.dirty.current_paint_viewport();
    let vis = match env.clip.rect {
        Some(c) => intersect_rects(vp, c),
        None => vp,
    };
    if vis.width <= 0.0 || vis.height <= 0.0 {
        return true;
    }
    let b = inner.subtree_visual_bounds(node_id);
    if b.width == 0.0 && b.height == 0.0 && b.x == 0.0 && b.y == 0.0 {
        return false;
    }
    let sx = b.x - env.scroll.0;
    let sy = b.y - env.scroll.1;
    sx + b.width < vis.x - 2.0
        || sx > vis.x + vis.width + 2.0
        || sy + b.height < vis.y - 2.0
        || sy > vis.y + vis.height + 2.0
}

pub(crate) fn node_creates_sc(
    inner: &ViewTreeInner,
    node_id: NodeId,
    parent_is_fg: bool,
) -> Option<bool> {
    let n = inner.node(node_id)?;
    let is_root = inner.dom.roots().contains(&node_id);
    let is_tl = is_top_layer_node(inner, node_id);
    let role = if is_root || is_tl {
        StackingNodeRole::RootOrTopLayer
    } else {
        StackingNodeRole::for_child(parent_is_fg)
    };
    Some(creates_stacking_context(n, &n.style.paint, role))
}

pub(crate) fn sync_node_stacking_counters_inner(inner: &mut ViewTreeInner, id: NodeId) {
    let delta = inner.dom.sync_node_stacking_flags(id);
    inner.dirty.apply_stacking_delta(delta);
}

pub(crate) fn dec_stacking_counters_before_unmount(inner: &mut ViewTreeInner, idx: usize) {
    let delta = inner.dom.clear_unmounted_stacking_flags(idx);
    inner.dirty.apply_stacking_delta(delta);
}

#[derive(Clone, Copy)]
pub(crate) struct NodeSlotSpan {
    pub(crate) start_len: usize,
    pub(crate) self_end_len: usize,
    pub(crate) end_len: usize,
    pub(crate) is_sc: bool,
    pub(crate) self_includes_content: bool,
}

pub(crate) fn record_node_slot_if_active(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    env: &StackEnv,
    span: NodeSlotSpan,
    scene: &PaintScene,
) {
    let NodeSlotSpan {
        start_len,
        self_end_len,
        end_len,
        is_sc,
        self_includes_content,
    } = span;
    if end_len < self_end_len
        || self_end_len < start_len
        || env.parent_3d.is_some()
        || env.hoisted_clip.is_some()
        || frame.layout.clips_overflow()
        || frame.layout.is_scroll_container()
        || frame.effective_paint.clip_path.is_some()
    {
        return;
    }
    if frame.child_len > 0
        && inner
            .node(frame.node_id)
            .is_some_and(ElementNode::has_fixed_or_top_layer_descendant)
    {
        return;
    }
    let full_slice = &scene.primitives[start_len..end_len];
    if full_slice
        .iter()
        .any(|p| matches!(p, DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer))
    {
        return;
    }
    if frame.child_len > 0 && full_slice.iter().any(|p| p.clip_rect() != env.clip.rect) {
        return;
    }
    let self_len = self_end_len - start_len;
    let subtree_len = end_len - start_len;
    if subtree_len == 0 {
        return;
    }
    inner.dirty.record_paint_slot_if_bounding(PaintSlotRecord {
        node_id: frame.node_id,
        range: (start_len, self_len),
        subtree_len,
        base_affine: frame.effective_transform,
        base_opacity: frame.effective_opacity,
        base_inherited_text_color: frame.next_inherited_text_color,
        mode: SlotModeFlags::EMPTY
            .with(SlotModeFlags::SELF_ONLY, frame.child_len > 0)
            .with(SlotModeFlags::INCLUDES_CONTENT, self_includes_content)
            .with(SlotModeFlags::IS_SC, is_sc),
        env: *env,
        slice: &scene.primitives[start_len..self_end_len],
        scale: inner.style.scale_factor(),
        viewport: (scene.width, scene.height),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::PaintScene;
    use crate::view_tree::ViewTree;
    use krui_style::{Color, CompiledStyle, DamageTrackingMode, Dimension};

    fn test_box_style() -> CompiledStyle {
        let mut s = CompiledStyle::default();
        s.layout.width = Dimension::Px(80.0);
        s.layout.height = Dimension::Px(24.0);
        s.paint.background_color = Color::WHITE;
        s
    }

    fn mount_card_and_input(tree: &mut ViewTree) -> (NodeId, NodeId) {
        let def = CompiledStyle::default();
        let st = test_box_style();
        let r = tree.create_compiled_node(None, "div", None, None, def, false, false, false, false);
        let c =
            tree.create_compiled_node(Some(r), "div", None, None, def, false, false, false, false);
        let _ =
            tree.create_compiled_node(Some(c), "div", None, None, st, false, false, false, false);
        let inp =
            tree.create_compiled_node(Some(r), "input", None, None, st, false, true, false, false);
        (c, inp)
    }

    fn sibling_env_key(tree: &ViewTree) -> SubtreeEnvKey {
        let env = StackEnv {
            scroll: (0.0, 0.0),
            clip: crate::view_tree::clip_shape::ClipState::NONE,
            hoisted_clip: None,
            affine: Affine2::IDENTITY,
            opacity: 1.0,
            inherited_color: None,
            parent_is_flex_or_grid: true,
            scene_flags: crate::view_tree::stacking::SceneFastFlags {
                any_top_layer: false,
                any_neg_z: false,
            },
            parent_3d: None,
        };
        SubtreeEnvKey::from_env(&tree.inner.borrow(), &env, false).expect("sibling env key")
    }

    #[test]
    fn caret_blink_does_not_invalidate_sibling_retained_subtree_cache() {
        let mut tree = ViewTree::new();
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 32,
        });
        let (card, inp) = mount_card_and_input(&mut tree);
        let mut scene = PaintScene::new(400, 200, Color::TRANSPARENT);
        let _ = tree.build_paint_scene_with_damage_into(400, 200, &mut scene);
        assert!(tree.set_focus_to_node(inp));
        let _ = tree.build_paint_scene_with_damage_into(400, 200, &mut scene);
        let key = sibling_env_key(&tree);
        assert!(tree
            .inner
            .borrow()
            .dirty
            .try_get_cached_subtree(card, &key)
            .is_some());
        tree.reset_perf_scene_stats();
        let _ = tree.set_caret_visible(false);
        let _ = tree.build_paint_scene_with_damage_into(400, 200, &mut scene);
        assert!(tree
            .inner
            .borrow()
            .dirty
            .try_get_cached_subtree(card, &key)
            .is_some());
        assert!(tree.perf_scene_stats().slot_fast_patches >= 1);
    }

    #[test]
    fn unreusable_subtree_evicts_stale_retained_cache_after_transition() {
        let mut tree = ViewTree::new();
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 32,
        });
        tree.add_author_stylesheet(
            r#"
            .overlays { position: absolute; left: 0px; top: 0px; width: 400px; height: 300px; z-index: 95; }
            .scrim { width: 400px; height: 300px; opacity: 0; transition: opacity 200ms linear; }
            .scrim.open { opacity: 1; }
            .dialog { width: 200px; height: 100px; background-color: #ffffff; }
            .actions { width: 180px; height: 40px; }
            .btn { position: relative; z-index: 1; width: 60px; height: 30px; background-color: #102030; }
            "#,
        );
        let root = tree.create_element_node(None, "div", None, None, false, false, false, false);
        let ov =
            tree.create_element_node(Some(root), "div", None, None, false, false, false, false);
        tree.set_element_classes(ov, &["overlays"]);
        let scrim =
            tree.create_element_node(Some(ov), "div", None, None, false, false, false, false);
        tree.set_element_classes(scrim, &["scrim"]);
        let dlg =
            tree.create_element_node(Some(scrim), "div", None, None, false, false, false, false);
        tree.set_element_classes(dlg, &["dialog"]);
        let actions =
            tree.create_element_node(Some(dlg), "div", None, None, false, false, false, false);
        tree.set_element_classes(actions, &["actions"]);
        let btn = tree.create_element_node(
            Some(actions),
            "button",
            None,
            None,
            false,
            false,
            false,
            false,
        );
        tree.set_element_classes(btn, &["btn"]);

        let mut scene = PaintScene::new(400, 300, Color::TRANSPARENT);
        let _ = tree.build_paint_scene_with_damage_into(400, 300, &mut scene);
        assert!(!scene
            .primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::StyledBox { background_color, .. } if *background_color == Color::WHITE)));

        tree.set_element_classes(scrim, &["scrim", "open"]);
        let _ = tree.tick_transitions(1.0 / 120.0);
        let _ = tree.build_paint_scene_with_damage_into(400, 300, &mut scene);
        let _ = tree.tick_transitions(0.45);
        let _ = tree.build_paint_scene_with_damage_into(400, 300, &mut scene);

        let (fresh_scene, _) = tree.build_paint_scene(400, 300);
        assert!(fresh_scene
            .primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::StyledBox { background_color, .. } if *background_color == Color::WHITE)));
    }

    #[test]
    fn retained_paint_cache_enforces_low_memory_budget() {
        let mut cache = RetainedPaintCache::default();
        cache.set_memory_budget(crate::scene::ResolvedMemoryBudget::LOW_MEMORY);
        let dummy_key = SubtreeEnvKey {
            flags_bits: 0,
            scroll_x_bits: 0,
            scroll_y_bits: 0,
            clip_rect_bits: None,
            clip_radii_bits: [0; 4],
            affine_bits: [0; 6],
            opacity_bits: 1.0_f32.to_bits(),
            inherited_color_rgba: None,
            scale_factor_bits: 1.0_f32.to_bits(),
            viewport_bits: [0; 4],
            propagated_canvas_idx: None,
        };
        let batch = vec![DrawPrimitive::PopLayer; 256];
        for i in 0..32_u32 {
            cache.insert(NodeId::new(i, 1), dummy_key, &batch);
        }
        assert!(cache.total_prims <= LOW_MEM_MAX_TOTAL_CACHED_PRIMS);
        assert_eq!(cache.total_prims, LOW_MEM_MAX_TOTAL_CACHED_PRIMS);
    }
}
