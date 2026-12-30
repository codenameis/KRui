//! Leaf Stacking Context environment types and pure node predicates shared across `paint_scene`.

use super::semantic_visibility::{
    is_modal_dialog_open, is_node_semantically_hidden, is_popover_open, node_has_attr,
};
use crate::view_tree::clip_shape::{ClipState, LocalClipLayer};
use crate::view_tree::node::ElementNode;
use crate::view_tree::pointer_vars::is_pseudo_node;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color, DisplayMode, Mat4, PaintStyle, PositionMode};

#[derive(Clone, Copy)]
pub(crate) struct HoistedClipWrap {
    pub(crate) bounds: LayoutRect,
    pub(crate) outer_clip: ClipState,
    pub(crate) local_clip: LocalClipLayer,
    pub(crate) owner_layer: Option<krui_scene::LayerId>,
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
    /// Hit-test-only ancestor affine excluding scroll translations (unused in paint passes).
    pub(crate) hit_non_scroll_affine: Affine2,
    /// Hit-test-only ancestor 3D matrix excluding scroll translations (unused in paint passes).
    pub(crate) hit_non_scroll_parent_3d: Option<Mat4>,
    pub(crate) opacity: f32,
    pub(crate) inherited_color: Option<Color>,
    pub(crate) parent_is_flex_or_grid: bool,
    pub(crate) scene_flags: SceneFastFlags,
    pub(crate) parent_3d: Option<Mat4>,
    pub(crate) in_layer_or_perspective: bool,
    pub(crate) compositor_layer: Option<krui_scene::LayerId>,
    pub(crate) non_scroll_compositor_layer: Option<krui_scene::LayerId>,
}

impl StackEnv {
    pub(crate) fn top_layer(scroll: (f32, f32), affine: Affine2) -> Self {
        Self {
            scroll,
            clip: ClipState::NONE,
            hoisted_clip: HoistedClipStack::EMPTY,
            affine,
            hit_non_scroll_affine: affine,
            hit_non_scroll_parent_3d: None,
            opacity: 1.0,
            inherited_color: None,
            parent_is_flex_or_grid: false,
            scene_flags: SceneFastFlags::ALL,
            parent_3d: None,
            in_layer_or_perspective: false,
            compositor_layer: None,
            non_scroll_compositor_layer: None,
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
        || (eff_paint.backdrop_blur_px.is_finite() && eff_paint.backdrop_blur_px > 0.0)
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

pub(crate) struct TopLayerEntry {
    pub(crate) node_id: NodeId,
    pub(crate) scroll: (f32, f32),
    pub(crate) affine: Affine2,
    pub(crate) is_dialog: bool,
}

pub(crate) fn collect_top_layer_entries(inner: &ViewTreeInner) -> Vec<TopLayerEntry> {
    let has_dialog = inner.dirty.has_live_dialogs();
    if inner.dom.open_popovers().is_empty() && !has_dialog {
        return Vec::new();
    }
    let mut out = Vec::new();
    if has_dialog {
        for &root_id in inner.dom.roots() {
            scan_dialogs_dom_order(inner, root_id, &mut out);
        }
    }
    for &pid in inner.dom.open_popovers() {
        if is_top_layer_node(inner, pid) {
            let (scroll, affine) = compute_top_layer_env(inner, pid);
            out.push(TopLayerEntry {
                node_id: pid,
                scroll,
                affine,
                is_dialog: false,
            });
        }
    }
    out
}

fn scan_dialogs_dom_order(inner: &ViewTreeInner, id: NodeId, out: &mut Vec<TopLayerEntry>) {
    let Some(n) = inner.node(id).filter(|n| n.alive()) else {
        return;
    };
    if !n.is_anchor()
        && (n.style.layout.display == DisplayMode::None || is_node_semantically_hidden(inner, id))
    {
        return;
    }
    if !n.is_anchor() && !is_pseudo_node(inner, id) && is_modal_dialog_open(inner, id) {
        let (scroll, affine) = compute_top_layer_env(inner, id);
        out.push(TopLayerEntry {
            node_id: id,
            scroll,
            affine,
            is_dialog: true,
        });
    }
    for &cid in &n.children {
        scan_dialogs_dom_order(inner, cid, out);
    }
}

pub(crate) fn compute_top_layer_env(
    inner: &ViewTreeInner,
    node_id: NodeId,
) -> ((f32, f32), Affine2) {
    let mut chain = Vec::new();
    let mut cur = inner.node(node_id).and_then(|n| n.parent);
    while let Some(pid) = cur {
        chain.push(pid);
        cur = inner.node(pid).and_then(|n| n.parent);
    }
    chain.reverse();
    let (mut scroll, mut affine) = ((0.0_f32, 0.0_f32), Affine2::IDENTITY);
    for cid in chain {
        let Some(n) = inner.node(cid) else { break };
        if n.is_anchor() || n.style.layout.display == DisplayMode::Contents {
            continue;
        }
        if n.style.layout.position == PositionMode::Fixed {
            scroll = (0.0, 0.0);
        }
        let rect = LayoutRect {
            x: n.world_rect.x - scroll.0,
            y: n.world_rect.y - scroll.1,
            width: n.world_rect.width,
            height: n.world_rect.height,
        };
        let eff = inner.active_transition_paint(cid, n.style.paint);
        affine = affine * eff.effective_affine_for_rect(rect.x, rect.y, rect.width, rect.height);
        if node_is_scroll_and_clip(&n.style.layout).0 {
            let (sx, sy) = inner.effective_scroll_offset(cid);
            scroll.0 += sx;
            scroll.1 += sy;
        }
    }
    (scroll, affine)
}
