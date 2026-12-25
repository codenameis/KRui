//! Per-node Stylo `StyleDamage` extraction, transition commit, and pseudo-element sync.

use super::restyle_commit::{
    commit_relayout_damage, write_styled_fields, RelayoutDamageInput, RestyleWriteCtx,
};
use crate::view_tree::content_box::sync_node_text_context;
use crate::view_tree::keyframes_driver::sync_node_css_animations;
use crate::view_tree::node::default_compiled_style;
use crate::view_tree::pseudo_sync::sync_pseudo_elements_for_node;
use crate::view_tree::semantics::sync_semantic_visibility;
use crate::view_tree::transitions::commit_node_paint_transition_from_prev;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_css_engine::{CssNodeId, StyleDamage};
use krui_style::{CompiledStyle, DisplayMode, LayoutStyle, PaintStyle, PositionMode};
use std::rc::Rc;

fn extract_stylo_node_styles(
    inner: &ViewTreeInner,
    vid: NodeId,
    sid: CssNodeId,
    is_synthetic: bool,
) -> (Rc<CompiledStyle>, Option<krui_css_engine::BoxMeta>, bool) {
    let lowered = inner.style.stylo().lowered_compiled_style(sid);
    let has_stylo_paint = lowered.is_some();
    let (mut compiled, meta_opt) = match lowered {
        Some((c, _inh, m)) => (c, Some(m)),
        None => (default_compiled_style(), None),
    };
    if is_synthetic {
        let mut paint = PaintStyle {
            text_color: compiled.paint.text_color,
            ..PaintStyle::default()
        };
        if let Some(reappliers) = inner.dom.sparse().paint_slot_reappliers.get(&vid) {
            for reapply in reappliers {
                reapply(&mut paint);
            }
        }
        let syn = CompiledStyle {
            layout: LayoutStyle {
                display: DisplayMode::Inline,
                ..LayoutStyle::default()
            },
            paint,
            text: compiled.text,
        };
        let reused = inner
            .node(vid)
            .filter(|n| *n.style == syn)
            .map(|n| Rc::clone(&n.style))
            .unwrap_or_else(|| Rc::new(syn));
        return (reused, None, has_stylo_paint);
    }
    if let Some(reappliers) = inner.dom.sparse().paint_slot_reappliers.get(&vid) {
        let mut_c = Rc::make_mut(&mut compiled);
        for reapply in reappliers {
            reapply(&mut mut_c.paint);
        }
    }
    (compiled, meta_opt, has_stylo_paint)
}

fn is_node_offscreen_for_bulk_transition(inner: &ViewTreeInner, vid: NodeId) -> bool {
    let Some(node) = inner.node(vid) else {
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
    {
        return false;
    }
    let b = inner.subtree_visual_bounds(vid);
    if b.width <= 0.0 && b.height <= 0.0 {
        return false;
    }
    let (vw, vh) = inner.style.last_viewport();
    if vw <= 0.0 || vh <= 0.0 {
        return false;
    }
    let (mut sx, mut sy) = (0.0_f32, 0.0_f32);
    let mut cur = node.parent;
    while let Some(pid) = cur {
        let Some(p) = inner.node(pid) else { break };
        if p.style.layout.position == PositionMode::Fixed {
            break;
        }
        if p.style.layout.is_scroll_container() {
            if let Some(sc) = inner.scroll(pid) {
                sx += sc.scroll_x;
                sy += sc.scroll_y;
            }
        }
        cur = p.parent;
    }
    let x = b.x - sx;
    let y = b.y - sy;
    x + b.width < -2.0 || x > vw + 2.0 || y + b.height < -2.0 || y > vh + 2.0
}

fn visual_bounds_affecting_paint_changed(a: &PaintStyle, b: &PaintStyle) -> bool {
    a.box_shadow != b.box_shadow
        || a.secondary_shadow != b.secondary_shadow
        || a.shadow_stack != b.shadow_stack
        || (a.outline_width - b.outline_width).abs() > 1e-4
        || (a.outline_offset - b.outline_offset).abs() > 1e-4
        || (a.filter.blur_px - b.filter.blur_px).abs() > 1e-4
}

#[derive(Clone, Copy)]
pub(super) struct RestylePassFlags {
    pub(super) is_bulk: bool,
    pub(super) has_size_containers: bool,
}

struct PreRestyleSnapshot {
    prev_target_style: Option<Rc<CompiledStyle>>,
    prev_bounds_affect: bool,
    prev_dp_sc: crate::view_tree::paint_scene::incremental_state::PrevNodePaintFlags,
    needs_unbounded: bool,
}

fn capture_pre_restyle_snapshot(
    inner: &ViewTreeInner,
    vid: NodeId,
    next_paint: &PaintStyle,
) -> PreRestyleSnapshot {
    let prev_node_style = inner.node(vid).map(|n| Rc::clone(&n.style));
    let prev_target_style = prev_node_style.map(|prev| {
        inner
            .dom
            .sparse()
            .last_target_styles
            .get(&vid)
            .cloned()
            .unwrap_or(prev)
    });
    let prev_bounds_affect = inner
        .node(vid)
        .is_some_and(|n| visual_bounds_affecting_paint_changed(&n.style.paint, next_paint));
    let parent_fg = inner
        .node(vid)
        .and_then(|n| n.parent)
        .and_then(|pid| inner.node(pid))
        .is_some_and(|p| crate::view_tree::stacking::is_flex_or_grid(p.style.layout.display));
    let prev_dp_sc = crate::view_tree::paint_scene::incremental_state::PrevNodePaintFlags::EMPTY
        .with_parent_fg(parent_fg)
        .with_created_sc(
            crate::view_tree::paint_scene::retained_cache::node_creates_sc(inner, vid, parent_fg)
                .unwrap_or(false),
        )
        .with_group_opacity(
            inner
                .node(vid)
                .is_some_and(|n| n.style.paint.opacity < 0.999),
        );
    let needs_unbounded =
        crate::view_tree::paint_scene::incremental_state::paint_needs_unbounded_upward(next_paint);
    PreRestyleSnapshot {
        prev_target_style,
        prev_bounds_affect,
        prev_dp_sc,
        needs_unbounded,
    }
}

pub(super) fn apply_stylo_node_damage(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    sid: CssNodeId,
    dmg: StyleDamage,
    flags: RestylePassFlags,
) {
    if inner.node(vid).is_none_or(|n| !n.alive() || n.is_anchor()) {
        return;
    }
    let is_synthetic = inner.node(vid).is_some_and(|n| n.is_synthetic_text_run());
    let (next_compiled, meta, has_stylo_paint) =
        extract_stylo_node_styles(inner, vid, sid, is_synthetic);

    let is_initial = !inner.node(vid).is_some_and(|n| n.is_style_initialized());
    let has_layout_slot = inner.dom.sparse().layout_slot_nodes.contains(&vid);
    let snap = capture_pre_restyle_snapshot(inner, vid, &next_compiled.paint);
    let (next_layout, next_tr, next_fs, next_anims) = (
        next_compiled.layout,
        next_compiled.paint.transition,
        next_compiled.text.font_size,
        next_compiled.paint.animations,
    );
    let Some(written) = write_styled_fields(
        inner,
        vid,
        RestyleWriteCtx {
            dmg,
            has_layout_slot,
            next_compiled,
            meta,
            is_synthetic,
        },
    ) else {
        return;
    };
    let (prev_dp, prev_layout, taffy_opt, text_changed) = (
        written.prev_dp,
        written.prev_layout,
        written.taffy_opt,
        written.text_changed,
    );
    let eff_layout = inner.node(vid).map_or(next_layout, |n| n.style.layout);
    crate::view_tree::style_bridge::content_visibility::sync_node_content_visibility_meta(
        inner, vid, meta,
    );
    let is_size_container = flags.has_size_containers && {
        let (ti, tb) = inner.style.stylo().container_type_axes(sid);
        ti || tb
    };
    inner
        .style
        .sync_size_container_tracking(vid, is_size_container);
    inner.sync_node_stacking_counters(vid);
    if snap.needs_unbounded {
        inner.mark_unbounded_visual_upward(vid);
    }
    if !flags.is_bulk && dmg != StyleDamage::Relayout && snap.prev_bounds_affect {
        crate::view_tree::hit_test_geom::refresh_node_visual_bounds_upward(inner, vid);
    }
    let commit_flags = TransitionCommitFlags::EMPTY
        .with(TransitionCommitFlags::INITIAL, is_initial)
        .with(TransitionCommitFlags::BULK, flags.is_bulk)
        .with(TransitionCommitFlags::HAS_LAYOUT_SLOT, has_layout_slot)
        .with(TransitionCommitFlags::HAS_STYLO_PAINT, has_stylo_paint)
        .with(TransitionCommitFlags::TEXT_CHANGED, text_changed);
    finish_stylo_damage_transitions(
        inner,
        FinishTransitionSpec {
            vid,
            sid,
            dmg,
            taffy_opt,
            prev_dp,
            prev_layout,
            next_layout: eff_layout,
            next_tr,
            next_fs,
            next_anims,
            flags: commit_flags,
            prev_dp_sc: snap.prev_dp_sc,
            prev_target_style: snap.prev_target_style.as_deref(),
        },
    );
}

#[derive(Clone, Copy)]
struct TransitionCommitFlags(u8);

impl TransitionCommitFlags {
    const EMPTY: Self = Self(0);
    const INITIAL: u8 = 1 << 0;
    const BULK: u8 = 1 << 1;
    const HAS_LAYOUT_SLOT: u8 = 1 << 2;
    const HAS_STYLO_PAINT: u8 = 1 << 3;
    const TEXT_CHANGED: u8 = 1 << 4;

    const fn with(self, bit: u8, on: bool) -> Self {
        Self(if on { self.0 | bit } else { self.0 })
    }

    const fn has(self, bit: u8) -> bool {
        (self.0 & bit) != 0
    }
}

struct FinishTransitionSpec<'a> {
    vid: NodeId,
    sid: CssNodeId,
    dmg: StyleDamage,
    taffy_opt: Option<krui_layout::LayoutNodeId>,
    prev_dp: (DisplayMode, PositionMode),
    prev_layout: LayoutStyle,
    next_layout: LayoutStyle,
    next_tr: krui_style::TransitionSpec,
    next_fs: f32,
    next_anims: krui_style::AnimationListRef,
    flags: TransitionCommitFlags,
    prev_dp_sc: crate::view_tree::paint_scene::incremental_state::PrevNodePaintFlags,
    prev_target_style: Option<&'a CompiledStyle>,
}

fn finish_stylo_damage_transitions(inner: &mut ViewTreeInner, spec: FinishTransitionSpec<'_>) {
    let is_initial = spec.flags.has(TransitionCommitFlags::INITIAL);
    let is_bulk = spec.flags.has(TransitionCommitFlags::BULK);
    let has_layout_slot = spec.flags.has(TransitionCommitFlags::HAS_LAYOUT_SLOT);
    let has_stylo_paint = spec.flags.has(TransitionCommitFlags::HAS_STYLO_PAINT);
    let text_changed = spec.flags.has(TransitionCommitFlags::TEXT_CHANGED);
    let snap_transition =
        is_initial || (is_bulk && is_node_offscreen_for_bulk_transition(inner, spec.vid));
    if snap_transition {
        inner.dom.remove_active_paint_transition(spec.vid);
        sync_semantic_visibility(inner, spec.vid);
        if has_stylo_paint {
            sync_node_css_animations(inner, spec.vid, spec.next_anims);
        }
    } else if let Some(prev_target) = spec.prev_target_style {
        commit_node_paint_transition_from_prev(inner, spec.vid, &prev_target.paint);
    }
    if spec.dmg == StyleDamage::Relayout {
        commit_relayout_damage(
            inner,
            spec.vid,
            RelayoutDamageInput {
                prev_dp: spec.prev_dp,
                prev_layout: spec.prev_layout,
                next_layout: spec.next_layout,
                transition_spec: spec.next_tr,
                font_size: spec.next_fs,
                taffy_opt: spec.taffy_opt,
                is_initial: snap_transition,
                has_layout_slot,
                prev_target_style: spec.prev_target_style,
            },
        );
    }
    inner.dom.sync_last_target_style(spec.vid);
    if text_changed || spec.dmg == StyleDamage::Relayout {
        sync_node_text_context(inner, spec.vid);
    }
    let pseudo_changed = sync_pseudo_elements_for_node(inner, spec.vid, spec.sid);
    if !is_bulk {
        let restyle = if is_initial {
            crate::view_tree::paint_scene::incremental_state::RestyleKind::Initial
        } else {
            crate::view_tree::paint_scene::incremental_state::RestyleKind::Incremental {
                dmg: spec.dmg,
                content_or_pseudo_changed: text_changed || pseudo_changed,
            }
        };
        crate::view_tree::paint_scene::incremental_state::finalize_stylo_node_dirty(
            inner,
            spec.vid,
            restyle,
            spec.prev_dp_sc,
        );
    }
}
