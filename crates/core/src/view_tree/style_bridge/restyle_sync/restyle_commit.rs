//! Styled-field writeback, relayout damage propagation, keyframes, and `@font-face` syncing.

use crate::view_tree::keyframes_driver::resync_all_keyframes;
use crate::view_tree::layout_modes::sync_node_layout_mode_if_changed;
use crate::view_tree::style_bridge::semantic_visibility::{
    set_effective_taffy_layout, sync_semantic_visibility,
};
use crate::view_tree::transitions_layout::{
    apply_effective_node_layout_to_taffy, commit_node_layout_transition,
};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_css_engine::StyleDamage;
use krui_style::{CompiledStyle, DisplayMode, LayoutStyle, PositionMode};
use std::rc::Rc;

pub(super) struct StyledFieldWrite {
    pub(super) prev_dp: (DisplayMode, PositionMode),
    pub(super) prev_layout: LayoutStyle,
    pub(super) taffy_opt: Option<krui_css_engine::layout::LayoutNodeId>,
    pub(super) text_changed: bool,
}

pub(super) struct RestyleWriteCtx {
    pub(super) dmg: StyleDamage,
    pub(super) has_layout_slot: bool,
    pub(super) next_compiled: Rc<CompiledStyle>,
    pub(super) meta: Option<krui_css_engine::BoxMeta>,
    pub(super) is_synthetic: bool,
}

pub(super) fn write_styled_fields(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    ctx: RestyleWriteCtx,
) -> Option<StyledFieldWrite> {
    let RestyleWriteCtx {
        dmg,
        has_layout_slot,
        next_compiled,
        meta,
        is_synthetic,
    } = ctx;
    let layout_reappliers = if has_layout_slot {
        inner.dom.sparse().layout_slot_reappliers.get(&vid).cloned()
    } else {
        None
    };
    let node = inner.node_mut(vid)?;
    let prev_dp = (node.style.layout.display, node.style.layout.position);
    let prev_l = node.style.layout;
    let t_changed = node.style.text != next_compiled.text;
    if t_changed {
        node.cached_text_layout = None;
        node.last_shaped_key = 0;
    }
    if let Some(m) = meta {
        node.set_visibility_hidden(m.visibility_hidden);
        node.set_pointer_events_none(m.pointer_events_none);
    }
    let border_override = if !(dmg == StyleDamage::Relayout && !has_layout_slot) {
        match (
            node.style.layout.border_edges,
            next_compiled.layout.border_edges,
        ) {
            (Some(prev_edges), Some(next_edges))
                if (next_edges.bottom - prev_edges.bottom).abs() > 1e-4 =>
            {
                Some(next_edges.bottom)
            }
            _ => None,
        }
    } else {
        None
    };
    let can_share_directly = !is_synthetic
        && border_override.is_none()
        && ((dmg == StyleDamage::Relayout && !has_layout_slot)
            || node.style.layout == next_compiled.layout);
    if can_share_directly {
        node.style = next_compiled;
    } else if is_synthetic {
        if *node.style != *next_compiled {
            node.style = next_compiled;
        }
    } else {
        let st = Rc::make_mut(&mut node.style);
        st.paint = next_compiled.paint;
        st.text = next_compiled.text;
        st.layout = next_compiled.layout;
        if let Some(ov) = border_override {
            st.paint.border_bottom_override = Some(ov);
        }
        if let Some(reappliers) = layout_reappliers {
            for reapply in reappliers {
                reapply(&mut st.layout);
            }
        }
    }
    node.set_style_initialized(true);
    Some(StyledFieldWrite {
        prev_dp,
        prev_layout: prev_l,
        taffy_opt: node.taffy_node,
        text_changed: t_changed,
    })
}

pub(super) struct RelayoutDamageInput<'a> {
    pub(super) prev_dp: (DisplayMode, PositionMode),
    pub(super) prev_layout: LayoutStyle,
    pub(super) next_layout: LayoutStyle,
    pub(super) transition_spec: krui_style::TransitionSpec,
    pub(super) font_size: f32,
    pub(super) taffy_opt: Option<krui_css_engine::layout::LayoutNodeId>,
    pub(super) is_initial: bool,
    pub(super) has_layout_slot: bool,
    pub(super) prev_target_style: Option<&'a CompiledStyle>,
}

pub(super) fn commit_relayout_damage(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    input: RelayoutDamageInput<'_>,
) {
    let RelayoutDamageInput {
        prev_dp,
        prev_layout,
        next_layout,
        transition_spec,
        font_size,
        taffy_opt,
        is_initial,
        has_layout_slot,
        prev_target_style,
    } = input;
    if !has_layout_slot {
        inner
            .style
            .keyframes_mut()
            .update_base_layout_if_tracked(vid, next_layout);
    }
    let next_dp = inner
        .node(vid)
        .map_or((DisplayMode::Flex, PositionMode::Relative), |n| {
            (n.style.layout.display, n.style.layout.position)
        });
    sync_node_layout_mode_if_changed(inner, vid, prev_dp, next_dp);
    sync_semantic_visibility(inner, vid);
    let transition_sampled = if !is_initial {
        commit_node_layout_transition(
            inner,
            vid,
            transition_spec,
            next_layout,
            font_size,
            prev_target_style,
        )
    } else {
        None
    };
    if let Some((sampled_layout, sampled_fs)) = transition_sampled {
        apply_effective_node_layout_to_taffy(inner, vid, sampled_layout, sampled_fs);
    } else if let Some(tn) = taffy_opt {
        if inner.style.has_tier2_keyframe_node(vid) {
            if has_layout_slot {
                if let Some(eff) = inner.node(vid).map(|n| n.style.layout) {
                    inner
                        .style
                        .keyframes_mut()
                        .update_base_layout_if_tracked(vid, eff);
                }
            }
            let _ = crate::view_tree::keyframes_driver::sync_node_tier2_layout(inner, vid);
        } else if !has_layout_slot {
            inner.layout_engine.mark_dirty(tn);
        } else if let Some(eff_layout) = inner.node(vid).map(|n| n.style.layout) {
            if eff_layout != prev_layout {
                set_effective_taffy_layout(inner, vid, tn, eff_layout);
                inner.layout_engine.mark_dirty(tn);
            }
        }
    }
}

pub(super) fn sync_keyframes_and_fonts(inner: &mut ViewTreeInner) {
    inner.style.sync_keyframe_definitions_from_stylo();
    resync_all_keyframes(inner);

    let ff_rules = inner.style.extract_font_face_rules();
    if inner.text_engine.register_font_faces(&ff_rules) {
        let ViewTreeInner {
            dom, layout_engine, ..
        } = inner;
        dom.invalidate_all_text_caches(|tn| layout_engine.mark_dirty(tn));
        inner.mark_dirty();
    }
}

#[derive(Clone, Copy)]
pub(super) enum RestyleKind {
    Initial,
    Incremental {
        dmg: krui_css_engine::StyleDamage,
        content_or_pseudo_changed: bool,
    },
}

#[derive(Clone, Copy)]
pub(super) struct PrevNodePaintFlags(u8);

impl PrevNodePaintFlags {
    pub(super) const EMPTY: Self = Self(0);
    const PARENT_IS_FG: u8 = 1 << 0;
    const CREATED_SC: u8 = 1 << 1;
    const HAD_GROUP_OPACITY: u8 = 1 << 2;

    #[inline]
    pub(super) const fn with_parent_fg(self, on: bool) -> Self {
        Self(if on {
            self.0 | Self::PARENT_IS_FG
        } else {
            self.0
        })
    }

    #[inline]
    pub(super) const fn with_created_sc(self, on: bool) -> Self {
        Self(if on {
            self.0 | Self::CREATED_SC
        } else {
            self.0
        })
    }

    #[inline]
    pub(super) const fn with_group_opacity(self, on: bool) -> Self {
        Self(if on {
            self.0 | Self::HAD_GROUP_OPACITY
        } else {
            self.0
        })
    }

    #[inline]
    const fn parent_is_fg(self) -> bool {
        (self.0 & Self::PARENT_IS_FG) != 0
    }

    #[inline]
    const fn created_sc(self) -> bool {
        (self.0 & Self::CREATED_SC) != 0
    }

    #[inline]
    const fn had_group_opacity(self) -> bool {
        (self.0 & Self::HAD_GROUP_OPACITY) != 0
    }
}

pub(super) fn finalize_stylo_node_dirty(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    restyle: RestyleKind,
    prev_state: PrevNodePaintFlags,
) {
    let next_sc = crate::view_tree::style_bridge::stacking_env::node_creates_sc(
        inner,
        vid,
        prev_state.parent_is_fg(),
    )
    .unwrap_or(false);
    let next_group_op = inner
        .node(vid)
        .is_some_and(|n| n.style.paint.opacity < 0.999);
    let paint_only_eligible = matches!(
        restyle,
        RestyleKind::Incremental {
            dmg: krui_css_engine::StyleDamage::Repaint,
            content_or_pseudo_changed: false,
        }
    );
    if paint_only_eligible
        && prev_state.created_sc() == next_sc
        && prev_state.had_group_opacity() == next_group_op
        && !inner.style.has_keyframe_node(vid)
    {
        inner.mark_node_paint_only_dirty(vid);
    } else {
        inner.mark_node_structure_dirty(vid);
    }
}

pub(super) fn paint_needs_unbounded_upward(paint: &krui_style::PaintStyle) -> bool {
    paint.has_non_identity_transform()
        || paint.standalone_transform.perspective_px.is_some()
        || paint.standalone_transform.preserve_3d
}
