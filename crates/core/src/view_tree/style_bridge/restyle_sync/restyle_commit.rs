//! Styled-field writeback, relayout damage propagation, keyframes, and `@font-face` syncing.

use crate::view_tree::keyframes_driver::resync_all_keyframes;
use crate::view_tree::layout_modes::sync_node_layout_mode_if_changed;
use crate::view_tree::semantics::sync_semantic_visibility;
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
    pub(super) taffy_opt: Option<krui_layout::LayoutNodeId>,
    pub(super) text_changed: bool,
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "Internal hot restyle writer splits independent slot and synthetic booleans"
)]
pub(super) fn write_styled_fields(
    inner: &mut ViewTreeInner,
    vid: NodeId,
    dmg: StyleDamage,
    has_layout_slot: bool,
    next_compiled: Rc<CompiledStyle>,
    meta: Option<krui_css_engine::BoxMeta>,
    is_synthetic: bool,
) -> Option<StyledFieldWrite> {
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
        if let Some(ov) = border_override {
            st.paint.border_bottom_override = Some(ov);
        }
        st.layout.z_index = next_compiled.layout.z_index;
        st.layout.has_z_index = next_compiled.layout.has_z_index;
        st.layout.scrollbar_width = next_compiled.layout.scrollbar_width;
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
    pub(super) next_layout: LayoutStyle,
    pub(super) transition_spec: krui_style::TransitionSpec,
    pub(super) font_size: f32,
    pub(super) taffy_opt: Option<krui_layout::LayoutNodeId>,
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
        if !has_layout_slot && !inner.style.has_keyframe_node(vid) {
            inner.layout_engine.mark_dirty(tn);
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
