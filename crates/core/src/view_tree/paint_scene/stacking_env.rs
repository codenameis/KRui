//! Leaf Stacking Context environment types and pure node predicates shared across `paint_scene`.

use crate::view_tree::clip_shape::{ClipState, LocalClipLayer};
use crate::view_tree::node::ElementNode;
use crate::view_tree::pointer_vars::is_pseudo_node;
use crate::view_tree::semantics::{
    is_modal_dialog_open, is_node_semantically_hidden, is_popover_open, node_has_attr,
};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, DisplayMode, Mat4, PaintStyle, PositionMode};

#[derive(Clone, Copy)]
pub(crate) struct HoistedClipWrap {
    pub(crate) bounds: LayoutRect,
    pub(crate) outer_clip: ClipState,
    pub(crate) local_clip: LocalClipLayer,
}

#[derive(Clone, Copy)]
pub(crate) struct HoistedClipStack {
    items: [Option<HoistedClipWrap>; 4],
    len: u8,
}

impl HoistedClipStack {
    pub(crate) const EMPTY: Self = Self {
        items: [None; 4],
        len: 0,
    };

    #[inline]
    pub(crate) const fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub(crate) const fn len(&self) -> usize {
        self.len as usize
    }

    #[inline]
    pub(crate) fn push(&mut self, wrap: HoistedClipWrap) {
        let idx = self.len as usize;
        if idx < self.items.len() {
            self.items[idx] = Some(wrap);
            self.len += 1;
        }
    }

    #[inline]
    pub(crate) fn with_pushed(mut self, wrap: HoistedClipWrap) -> Self {
        self.push(wrap);
        self
    }

    #[inline]
    pub(crate) fn iter_outer_to_inner(&self) -> impl Iterator<Item = HoistedClipWrap> + '_ {
        self.items[..self.len as usize].iter().copied().flatten()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SceneFastFlags {
    pub(crate) any_top_layer: bool,
    pub(crate) any_neg_z: bool,
}

impl SceneFastFlags {
    pub(crate) const ALL: Self = Self {
        any_top_layer: true,
        any_neg_z: true,
    };
}

#[derive(Clone, Copy)]
pub(crate) struct StackEnv {
    pub(crate) scroll: (f32, f32),
    pub(crate) clip: ClipState,
    pub(crate) hoisted_clip: HoistedClipStack,
    pub(crate) affine: Affine2,
    pub(crate) opacity: f32,
    pub(crate) inherited_color: Option<Color>,
    pub(crate) parent_is_flex_or_grid: bool,
    pub(crate) scene_flags: SceneFastFlags,
    pub(crate) parent_3d: Option<Mat4>,
    pub(crate) in_layer_or_perspective: bool,
}

impl StackEnv {
    pub(crate) fn top_layer(scroll: (f32, f32), affine: Affine2) -> Self {
        Self {
            scroll,
            clip: ClipState::NONE,
            hoisted_clip: HoistedClipStack::EMPTY,
            affine,
            opacity: 1.0,
            inherited_color: None,
            parent_is_flex_or_grid: false,
            scene_flags: SceneFastFlags::ALL,
            parent_3d: None,
            in_layer_or_perspective: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StackingNodeRole {
    RootOrTopLayer,
    FlexOrGridChild,
    NormalChild,
}

impl StackingNodeRole {
    pub(crate) const fn for_child(parent_is_flex_or_grid: bool) -> Self {
        if parent_is_flex_or_grid {
            Self::FlexOrGridChild
        } else {
            Self::NormalChild
        }
    }
}

pub(crate) fn creates_stacking_context(
    n: &ElementNode,
    eff_paint: &PaintStyle,
    role: StackingNodeRole,
) -> bool {
    let l = &n.style.layout;
    role == StackingNodeRole::RootOrTopLayer
        || matches!(l.position, PositionMode::Fixed | PositionMode::Sticky)
        || (l.position != PositionMode::Static && l.has_z_index)
        || (role == StackingNodeRole::FlexOrGridChild && l.has_z_index)
        || eff_paint.opacity < 0.999
        || eff_paint.has_non_identity_transform()
        || eff_paint.standalone_transform.perspective_px.is_some()
        || eff_paint.standalone_transform.preserve_3d
        || eff_paint.clip_path.is_some()
        || eff_paint.backdrop_blur_px > 0.0
        || !eff_paint.filter.is_identity()
}

pub(crate) fn is_flex_or_grid(d: DisplayMode) -> bool {
    matches!(
        d,
        DisplayMode::Flex | DisplayMode::InlineFlex | DisplayMode::Grid | DisplayMode::InlineGrid
    )
}

pub(crate) fn node_is_scroll_and_clip(layout: &krui_style::LayoutStyle) -> (bool, bool) {
    (layout.is_scroll_container(), layout.clips_overflow())
}

fn has_hidden_ancestor(inner: &ViewTreeInner, mut cur: Option<NodeId>) -> bool {
    while let Some(aid) = cur {
        let Some(anc) = inner.node(aid) else {
            return true;
        };
        if !anc.alive() {
            return true;
        }
        if !anc.is_anchor()
            && (anc.style.layout.display == DisplayMode::None
                || is_node_semantically_hidden(inner, aid))
        {
            return true;
        }
        cur = anc.parent;
    }
    false
}

/// Returns `true` when `node_id` is an active Top-Layer `<dialog open>` or open `[popover]`.
pub(crate) fn is_top_layer_node(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    let Some(n) = inner.node(node_id) else {
        return false;
    };
    if !n.alive()
        || n.is_anchor()
        || is_pseudo_node(inner, node_id)
        || n.style.layout.display == DisplayMode::None
        || is_node_semantically_hidden(inner, node_id)
    {
        return false;
    }
    let is_open_dlg = is_modal_dialog_open(inner, node_id);
    let is_open_pop = node_has_attr(inner, node_id, "popover") && is_popover_open(inner, node_id);
    (is_open_dlg || is_open_pop) && !has_hidden_ancestor(inner, n.parent)
}
