//! Two-tier `@keyframes` animation driver for `ViewTree`.
//!
//! Tier-1 compositor keyframes (`!touches_layout`) sample only into paint state with
//! zero Taffy relayouts. Tier-2 layout keyframes (`touches_layout`) update Taffy only
//! on animated nodes and restore/resync cleanly on completion or CSS hot-patch.

mod eval;
pub(crate) use self::eval::{resync_all_keyframes, sync_node_css_animations, tick_keyframes};
use crate::view_tree::content_box::sync_node_text_context;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_style::{
    sample_keyframes_with_timing_and_size, AnimationSpec, DisplayMode, KeyframesDef, LayoutStyle,
    PaintStyle,
};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub(super) struct AnimationTrack {
    pub(super) name: String,
    pub(super) elapsed_ms: f64,
}

#[derive(Clone, Debug, Default)]
pub(super) struct NodeKeyframeState {
    pub(super) specs: Vec<AnimationSpec>,
    pub(super) tracks: Vec<AnimationTrack>,
    pub(super) base_layout: Option<LayoutStyle>,
}

/// Retained document `@keyframes` definitions and active per-node playback tracks.
#[derive(Clone, Debug, Default)]
pub(crate) struct KeyframeDriver {
    pub(super) definitions: HashMap<String, KeyframesDef>,
    pub(super) nodes: HashMap<NodeId, NodeKeyframeState>,
}

impl KeyframeDriver {
    pub(super) fn replace_definitions(&mut self, defs: Vec<KeyframesDef>) {
        self.definitions.clear();
        for def in defs {
            self.definitions.insert(def.name.clone(), def);
        }
    }

    pub(super) fn split_mut(
        &mut self,
    ) -> (
        &HashMap<String, KeyframesDef>,
        &mut HashMap<NodeId, NodeKeyframeState>,
    ) {
        (&self.definitions, &mut self.nodes)
    }

    pub(crate) fn purge_node(&mut self, id: NodeId) {
        self.nodes.remove(&id);
    }

    pub(crate) fn clear_all(&mut self) {
        self.definitions.clear();
        self.nodes.clear();
    }

    pub(crate) fn has_node(&self, id: NodeId) -> bool {
        self.nodes.contains_key(&id)
    }

    pub(crate) fn has_tier2_layout_node(&self, id: NodeId) -> bool {
        self.nodes.get(&id).is_some_and(|st| {
            st.base_layout.is_some()
                || st.specs.iter().any(|s| {
                    self.definitions
                        .get(&s.name)
                        .is_some_and(|d| d.touches_layout)
                })
        })
    }

    pub(crate) fn update_base_layout_if_tracked(&mut self, id: NodeId, base: LayoutStyle) {
        if let Some(st) = self.nodes.get_mut(&id) {
            if st.base_layout.is_some() {
                st.base_layout = Some(base);
            }
        }
    }
}

pub(crate) fn is_node_animation_visible(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    let mut cur = Some(node_id);
    while let Some(nid) = cur {
        let Some(node) = inner.node(nid) else {
            return false;
        };
        if !node.alive() || node.is_anchor() || node.style.layout.display == DisplayMode::None {
            return false;
        }
        cur = node.parent;
    }
    true
}

pub(super) fn is_node_in_animation_viewport(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    if inner.dom.node_flags_quarantined(node_id) {
        return false;
    }
    let Some(node) = inner.node(node_id) else {
        return false;
    };
    if node.has_unbounded_visual() {
        return true;
    }
    let r = node.world_rect;
    if r.width <= 0.0 || r.height <= 0.0 {
        return true;
    }
    let (vw, vh) = inner.style.last_viewport();
    if vw <= 0.0 || vh <= 0.0 {
        return true;
    }
    let (mut sx, mut sy) = (0.0_f32, 0.0_f32);
    if node.style.layout.position != krui_style::PositionMode::Fixed {
        let mut cur = node.parent;
        while let Some(pid) = cur {
            let Some(pnode) = inner.node(pid) else {
                break;
            };
            if pnode.is_quarantined() {
                return false;
            }
            if pnode.style.layout.is_scroll_container() {
                if let Some(sc) = inner.scroll(pid) {
                    sx += sc.scroll_x;
                    sy += sc.scroll_y;
                }
            }
            if pnode.style.layout.position == krui_style::PositionMode::Fixed {
                break;
            }
            cur = pnode.parent;
        }
    }
    let vx0 = r.x - sx;
    let vy0 = r.y - sy;
    vx0 <= vw + 64.0 && vx0 + r.width >= -64.0 && vy0 <= vh + 64.0 && vy0 + r.height >= -64.0
}

pub(super) fn track_is_active(
    spec: &AnimationSpec,
    elapsed_ms: f64,
    def: Option<&KeyframesDef>,
    allowed: bool,
) -> bool {
    if !allowed || spec.paused || !spec.is_configured() {
        return false;
    }
    if def.is_none_or(|d| d.stops.is_empty()) {
        return false;
    }
    match spec.iterations {
        None => true,
        Some(iters) => {
            let end_ms =
                (spec.delay_ms as f64) + (spec.duration_ms as f64) * (iters.max(0.0) as f64);
            elapsed_ms < end_ms
        }
    }
}

pub(crate) fn has_active_tracks(inner: &ViewTreeInner) -> bool {
    if inner.style.animations_paused() || inner.style.keyframes().nodes.is_empty() {
        return false;
    }
    let reduced = inner.style.effective_reduced_motion();
    if reduced {
        return false;
    }
    let kf = inner.style.keyframes();
    kf.nodes.iter().any(|(&nid, st)| {
        let visible =
            is_node_animation_visible(inner, nid) && is_node_in_animation_viewport(inner, nid);
        st.specs.iter().zip(st.tracks.iter()).any(|(spec, tr)| {
            track_is_active(
                spec,
                tr.elapsed_ms,
                kf.definitions.get(&spec.name),
                visible && !reduced,
            )
        })
    })
}

pub(crate) fn active_track_count(inner: &ViewTreeInner) -> usize {
    if inner.style.animations_paused() || inner.style.keyframes().nodes.is_empty() {
        return 0;
    }
    let reduced = inner.style.effective_reduced_motion();
    if reduced {
        return 0;
    }
    let kf = inner.style.keyframes();
    let mut total = 0usize;
    for (&nid, st) in &kf.nodes {
        let visible =
            is_node_animation_visible(inner, nid) && is_node_in_animation_viewport(inner, nid);
        for (spec, tr) in st.specs.iter().zip(st.tracks.iter()) {
            if track_is_active(
                spec,
                tr.elapsed_ms,
                kf.definitions.get(&spec.name),
                visible && !reduced,
            ) {
                total += 1;
            }
        }
    }
    total
}

pub(crate) fn resolve_node_paint(
    inner: &ViewTreeInner,
    node_id: NodeId,
    paint: PaintStyle,
) -> PaintStyle {
    let kf = inner.style.keyframes();
    let Some(st) = kf.nodes.get(&node_id) else {
        return paint;
    };
    if !is_node_animation_visible(inner, node_id) {
        return paint;
    }
    let reduced = inner.style.effective_reduced_motion();
    let base_layout = LayoutStyle::default();
    let box_size = inner
        .node(node_id)
        .map_or((0.0, 0.0), |n| (n.world_rect.width, n.world_rect.height));
    let mut out = paint;
    for (spec, tr) in st.specs.iter().zip(st.tracks.iter()) {
        let Some(def) = kf.definitions.get(&spec.name) else {
            continue;
        };
        if let Some(t) = spec.sample_progress(tr.elapsed_ms, reduced) {
            let (next_paint, _) = sample_keyframes_with_timing_and_size(
                def,
                &out,
                &base_layout,
                t,
                spec.timing,
                box_size,
            );
            out = next_paint;
            if spec.paused || !track_is_active(spec, tr.elapsed_ms, Some(def), true) {
                out.transform_list = out.transform_list.promote_to_static();
            }
        }
    }
    out
}

pub(crate) fn sync_node_tier2_layout(inner: &mut ViewTreeInner, node_id: NodeId) -> bool {
    let needs_tier2 = {
        let kf = inner.style.keyframes();
        kf.nodes.get(&node_id).is_some_and(|st| {
            st.specs.iter().any(|s| {
                kf.definitions
                    .get(&s.name)
                    .is_some_and(|d| d.touches_layout)
            })
        })
    };
    if !needs_tier2 {
        let restored = inner
            .style
            .keyframes_mut()
            .nodes
            .get_mut(&node_id)
            .and_then(|st| st.base_layout.take());
        return restored.is_some_and(|base| apply_layout_if_changed(inner, node_id, base));
    }
    let (current_layout, box_size) = match inner.node(node_id) {
        Some(n) if n.alive() && !n.is_anchor() => {
            (n.style.layout, (n.world_rect.width, n.world_rect.height))
        }
        _ => return false,
    };
    let visible = is_node_animation_visible(inner, node_id);
    let reduced = inner.style.effective_reduced_motion();
    let (defs, kf_nodes) = inner.style.keyframes_mut().split_mut();
    let Some(st) = kf_nodes.get_mut(&node_id) else {
        return false;
    };
    let base = *st.base_layout.get_or_insert(current_layout);
    let mut target = base;
    if visible {
        let base_paint = PaintStyle::default();
        for (spec, tr) in st.specs.iter().zip(st.tracks.iter()) {
            let Some(def) = defs.get(&spec.name) else {
                continue;
            };
            if !def.touches_layout {
                continue;
            }
            if let Some(t) = spec.sample_progress(tr.elapsed_ms, reduced) {
                let (_, next_layout) = sample_keyframes_with_timing_and_size(
                    def,
                    &base_paint,
                    &target,
                    t,
                    spec.timing,
                    box_size,
                );
                target = next_layout;
            }
        }
    }
    apply_layout_if_changed(inner, node_id, target)
}

pub(super) fn apply_layout_if_changed(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    target: LayoutStyle,
) -> bool {
    let mut taffy_upd = None;
    if let Some(node) = inner.node_mut(node_id) {
        if node.style.layout == target {
            return false;
        }
        std::rc::Rc::make_mut(&mut node.style).layout = target;
        node.set_text_dirty(true);
        taffy_upd = node.taffy_node;
    }
    if let Some(tn) = taffy_upd {
        crate::view_tree::semantics::set_effective_taffy_layout(inner, node_id, tn, target);
        sync_node_text_context(inner, node_id);
    }
    inner.mark_dirty();
    true
}

pub(super) fn track_waiting_in_delay(spec: &AnimationSpec, elapsed_ms: f64) -> bool {
    spec.delay_ms > 0 && elapsed_ms < spec.delay_ms as f64
}

pub(crate) fn next_wake_ms(inner: &ViewTreeInner) -> Option<u64> {
    if inner.style.animations_paused() || inner.style.keyframes().nodes.is_empty() {
        return None;
    }
    let reduced = inner.style.effective_reduced_motion();
    if reduced {
        return None;
    }
    let kf = inner.style.keyframes();
    let mut min_delay: Option<f64> = None;
    for (&nid, st) in &kf.nodes {
        let visible =
            is_node_animation_visible(inner, nid) && is_node_in_animation_viewport(inner, nid);
        for (spec, tr) in st.specs.iter().zip(st.tracks.iter()) {
            let def = kf.definitions.get(&spec.name);
            if !track_is_active(spec, tr.elapsed_ms, def, visible && !reduced) {
                continue;
            }
            if !track_waiting_in_delay(spec, tr.elapsed_ms) {
                return Some(0);
            }
            let rem = (spec.delay_ms as f64 - tr.elapsed_ms).max(0.0);
            min_delay = Some(min_delay.map_or(rem, |m| m.min(rem)));
        }
    }
    min_delay.map(|d| d.ceil().max(1.0) as u64)
}
