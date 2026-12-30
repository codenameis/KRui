//! Retained subtree paint cache, O(1) stacking counter sync, and viewport culling checks.

mod store;
pub(crate) use self::store::{
    CaptureEntryKind, NodeSlotSpan, SubtreeCaptureSpan, finish_subtree_capture,
    node_is_cache_hostile, record_node_slot_if_active, subtree_culled_by_viewport,
    try_replay_cached_subtree,
};
use crate::view_tree::style_bridge::stacking_env::StackEnv;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_scene::DrawPrimitive;
use krui_style::Color;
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
    pub(crate) clip_rect_bits: Option<[u32; 4]>,
    pub(crate) clip_radii_bits: [u32; 4],
    pub(crate) affine_bits: [u32; 6],
    pub(crate) opacity_bits: u32,
    pub(crate) inherited_color_rgba: Option<[u8; 4]>,
    pub(crate) scale_factor_bits: u32,
    pub(crate) viewport_bits: [u32; 4],
    pub(crate) propagated_canvas_idx: Option<u32>,
}

const IDENTITY_AFFINE_BITS: [u32; 6] = [
    1.0_f32.to_bits(),
    0.0_f32.to_bits(),
    0.0_f32.to_bits(),
    1.0_f32.to_bits(),
    0.0_f32.to_bits(),
    0.0_f32.to_bits(),
];

impl SubtreeEnvKey {
    pub(crate) fn from_env(
        inner: &ViewTreeInner,
        env: &StackEnv,
        is_sc_entry: bool,
    ) -> Option<Self> {
        if !env.hoisted_clip.is_empty() || env.parent_3d.is_some() || env.compositor_layer.is_some()
        {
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
    scroll: (f32, f32),
    scroll_relocatable: bool,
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

fn primitive_has_scroll_relocatable_transform(p: &DrawPrimitive) -> bool {
    match p.bounds_kind() {
        krui_scene::PrimBoundsKind::StyledBox { transform, .. }
        | krui_scene::PrimBoundsKind::Image { transform, .. }
        | krui_scene::PrimBoundsKind::TextGlyphs { transform, .. }
        | krui_scene::PrimBoundsKind::CanvasBatch { transform, .. } => {
            transform.a == 1.0 && transform.b == 0.0 && transform.c == 0.0 && transform.d == 1.0
        }
        krui_scene::PrimBoundsKind::PushLayer { .. } | krui_scene::PrimBoundsKind::PopLayer => {
            false
        }
    }
}

impl RetainedPaintCache {
    pub(crate) fn set_memory_budget(&mut self, budget: krui_scene::ResolvedMemoryBudget) {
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

    pub(crate) fn has_entry(&self, id: NodeId) -> bool {
        self.entries.contains_key(&id)
    }

    pub(crate) fn trim_idle(&mut self) {
        // [Perf Why]: Retain warm retained-paint entries across idle periods (I13) so the first
        // interaction after 5s idle avoids full subtree rebuilds; reclaim only excess scratch cap.
        self.entries.shrink_to_fit();
        self.capture_reusable_stack.shrink_to_fit();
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
        let parent_ok = self.capture_reusable_stack.last().copied().unwrap_or(true);
        if !initially_reusable {
            self.mark_current_capture_unreusable();
        }
        self.capture_reusable_stack
            .push(initially_reusable && parent_ok);
    }

    pub(crate) fn pop_capture_scope(&mut self) -> bool {
        self.capture_reusable_stack.pop().unwrap_or(false)
    }

    pub(crate) fn try_get(
        &self,
        id: NodeId,
        env_key: &SubtreeEnvKey,
        scroll: (f32, f32),
    ) -> Option<(&[DrawPrimitive], (f32, f32))> {
        let entry = self.entries.get(&id)?;
        if entry.env_key != *env_key {
            return None;
        }
        let same_scroll = entry.scroll.0.to_bits() == scroll.0.to_bits()
            && entry.scroll.1.to_bits() == scroll.1.to_bits();
        if !same_scroll && !entry.scroll_relocatable {
            return None;
        }
        Some((entry.primitives.as_slice(), entry.scroll))
    }

    pub(crate) fn insert(
        &mut self,
        id: NodeId,
        env_key: SubtreeEnvKey,
        scroll: (f32, f32),
        slice: &[DrawPrimitive],
        allow_scroll_relocate: bool,
    ) {
        self.remove_node(id);
        if slice.len() > MAX_PRIMS_PER_SUBTREE
            || self.entries.len() >= self.max_entries
            || self.total_prims + slice.len() > self.max_total_prims
        {
            return;
        }
        let clip_rect_bits = env_key.clip_rect_bits;
        let scroll_relocatable = allow_scroll_relocate
            && env_key.affine_bits == IDENTITY_AFFINE_BITS
            && slice.iter().all(|p| {
                !p.is_layer_op()
                    && primitive_has_scroll_relocatable_transform(p)
                    && p.clip_rect().map(|r| {
                        [
                            r.x.to_bits(),
                            r.y.to_bits(),
                            r.width.to_bits(),
                            r.height.to_bits(),
                        ]
                    }) == clip_rect_bits
                    && p.clip_radii().map(f32::to_bits) == env_key.clip_radii_bits
            });
        self.total_prims += slice.len();
        self.entries.insert(
            id,
            CachedSubtreeEntry {
                env_key,
                scroll,
                scroll_relocatable,
                primitives: slice.to_vec(),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_tree::ViewTree;
    use krui_scene::PaintScene;
    use krui_style::{Affine2, Color, CompiledStyle, Dimension};
    use krui_ui_types::DamageTrackingMode;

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
        let r = tree.create_compiled_node(
            None,
            "div",
            crate::view_tree::ElementAttrs::default(),
            def,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let c = tree.create_compiled_node(
            Some(r),
            "div",
            crate::view_tree::ElementAttrs::default(),
            def,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let _ = tree.create_compiled_node(
            Some(c),
            "div",
            crate::view_tree::ElementAttrs::default(),
            st,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let inp = tree.create_compiled_node(
            Some(r),
            "input",
            crate::view_tree::ElementAttrs::default(),
            st,
            crate::view_tree::ElementRoleFlags::INPUT,
        );
        (c, inp)
    }

    fn sibling_env_key(tree: &ViewTree) -> SubtreeEnvKey {
        let env = StackEnv {
            scroll: (0.0, 0.0),
            clip: crate::view_tree::clip_shape::ClipState::NONE,
            hoisted_clip: crate::view_tree::style_bridge::stacking_env::HoistedClipStack::EMPTY,
            affine: Affine2::IDENTITY,
            opacity: 1.0,
            inherited_color: None,
            parent_is_flex_or_grid: true,
            scene_flags: crate::view_tree::stacking::SceneFastFlags {
                any_top_layer: false,
                any_neg_z: false,
            },
            parent_3d: None,
            in_layer_or_perspective: false,
            compositor_layer: None,
            non_scroll_compositor_layer: None,
            hit_non_scroll_affine: Affine2::IDENTITY,
            hit_non_scroll_parent_3d: None,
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
        drop(tree.build_paint_scene_with_damage_into(400, 200, &mut scene));
        assert!(tree.set_focus_to_node(inp));
        drop(tree.build_paint_scene_with_damage_into(400, 200, &mut scene));
        let key = sibling_env_key(&tree);
        assert!(
            tree.inner
                .borrow()
                .dirty
                .try_get_cached_subtree(card, &key, (0.0, 0.0))
                .is_some()
        );
        tree.reset_perf_scene_stats();
        let _ = tree.set_caret_visible(false);
        drop(tree.build_paint_scene_with_damage_into(400, 200, &mut scene));
        assert!(
            tree.inner
                .borrow()
                .dirty
                .try_get_cached_subtree(card, &key, (0.0, 0.0))
                .is_some()
        );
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
        let root = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let ov = tree.create_element_node(
            Some(root),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(ov, &["overlays"]);
        let scrim = tree.create_element_node(
            Some(ov),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(scrim, &["scrim"]);
        let dlg = tree.create_element_node(
            Some(scrim),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(dlg, &["dialog"]);
        let actions = tree.create_element_node(
            Some(dlg),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(actions, &["actions"]);
        let btn = tree.create_element_node(
            Some(actions),
            "button",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(btn, &["btn"]);

        let mut scene = PaintScene::new(400, 300, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        assert!(!scene
            .primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::StyledBox { background_color, .. } if *background_color == Color::WHITE)));

        tree.set_element_classes(scrim, &["scrim", "open"]);
        let _ = tree.tick_transitions(1.0 / 120.0);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        let _ = tree.tick_transitions(0.45);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));

        let (fresh_scene, _) = tree.build_paint_scene(400, 300);
        assert!(fresh_scene
            .primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::StyledBox { background_color, .. } if *background_color == Color::WHITE)));
    }

    #[test]
    fn retained_paint_cache_enforces_low_memory_budget() {
        let mut cache = RetainedPaintCache::default();
        cache.set_memory_budget(krui_scene::ResolvedMemoryBudget::LOW_MEMORY);
        let dummy_key = SubtreeEnvKey {
            flags_bits: 0,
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
            cache.insert(NodeId::new(i, 1), dummy_key, (0.0, 0.0), &batch, true);
        }
        assert!(cache.total_prims <= LOW_MEM_MAX_TOTAL_CACHED_PRIMS);
        assert_eq!(cache.total_prims, LOW_MEM_MAX_TOTAL_CACHED_PRIMS);
    }

    #[test]
    fn filtered_ancestor_skips_child_paint_slot_recording() {
        let mut tree = ViewTree::new();
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 8,
        });
        let root = tree.create_html_element(None, "div");
        tree.set_inline_style(root, "width: 400px; height: 300px; display: flex;");
        let blurred = tree.create_html_element(Some(root), "div");
        tree.set_inline_style(blurred, "width: 120px; height: 120px; filter: blur(8px);");
        let child = tree.create_html_element(Some(blurred), "div");
        tree.set_inline_style(child, "width: 60px; height: 60px; background: #ff0000;");
        let plain = tree.create_html_element(Some(root), "div");
        tree.set_inline_style(plain, "width: 60px; height: 60px; background: #00ff00;");
        let mut scene = PaintScene::new(400, 300, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(400, 300, &mut scene));
        let inner = tree.inner.borrow();
        assert!(inner.dirty.paint_slot(child).is_none());
        assert!(inner.dirty.paint_slot(plain).is_some());
    }

    #[test]
    fn scroll_shifted_retained_cache_replay_matches_fresh_rebuild() {
        let mut tree = ViewTree::new();
        tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 8,
        });
        tree.add_author_stylesheet(
            ".vp { width: 200px; height: 120px; overflow-y: scroll; }
             .row { width: 180px; height: 40px; }
             .card { width: 160px; height: 32px; background-color: rgb(30, 90, 180); }",
        );
        let vp = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_element_classes(vp, &["vp"]);
        for _ in 0..6 {
            let row = tree.create_element_node(
                Some(vp),
                "div",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            tree.set_element_classes(row, &["row"]);
            let card = tree.create_element_node(
                Some(row),
                "div",
                None,
                None,
                crate::view_tree::ElementRoleFlags::NONE,
            );
            tree.set_element_classes(card, &["card"]);
        }
        let mut cached_scene = PaintScene::new(200, 120, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(200, 120, &mut cached_scene));
        for scroll_y in [12.0_f32, 48.0, 96.0] {
            let replays_before = tree.perf_scene_stats().cached_subtree_replays;
            assert!(tree.set_scroll_offsets(vp, 0.0, scroll_y));
            drop(tree.build_paint_scene_with_damage_into(200, 120, &mut cached_scene));
            let replays_after = tree.perf_scene_stats().cached_subtree_replays;
            assert!(
                replays_after > replays_before,
                "expected scroll-relative replay for scroll_y={scroll_y}"
            );
            let mut fresh = PaintScene::new(200, 120, Color::TRANSPARENT);
            tree.inner.borrow_mut().dirty.mark_full_dirty();
            drop(tree.build_paint_scene_with_damage_into(200, 120, &mut fresh));
            assert_eq!(
                cached_scene.primitives, fresh.primitives,
                "scroll_y={scroll_y}"
            );
        }
        let last_row_y = 200.0 - 96.0;
        assert!(
            cached_scene.primitives.iter().any(|p| matches!(
                p,
                DrawPrimitive::StyledBox { rect, background_color, .. }
                    if *background_color == Color::rgb(30, 90, 180)
                        && (rect.y - last_row_y).abs() < 0.5
            )),
            "partially culled scroll container must expose newly visible rows on scroll"
        );
    }

    #[test]
    fn rotated_descendant_is_never_replayed_with_stale_pivot_on_scroll() {
        let mut tree = ViewTree::new();
        let vp = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(vp, "width: 200px; height: 100px; overflow-y: scroll;");
        let card = tree.create_element_node(
            Some(vp),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(card, "width: 120px; height: 240px;");
        let rot = tree.create_element_node(
            Some(card),
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        tree.set_inline_style(
            rot,
            "width: 40px; height: 20px; margin-top: 50px; margin-left: 10px; background: #e04040; transform: rotate(90deg);",
        );
        let mut cached = PaintScene::new(200, 100, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut cached));
        assert!(tree.set_scroll_offsets(vp, 0.0, 100.0));
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut cached));

        let mut fresh = PaintScene::new(200, 100, Color::TRANSPARENT);
        tree.inner.borrow_mut().dirty.mark_full_dirty();
        drop(tree.build_paint_scene_with_damage_into(200, 100, &mut fresh));
        assert_eq!(cached.primitives, fresh.primitives);
    }
}
