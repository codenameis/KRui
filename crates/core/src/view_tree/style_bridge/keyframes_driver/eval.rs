//! Keyframe track ticking, CSS animation syncing, and `ViewTree` keyframe API.

use super::{
    AnimationTrack, NodeKeyframeState, active_track_count, apply_layout_if_changed,
    is_node_animation_visible, is_node_in_animation_viewport, sync_node_tier2_layout,
    track_is_active, track_waiting_in_delay,
};
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_style::{AnimationListRef, AnimationSpec, KeyframesDef};
use std::collections::HashMap;

pub(crate) fn sync_node_css_animations(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    next_ref: AnimationListRef,
) {
    let prev = inner
        .dom
        .sparse()
        .last_cascaded_animations
        .get(&node_id)
        .copied()
        .unwrap_or(AnimationListRef::Empty);
    if prev == next_ref {
        return;
    }
    inner.dom.set_last_cascaded_animations(node_id, next_ref);
    set_node_animations_inner(inner, node_id, next_ref.to_vec());
}

fn def_touches_transform(def: &KeyframesDef) -> bool {
    use krui_style::PaintPatchOp;
    def.stops.iter().any(|s| {
        s.paint_ops.iter().any(|op| {
            matches!(
                op,
                PaintPatchOp::Transform(_)
                    | PaintPatchOp::TransformOrigin(_, _)
                    | PaintPatchOp::TransformList(_)
                    | PaintPatchOp::Translate(_, _)
                    | PaintPatchOp::RotateDeg(_)
                    | PaintPatchOp::Scale(_, _)
            )
        })
    })
}

#[derive(Clone, Copy)]
struct TrackVisFlags(u8);

impl TrackVisFlags {
    const EMPTY: Self = Self(0);
    const DOM_VISIBLE: u8 = 1 << 0;
    const IN_VIEWPORT: u8 = 1 << 1;
    const REDUCED: u8 = 1 << 2;

    const fn with(self, bit: u8, on: bool) -> Self {
        Self(if on { self.0 | bit } else { self.0 })
    }

    const fn has(self, bit: u8) -> bool {
        (self.0 & bit) != 0
    }
}

fn advance_node_tracks(
    st: &mut NodeKeyframeState,
    defs: &HashMap<String, KeyframesDef>,
    vis: TrackVisFlags,
    dt_ms: f64,
) -> (usize, bool, bool, bool) {
    let mut active = 0usize;
    let mut has_tier2 = st.base_layout.is_some();
    let mut paint_dirty = false;
    let mut touches_tf = false;
    let allowed = vis.has(TrackVisFlags::DOM_VISIBLE) && !vis.has(TrackVisFlags::REDUCED);
    let in_vp = vis.has(TrackVisFlags::IN_VIEWPORT);
    for (spec, tr) in st.specs.iter().zip(st.tracks.iter_mut()) {
        let def = defs.get(&spec.name);
        if !track_is_active(spec, tr.elapsed_ms, def, allowed) {
            continue;
        }
        let was_wait = track_waiting_in_delay(spec, tr.elapsed_ms);
        tr.elapsed_ms += dt_ms;
        let now_wait = track_waiting_in_delay(spec, tr.elapsed_ms);
        if !in_vp {
            continue;
        }
        active += 1;
        if was_wait && now_wait {
            continue;
        }
        let touches_layout = def.is_some_and(|d| d.touches_layout);
        if touches_layout {
            has_tier2 = true;
        }
        if !touches_layout || def.is_some_and(|d| d.stops.iter().any(|s| !s.paint_ops.is_empty())) {
            paint_dirty = true;
            touches_tf |= def.is_some_and(def_touches_transform);
        }
    }
    (active, has_tier2, paint_dirty, touches_tf)
}

pub(crate) fn tick_keyframes(inner: &mut ViewTreeInner, dt_seconds: f32) -> usize {
    if inner.style.animations_paused() || inner.style.keyframes().nodes.is_empty() {
        return 0;
    }
    let dt_ms = if dt_seconds.is_finite() && dt_seconds > 0.0 {
        (dt_seconds as f64) * 1000.0
    } else {
        0.0
    };
    let reduced = inner.style.effective_reduced_motion();
    let node_ids: Vec<NodeId> = inner.style.keyframes().nodes.keys().copied().collect();
    let mut active_count = 0usize;
    let mut paint_only_nodes = Vec::new();
    let mut transform_dirty_nodes = Vec::new();
    let mut tier2_nodes = Vec::new();
    for nid in node_ids {
        let dom_visible = is_node_animation_visible(inner, nid);
        let in_viewport = dom_visible && is_node_in_animation_viewport(inner, nid);
        let (defs, kf_nodes) = inner.style.keyframes_mut().split_mut();
        let Some(st) = kf_nodes.get_mut(&nid) else {
            continue;
        };
        let (act, has_tier2, paint_dirty, touches_tf) = advance_node_tracks(
            st,
            defs,
            TrackVisFlags::EMPTY
                .with(TrackVisFlags::DOM_VISIBLE, dom_visible)
                .with(TrackVisFlags::IN_VIEWPORT, in_viewport)
                .with(TrackVisFlags::REDUCED, reduced),
            dt_ms,
        );
        active_count += act;
        if has_tier2 && in_viewport {
            tier2_nodes.push(nid);
        }
        if paint_dirty {
            paint_only_nodes.push(nid);
            if touches_tf {
                transform_dirty_nodes.push(nid);
            }
        }
    }
    for nid in transform_dirty_nodes {
        inner.mark_unbounded_visual_upward(nid);
    }
    for nid in paint_only_nodes {
        inner.mark_node_paint_only_dirty(nid);
    }
    for nid in tier2_nodes {
        let _ = sync_node_tier2_layout(inner, nid);
    }
    active_count
}

pub(crate) fn set_node_animations_inner(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    specs: Vec<AnimationSpec>,
) {
    if !inner
        .node(node_id)
        .is_some_and(|n| n.alive() && !n.is_anchor())
    {
        return;
    }
    if specs.is_empty() {
        if let Some(old) = inner.style.keyframes_mut().nodes.remove(&node_id) {
            if let Some(base) = old.base_layout {
                let _ = apply_layout_if_changed(inner, node_id, base);
            }
            inner.mark_dirty();
        }
        return;
    }
    let old = inner.style.keyframes_mut().nodes.remove(&node_id);
    let mut old_elapsed: HashMap<String, f64> = HashMap::new();
    let base_layout = old.as_ref().and_then(|o| o.base_layout);
    if let Some(prev) = old {
        for tr in prev.tracks {
            old_elapsed.entry(tr.name).or_insert(tr.elapsed_ms);
        }
    }
    let tracks = specs
        .iter()
        .map(|s| AnimationTrack {
            name: s.name.clone(),
            elapsed_ms: old_elapsed.get(&s.name).copied().unwrap_or(0.0),
        })
        .collect();
    let touches_tf = {
        let kf = inner.style.keyframes();
        specs.iter().any(|s| {
            kf.definitions
                .get(&s.name)
                .is_some_and(def_touches_transform)
        })
    };
    inner.style.keyframes_mut().nodes.insert(
        node_id,
        NodeKeyframeState {
            specs,
            tracks,
            base_layout,
        },
    );
    if touches_tf {
        inner.mark_unbounded_visual_upward(node_id);
    }
    let _ = sync_node_tier2_layout(inner, node_id);
    inner.mark_dirty();
}

pub(crate) fn resync_all_keyframes(inner: &mut ViewTreeInner) {
    let ids: Vec<NodeId> = inner.style.keyframes().nodes.keys().copied().collect();
    for nid in ids {
        let touches_tf = {
            let kf = inner.style.keyframes();
            kf.nodes.get(&nid).is_some_and(|st| {
                st.specs.iter().any(|s| {
                    kf.definitions
                        .get(&s.name)
                        .is_some_and(def_touches_transform)
                })
            })
        };
        if touches_tf {
            inner.mark_unbounded_visual_upward(nid);
        }
        let _ = sync_node_tier2_layout(inner, nid);
    }
    if !inner.style.keyframes().nodes.is_empty() {
        inner.mark_dirty();
    }
}

impl ViewTree {
    /// Registers or updates document `@keyframes` definitions without discarding other rules.
    pub fn register_keyframes(&mut self, defs: Vec<KeyframesDef>) {
        if defs.is_empty() {
            return;
        }
        let mut inner = self.inner.borrow_mut();
        for def in defs {
            inner
                .style
                .keyframes_mut()
                .definitions
                .insert(def.name.clone(), def);
        }
        resync_all_keyframes(&mut inner);
    }

    /// Replaces the active document `@keyframes` table (used during debug CSS hot-patch).
    pub fn replace_keyframes(&mut self, defs: Vec<KeyframesDef>) {
        let mut inner = self.inner.borrow_mut();
        inner.style.keyframes_mut().replace_definitions(defs);
        resync_all_keyframes(&mut inner);
    }

    /// Attaches compiled `animation` declarations (`AnimationSpec` list) to `node_id`.
    pub fn set_node_animations(&mut self, node_id: NodeId, specs: Vec<AnimationSpec>) {
        let mut inner = self.inner.borrow_mut();
        set_node_animations_inner(&mut inner, node_id, specs);
    }

    /// Returns the number of actively advancing `@keyframes` tracks (excludes paused, hidden,
    /// `prefers-reduced-motion: reduce`, unmounted, and finished animations).
    pub fn active_keyframe_count(&self) -> usize {
        active_track_count(&self.inner.borrow())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::{KeyframeStop, LayoutPatchOp, PaintPatchOp, TransitionCurve};

    #[test]
    fn concurrent_tier2_and_tier1_keyframes_both_advance_and_removal_marks_dirty() {
        let mut tree = ViewTree::new();
        tree.set_unstyled(true);
        let node = tree.create_element_node(
            None,
            "div",
            None,
            None,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        drop(tree.build_paint_scene(200, 200));
        tree.register_keyframes(vec![
            KeyframesDef {
                name: "grow".into(),
                touches_layout: true,
                stops: vec![
                    KeyframeStop {
                        offset: 0.0,
                        paint_ops: Vec::new(),
                        layout_ops: vec![LayoutPatchOp::Width(krui_style::Dimension::Px(40.0))],
                        easing: None,
                    },
                    KeyframeStop {
                        offset: 1.0,
                        paint_ops: Vec::new(),
                        layout_ops: vec![LayoutPatchOp::Width(krui_style::Dimension::Px(80.0))],
                        easing: None,
                    },
                ],
            },
            KeyframesDef {
                name: "fade".into(),
                touches_layout: false,
                stops: vec![
                    KeyframeStop {
                        offset: 0.0,
                        paint_ops: vec![PaintPatchOp::Opacity(1.0)],
                        layout_ops: Vec::new(),
                        easing: None,
                    },
                    KeyframeStop {
                        offset: 1.0,
                        paint_ops: vec![PaintPatchOp::Opacity(0.2)],
                        layout_ops: Vec::new(),
                        easing: None,
                    },
                ],
            },
        ]);
        tree.set_node_animations(
            node,
            vec![
                AnimationSpec {
                    name: "grow".into(),
                    duration_ms: 1000,
                    timing: TransitionCurve::Linear,
                    ..AnimationSpec::default()
                },
                AnimationSpec {
                    name: "fade".into(),
                    duration_ms: 1000,
                    timing: TransitionCurve::Linear,
                    ..AnimationSpec::default()
                },
            ],
        );
        let _ = tree.tick_transitions(0.5);
        assert!(
            tree.is_paint_dirty(),
            "Tier-1 keyframe must mark paint dirty"
        );
        let mid_op = tree.node_effective_paint(node).expect("paint").opacity;
        assert!(mid_op < 0.9, "expected Tier-1 opacity < 0.9, got {mid_op}");
        drop(tree.build_paint_scene(200, 200));

        tree.set_node_animations(node, Vec::new());
        assert!(tree.is_paint_dirty(), "removing keyframes must mark dirty");
    }
}
