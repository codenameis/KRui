//! Retained subtree paint cache, O(1) stacking counter sync, and viewport culling checks.

use crate::scene::{CanvasRedrawMode, DrawPrimitive, PaintScene};
use crate::view_tree::dom::sparse_tables::NodeFlags;
use crate::view_tree::paint::{intersect_rects, NodePaintFrame};
use crate::view_tree::stacking::{creates_stacking_context, is_top_layer_node, StackEnv};
use crate::view_tree::{A11yId, NodeId, ViewTreeInner};
use krui_style::{Affine2, Color, DisplayMode, PositionMode};
use std::collections::HashMap;

const MAX_RETAINED_SUBTREE_ENTRIES: usize = 4_096;
const MAX_PRIMS_PER_SUBTREE: usize = 512;
const MAX_TOTAL_CACHED_PRIMS: usize = 32_768;
const FLAG_SC_ENTRY: u8 = 1 << 0;
const FLAG_PARENT_FLEX_GRID: u8 = 1 << 1;
const FLAG_ANY_TOP_LAYER: u8 = 1 << 2;
const FLAG_ANY_NEG_Z: u8 = 1 << 3;
const FLAG_CARET_VISIBLE: u8 = 1 << 4;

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
        let vp = inner.incremental.current_paint_viewport;
        let mut flags_bits = 0u8;
        if is_sc_entry {
            flags_bits |= FLAG_SC_ENTRY;
        }
        if env.parent_is_flex_or_grid {
            flags_bits |= FLAG_PARENT_FLEX_GRID;
        }
        if env.any_top_layer {
            flags_bits |= FLAG_ANY_TOP_LAYER;
        }
        if env.any_neg_z {
            flags_bits |= FLAG_ANY_NEG_Z;
        }
        if inner.caret_visible {
            flags_bits |= FLAG_CARET_VISIBLE;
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
            scale_factor_bits: inner.scale_factor.to_bits(),
            viewport_bits: [
                vp.x.to_bits(),
                vp.y.to_bits(),
                vp.width.to_bits(),
                vp.height.to_bits(),
            ],
            propagated_canvas_idx: inner.propagated_canvas_node.map(|n| n.index),
        })
    }
}

struct CachedSubtreeEntry {
    env_key: SubtreeEnvKey,
    primitives: Vec<DrawPrimitive>,
}

/// Caches clean emitted `DrawPrimitive` slices per non-dirty subtree `NodeId`.
#[derive(Default)]
pub(crate) struct RetainedPaintCache {
    entries: HashMap<NodeId, CachedSubtreeEntry>,
    total_prims: usize,
    frame_vp: (u32, u32),
    frame_scale_bits: u32,
    frame_clear: Color,
    capture_reusable_stack: Vec<bool>,
}

impl RetainedPaintCache {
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
        if slice.len() > MAX_PRIMS_PER_SUBTREE {
            return;
        }
        self.remove_node(id);
        if self.entries.len() >= MAX_RETAINED_SUBTREE_ENTRIES
            || self.total_prims + slice.len() > MAX_TOTAL_CACHED_PRIMS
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
        || inner.sparse.active_transitions.contains_key(&id)
        || inner.keyframes.has_node(id)
    {
        return true;
    }
    inner
        .sparse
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
        inner
            .incremental
            .retained_cache
            .mark_current_capture_unreusable();
        return false;
    }
    let Some(slice) = inner.incremental.retained_cache.try_get(node_id, &env_key) else {
        return false;
    };
    scene.primitives.extend_from_slice(slice);
    inner.incremental.perf_stats.cached_subtree_replays += 1;
    true
}

pub(crate) fn finish_subtree_capture(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    env: &StackEnv,
    is_sc_entry: bool,
    start_len: usize,
    queues_clean: bool,
    scene: &PaintScene,
) {
    let scope_reusable = inner.incremental.retained_cache.pop_capture_scope();
    let child_len = inner.node(node_id).map_or(0, |n| n.children.len());
    if let Some(node) = inner.node_mut(node_id) {
        node.set_subtree_paint_dirty(false);
    }
    if child_len == 0 || !queues_clean || !scope_reusable {
        if !queues_clean {
            inner
                .incremental
                .retained_cache
                .mark_current_capture_unreusable();
        }
        return;
    }
    if let Some(env_key) = SubtreeEnvKey::from_env(inner, env, is_sc_entry) {
        let slice = &scene.primitives[start_len..];
        inner
            .incremental
            .retained_cache
            .insert(node_id, env_key, slice);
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
        || (env.any_top_layer && is_top_layer_node(inner, node_id))
    {
        return false;
    }
    let vp = inner.incremental.current_paint_viewport;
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
    let is_root = inner.roots.contains(&node_id);
    let is_tl = is_top_layer_node(inner, node_id);
    Some(creates_stacking_context(
        n,
        &n.style.paint,
        is_root,
        is_tl,
        parent_is_fg,
    ))
}

pub(crate) fn mark_node_dirty_ancestors(inner: &mut ViewTreeInner, start: NodeId) {
    let mut cur = Some(start);
    let mut is_first = true;
    while let Some(id) = cur {
        let Some(node) = inner.nodes.get_mut(id.index as usize) else {
            break;
        };
        if !node.alive() || node.id.generation != id.generation {
            break;
        }
        let already_dirty = node.is_subtree_paint_dirty();
        node.set_subtree_paint_dirty(true);
        let next = node.parent;
        if !is_first && already_dirty {
            break;
        }
        is_first = false;
        cur = next;
    }
}

pub(crate) fn sync_node_stacking_counters_inner(inner: &mut ViewTreeInner, id: NodeId) {
    let idx = id.index as usize;
    let Some(n) = inner.nodes.get_mut(idx) else {
        return;
    };
    let alive = n.alive() && n.id.generation == id.generation;
    let want_dialog = alive && !n.is_anchor() && n._tag == "dialog";
    let want_neg_z =
        alive && !n.is_anchor() && n.style.layout.has_z_index && n.style.layout.z_index < 0;
    let was_dialog = n.flags.contains(NodeFlags::COUNTED_DIALOG);
    let was_neg_z = n.flags.contains(NodeFlags::COUNTED_NEG_Z);
    n.flags.set(NodeFlags::COUNTED_DIALOG, want_dialog);
    n.flags.set(NodeFlags::COUNTED_NEG_Z, want_neg_z);
    if want_dialog != was_dialog {
        if want_dialog {
            inner.incremental.live_dialog_count += 1;
        } else {
            inner.incremental.live_dialog_count =
                inner.incremental.live_dialog_count.saturating_sub(1);
        }
    }
    if want_neg_z != was_neg_z {
        if want_neg_z {
            inner.incremental.live_neg_z_count += 1;
        } else {
            inner.incremental.live_neg_z_count =
                inner.incremental.live_neg_z_count.saturating_sub(1);
        }
    }
}

pub(crate) fn dec_stacking_counters_before_unmount(inner: &mut ViewTreeInner, idx: usize) {
    let Some(n) = inner.nodes.get_mut(idx) else {
        return;
    };
    if n.flags.contains(NodeFlags::COUNTED_DIALOG) {
        n.flags.set(NodeFlags::COUNTED_DIALOG, false);
        inner.incremental.live_dialog_count = inner.incremental.live_dialog_count.saturating_sub(1);
    }
    if n.flags.contains(NodeFlags::COUNTED_NEG_Z) {
        n.flags.set(NodeFlags::COUNTED_NEG_Z, false);
        inner.incremental.live_neg_z_count = inner.incremental.live_neg_z_count.saturating_sub(1);
    }
}

pub(crate) fn record_node_slot_if_active(
    inner: &mut ViewTreeInner,
    frame: &NodePaintFrame,
    env: &StackEnv,
    start_len: usize,
    end_len: usize,
    is_sc: bool,
    scene: &PaintScene,
) {
    if !matches!(
        inner.damage_tracker.mode(),
        krui_style::DamageTrackingMode::BoundingRects { .. }
    ) || end_len < start_len
    {
        return;
    }
    if frame.child_len > 0 || env.parent_3d.is_some() || env.hoisted_clip.is_some() {
        return;
    }
    let slice = &scene.primitives[start_len..end_len];
    if slice
        .iter()
        .any(|p| matches!(p, DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer))
    {
        return;
    }
    inner.incremental.paint_slots.record_slot(
        frame.node_id,
        start_len,
        end_len - start_len,
        *env,
        is_sc,
        slice,
        inner.scale_factor,
        (scene.width, scene.height),
    );
}
