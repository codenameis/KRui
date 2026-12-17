//! Reverse W3C Stacking Context and Top-Layer hit-testing paired with `stacking.rs`.

mod geom;
use geom::{
    active_visible_hit_node, compute_sc_in_child_clip, node_culled_by_visual_bounds,
    resolve_sc_scroll_and_clip, ScHitSelfBehavior,
};

use super::{
    creates_stacking_context, is_flex_or_grid, is_top_layer_node,
    toplayer::collect_top_layer_entries, SceneFastFlags, StackEnv, StackingNodeRole,
};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::hit_test::{
    compute_node_hit_geometry, node_matches_role, resolve_self_or_occluded_hit,
    subtree_scroll_and_clip, HitFilter, HitResolveContext, HitTransformState, NodePaintGeom,
    PointerHit,
};
use crate::view_tree::paint_scene::{paint_3d, paint_3d_hit};
use crate::view_tree::pointer_vars::is_pseudo_node;
use crate::view_tree::semantics::is_node_semantically_hidden;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_layout::LayoutRect;
use krui_style::{Affine2, DisplayMode, PaintStyle, PositionMode};

struct HitScEntry {
    node_id: NodeId,
    z_index: i32,
    env: StackEnv,
}

enum HitStep5 {
    Sc(HitScEntry),
    PositionedNonSc(NodeId, StackEnv),
}

#[derive(Default)]
struct HitScParts {
    neg: Vec<HitScEntry>,
    zero_pos: Vec<HitStep5>,
    pos: Vec<HitScEntry>,
}

/// Finds the topmost matching node at `(x, y)` in exact reverse W3C CSS stacking + Top-Layer order.
pub(crate) fn hit_test_stacked_scene(
    inner: &ViewTreeInner,
    x: f32,
    y: f32,
    filter: HitFilter,
) -> Option<NodeId> {
    if let Some(top_res) = hit_test_top_layer(inner, (x, y), filter) {
        return top_res;
    }
    let root_env = StackEnv::top_layer((0.0, 0.0), Affine2::IDENTITY);
    for &root_id in inner.dom.roots().iter().rev() {
        if is_top_layer_node(inner, root_id) {
            continue;
        }
        match hit_test_stacking_context(inner, root_id, root_env, false, (x, y), filter) {
            Some(PointerHit::Matched(hit)) => return Some(hit),
            Some(PointerHit::Occluded(occ)) => {
                return paint_3d_hit::resolve_occluded_ancestor(inner, occ, filter)
            }
            None => {}
        }
    }
    None
}

fn hit_test_top_layer(
    inner: &ViewTreeInner,
    pt: (f32, f32),
    filter: HitFilter,
) -> Option<Option<NodeId>> {
    let entries = collect_top_layer_entries(inner);
    for entry in entries.iter().rev() {
        let env = StackEnv::top_layer(entry.scroll, entry.affine);
        match hit_test_stacking_context(inner, entry.node_id, env, true, pt, filter) {
            Some(PointerHit::Matched(hit)) => return Some(Some(hit)),
            Some(PointerHit::Occluded(occ)) => {
                return Some(paint_3d_hit::resolve_occluded_ancestor(inner, occ, filter));
            }
            None if entry.is_dialog && filter != HitFilter::AnyVisible => return Some(None),
            None => {}
        }
    }
    None
}

struct ScHitPrepared {
    self_behavior: ScHitSelfBehavior,
    in_child_clip: bool,
    eff_transform: Affine2,
    world_rect: LayoutRect,
    eff_paint: PaintStyle,
    eff_clip: ClipState,
    self_scroll: (f32, f32),
    next_clip: ClipState,
    eff_opacity: f32,
    parent_is_flex_or_grid: bool,
    hit_3d: paint_3d_hit::ScHit3d,
}

fn subtree_culled_by_point(
    inner: &ViewTreeInner,
    node_id: NodeId,
    env: &StackEnv,
    pt: (f32, f32),
) -> bool {
    !(env.scene_flags.any_top_layer && is_top_layer_node(inner, node_id))
        && node_culled_by_visual_bounds(
            inner,
            node_id,
            env.scroll,
            env.affine,
            env.parent_3d.is_some(),
            pt,
        )
}

fn prepare_sc_hit_node(
    inner: &ViewTreeInner,
    node_id: NodeId,
    env: StackEnv,
    is_top_layer: bool,
    pt: (f32, f32),
) -> Option<ScHitPrepared> {
    if !is_top_layer && is_top_layer_node(inner, node_id) {
        return None;
    }
    let n = active_visible_hit_node(inner, node_id)?;
    let (eff_scroll, eff_clip) =
        resolve_sc_scroll_and_clip(n.style.layout.position, is_top_layer, env.scroll, env.clip);
    let (eff_opacity, eff_transform, world_rect, eff_paint, is_shielding) =
        compute_node_hit_geometry(
            inner,
            n,
            node_id,
            HitTransformState {
                scroll_offset: eff_scroll,
                clip_bounds: eff_clip.rect,
                parent_affine: env.affine,
                parent_opacity: env.opacity,
            },
        )?;
    let hit_3d = paint_3d_hit::eval_sc_hit_3d(env, &eff_paint, world_rect, eff_transform);
    if hit_3d.is_culled_all() {
        return None;
    }
    let geom = NodePaintGeom {
        world_rect,
        eff_paint: &eff_paint,
        eff_transform,
        clip_state: eff_clip,
    };
    let (is_scroll, self_scroll, next_clip) = subtree_scroll_and_clip(inner, n, node_id, geom);
    let in_child_clip = hit_3d.is_projected() || compute_sc_in_child_clip(pt, n, geom, is_scroll);
    Some(ScHitPrepared {
        self_behavior: ScHitSelfBehavior {
            is_scroll,
            is_shielding,
        },
        in_child_clip,
        eff_transform,
        world_rect,
        eff_paint,
        eff_clip,
        self_scroll,
        next_clip,
        eff_opacity,
        parent_is_flex_or_grid: is_flex_or_grid(n.style.layout.display),
        hit_3d,
    })
}

fn hit_test_stacking_context(
    inner: &ViewTreeInner,
    node_id: NodeId,
    env: StackEnv,
    is_top_layer: bool,
    pt: (f32, f32),
    filter: HitFilter,
) -> Option<PointerHit> {
    if !is_top_layer && subtree_culled_by_point(inner, node_id, &env, pt) {
        return None;
    }
    let prep = prepare_sc_hit_node(inner, node_id, env, is_top_layer, pt)?;
    let n = inner.node(node_id)?;
    let child_base_scroll = (
        n.world_rect.x - prep.world_rect.x,
        n.world_rect.y - prep.world_rect.y,
    );
    let child_env = StackEnv {
        scroll: (
            child_base_scroll.0 + prep.self_scroll.0,
            child_base_scroll.1 + prep.self_scroll.1,
        ),
        clip: if prep.hit_3d.is_projected() && !prep.hit_3d.preserve_3d {
            ClipState::NONE
        } else {
            prep.next_clip
        },
        affine: if prep.hit_3d.is_projected() {
            Affine2::IDENTITY
        } else {
            prep.eff_transform
        },
        opacity: prep.eff_opacity,
        inherited_color: None,
        parent_is_flex_or_grid: prep.parent_is_flex_or_grid,
        parent_3d: prep.hit_3d.child_3d,
        ..env
    };
    if prep.hit_3d.preserve_3d {
        for cid in paint_3d::sorted_preserve_3d_children(inner, node_id, child_env)
            .into_iter()
            .rev()
        {
            if let Some(h) = hit_test_stacking_context(inner, cid, child_env, false, pt, filter) {
                return Some(h);
            }
        }
        let inside_self = !prep.hit_3d.is_self_culled()
            && paint_3d_hit::point_inside_box_with_3d(
                pt,
                prep.eff_clip,
                prep.eff_transform,
                prep.hit_3d.inv_homography(),
                prep.world_rect,
                &prep.eff_paint,
            );
        if inside_self && node_matches_role(inner, n, node_id, filter, prep.self_behavior.is_scroll)
        {
            return Some(PointerHit::Matched(node_id));
        }
        return (inside_self && prep.self_behavior.is_shielding)
            .then_some(PointerHit::Occluded(node_id));
    }
    let cv_skipped =
        crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, node_id);
    let mut parts = HitScParts::default();
    if prep.in_child_clip && !cv_skipped {
        collect_hit_sc_parts(inner, &n.children, child_env, pt, &mut parts);
    }
    resolve_sc_reverse_hit(
        inner,
        node_id,
        if cv_skipped { &[] } else { &n.children },
        &prep,
        child_env,
        &mut parts,
        pt,
        filter,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn resolve_sc_reverse_hit(
    inner: &ViewTreeInner,
    node_id: NodeId,
    children: &[NodeId],
    prep: &ScHitPrepared,
    mut child_env: StackEnv,
    parts: &mut HitScParts,
    pt: (f32, f32),
    filter: HitFilter,
) -> Option<PointerHit> {
    let n = inner.node(node_id)?;
    parts.pos.sort_by_key(|e| e.z_index);
    for entry in parts.pos.iter().rev() {
        if let Some(h) =
            hit_test_stacking_context(inner, entry.node_id, entry.env, false, pt, filter)
        {
            return Some(h);
        }
    }
    for item in parts.zero_pos.iter().rev() {
        let hit = match item {
            HitStep5::Sc(e) => {
                hit_test_stacking_context(inner, e.node_id, e.env, false, pt, filter)
            }
            HitStep5::PositionedNonSc(nid, env) => {
                hit_test_non_sc_inflow_node(inner, *nid, *env, pt, filter)
            }
        };
        if hit.is_some() {
            return hit;
        }
    }
    (child_env.hoisted_clip, child_env.scene_flags) = (None, SceneFastFlags::ALL);
    let mut inflow_occ = None;
    if prep.in_child_clip {
        for &cid in children.iter().rev() {
            match hit_test_non_sc_inflow_child(inner, cid, child_env, pt, filter) {
                Some(PointerHit::Matched(m)) => return Some(PointerHit::Matched(m)),
                Some(PointerHit::Occluded(o)) if inflow_occ.is_none() => inflow_occ = Some(o),
                _ => {}
            }
        }
    }
    let inside_self = !prep.hit_3d.is_self_culled()
        && paint_3d_hit::point_inside_box_with_3d(
            pt,
            prep.eff_clip,
            prep.eff_transform,
            prep.hit_3d.inv_homography(),
            prep.world_rect,
            &prep.eff_paint,
        );
    if inside_self && node_matches_role(inner, n, node_id, filter, prep.self_behavior.is_scroll) {
        return Some(PointerHit::Matched(node_id));
    }
    if let Some(occ) = inflow_occ {
        return Some(PointerHit::Occluded(occ));
    }
    parts.neg.sort_by_key(|e| e.z_index);
    for entry in parts.neg.iter().rev() {
        if let Some(h) =
            hit_test_stacking_context(inner, entry.node_id, entry.env, false, pt, filter)
        {
            return Some(h);
        }
    }
    (inside_self && prep.self_behavior.is_shielding).then_some(PointerHit::Occluded(node_id))
}

fn collect_hit_sc_parts(
    inner: &ViewTreeInner,
    children: &[NodeId],
    env: StackEnv,
    pt: (f32, f32),
    parts: &mut HitScParts,
) {
    for &cid in children {
        collect_hit_sc_child(inner, cid, env, pt, parts);
    }
}

fn push_hit_sc_entry(
    n: &crate::view_tree::node::ElementNode,
    cid: NodeId,
    env: StackEnv,
    parts: &mut HitScParts,
) {
    let entry = HitScEntry {
        node_id: cid,
        z_index: n.style.layout.z_index,
        env,
    };
    if n.style.layout.has_z_index && entry.z_index < 0 {
        parts.neg.push(entry);
    } else if n.style.layout.has_z_index && entry.z_index > 0 {
        parts.pos.push(entry);
    } else {
        parts.zero_pos.push(HitStep5::Sc(entry));
    }
}

fn collect_hit_sc_child(
    inner: &ViewTreeInner,
    cid: NodeId,
    env: StackEnv,
    pt: (f32, f32),
    parts: &mut HitScParts,
) {
    if is_top_layer_node(inner, cid) || is_node_semantically_hidden(inner, cid) {
        return;
    }
    if subtree_culled_by_point(inner, cid, &env, pt) {
        return;
    }
    let Some(n) = inner.node(cid) else { return };
    if !n.alive() || is_pseudo_node(inner, cid) {
        return;
    }
    if n.is_anchor() || n.style.layout.display == DisplayMode::Contents {
        collect_hit_sc_parts(inner, &n.children, env, pt, parts);
        return;
    }
    if n.style.layout.display == DisplayMode::None {
        return;
    }
    let (eff_scroll, eff_clip) = if n.style.layout.position == PositionMode::Fixed {
        ((0.0, 0.0), ClipState::NONE)
    } else {
        (env.scroll, env.clip)
    };
    let Some((eff_op, eff_tf, w_rect, eff_paint, _)) = compute_node_hit_geometry(
        inner,
        n,
        cid,
        HitTransformState {
            scroll_offset: eff_scroll,
            clip_bounds: eff_clip.rect,
            parent_affine: env.affine,
            parent_opacity: env.opacity,
        },
    ) else {
        return;
    };
    if creates_stacking_context(
        n,
        &eff_paint,
        StackingNodeRole::for_child(env.parent_is_flex_or_grid),
    ) {
        push_hit_sc_entry(n, cid, env, parts);
        return;
    }
    if n.style.layout.position != PositionMode::Static {
        parts.zero_pos.push(HitStep5::PositionedNonSc(cid, env));
    }
    let (is_scroll, self_scroll, next_clip) = subtree_scroll_and_clip(
        inner,
        n,
        cid,
        NodePaintGeom {
            world_rect: w_rect,
            eff_paint: &eff_paint,
            eff_transform: eff_tf,
            clip_state: eff_clip,
        },
    );
    let next_env = StackEnv {
        scroll: if is_scroll {
            (eff_scroll.0 + self_scroll.0, eff_scroll.1 + self_scroll.1)
        } else {
            eff_scroll
        },
        clip: next_clip,
        affine: eff_tf,
        opacity: eff_op,
        inherited_color: None,
        parent_is_flex_or_grid: is_flex_or_grid(n.style.layout.display),
        ..env
    };
    collect_hit_sc_parts(inner, &n.children, next_env, pt, parts);
}

fn hit_test_non_sc_inflow_child(
    inner: &ViewTreeInner,
    nid: NodeId,
    env: StackEnv,
    pt: (f32, f32),
    filter: HitFilter,
) -> Option<PointerHit> {
    if is_top_layer_node(inner, nid)
        || is_node_semantically_hidden(inner, nid)
        || subtree_culled_by_point(inner, nid, &env, pt)
    {
        return None;
    }
    let n = inner.node(nid)?;
    if !n.alive()
        || n.is_anchor()
        || n.style.layout.display == DisplayMode::None
        || is_pseudo_node(inner, nid)
    {
        return None;
    }
    if n.style.layout.display == DisplayMode::Contents {
        return hit_test_non_sc_list_rev(inner, &n.children, env, pt, filter);
    }
    if n.style.layout.position != PositionMode::Static {
        return None;
    }
    let eff_paint = inner.active_transition_paint(nid, n.style.paint);
    if creates_stacking_context(
        n,
        &eff_paint,
        StackingNodeRole::for_child(env.parent_is_flex_or_grid),
    ) {
        return None;
    }
    hit_test_non_sc_inflow_node(inner, nid, env, pt, filter)
}

fn hit_test_non_sc_list_rev(
    inner: &ViewTreeInner,
    kids: &[NodeId],
    env: StackEnv,
    pt: (f32, f32),
    filter: HitFilter,
) -> Option<PointerHit> {
    let mut occ = None;
    for &cid in kids.iter().rev() {
        match hit_test_non_sc_inflow_child(inner, cid, env, pt, filter) {
            Some(PointerHit::Matched(m)) => return Some(PointerHit::Matched(m)),
            Some(PointerHit::Occluded(o)) if occ.is_none() => occ = Some(o),
            _ => {}
        }
    }
    occ.map(PointerHit::Occluded)
}

fn hit_test_non_sc_inflow_node(
    inner: &ViewTreeInner,
    nid: NodeId,
    env: StackEnv,
    pt: (f32, f32),
    filter: HitFilter,
) -> Option<PointerHit> {
    if subtree_culled_by_point(inner, nid, &env, pt) {
        return None;
    }
    let n = inner.node(nid)?;
    let (eff_op, eff_tf, w_rect, eff_paint, is_shielding) = compute_node_hit_geometry(
        inner,
        n,
        nid,
        HitTransformState {
            scroll_offset: env.scroll,
            clip_bounds: env.clip.rect,
            parent_affine: env.affine,
            parent_opacity: env.opacity,
        },
    )?;
    let (is_scroll, self_scroll, next_clip) = subtree_scroll_and_clip(
        inner,
        n,
        nid,
        NodePaintGeom {
            world_rect: w_rect,
            eff_paint: &eff_paint,
            eff_transform: eff_tf,
            clip_state: env.clip,
        },
    );
    let in_child_clip = compute_sc_in_child_clip(
        pt,
        n,
        NodePaintGeom {
            world_rect: w_rect,
            eff_paint: &eff_paint,
            eff_transform: eff_tf,
            clip_state: env.clip,
        },
        is_scroll,
    );
    let cv_skipped =
        crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, nid);
    let child_occ = if in_child_clip && !cv_skipped {
        let next_env = StackEnv {
            scroll: (env.scroll.0 + self_scroll.0, env.scroll.1 + self_scroll.1),
            clip: next_clip,
            affine: eff_tf,
            opacity: eff_op,
            inherited_color: None,
            parent_is_flex_or_grid: is_flex_or_grid(n.style.layout.display),
            ..env
        };
        match hit_test_non_sc_list_rev(inner, &n.children, next_env, pt, filter) {
            Some(PointerHit::Matched(m)) => return Some(PointerHit::Matched(m)),
            Some(PointerHit::Occluded(o)) => Some(o),
            None => None,
        }
    } else {
        None
    };
    resolve_self_or_occluded_hit(
        inner,
        n,
        nid,
        HitResolveContext {
            point: pt,
            filter,
            is_scroll,
            is_shielding,
            child_occluded: child_occ,
        },
        NodePaintGeom {
            world_rect: w_rect,
            eff_paint: &eff_paint,
            eff_transform: eff_tf,
            clip_state: env.clip,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::PaintScene;
    use crate::view_tree::ViewTree;
    use krui_style::{BoxShadow, Color, CompiledStyle, Dimension};

    fn abs_card_style(x: f32, y: f32, pos: PositionMode) -> CompiledStyle {
        let mut s = CompiledStyle::default();
        s.layout.position = pos;
        s.layout.width = Dimension::Px(80.0);
        s.layout.height = Dimension::Px(40.0);
        s.layout.inset.left = krui_style::Dimension::Px(x);
        s.layout.inset.top = krui_style::Dimension::Px(y);
        s.paint.background_color = Color::WHITE;
        s.paint.box_shadow = Some(BoxShadow {
            offset_x: 0.0,
            offset_y: 4.0,
            blur_radius: 12.0,
            spread_radius: 0.0,
            color: Color::BLACK,
            inset: false,
        });
        s
    }

    #[test]
    fn hit_test_culls_offscreen_shadow_subtrees_but_preserves_fixed_descendants() {
        let mut tree = ViewTree::new();
        let mut root_s = CompiledStyle::default();
        root_s.layout.width = Dimension::Px(300.0);
        root_s.layout.height = Dimension::Px(300.0);
        let root =
            tree.create_compiled_node(None, "div", None, None, root_s, false, false, false, false);
        let off_plain = tree.create_compiled_node(
            Some(root),
            "button",
            None,
            None,
            abs_card_style(2000.0, 2000.0, PositionMode::Absolute),
            true,
            false,
            false,
            false,
        );
        let off_with_fixed = tree.create_compiled_node(
            Some(root),
            "button",
            None,
            None,
            abs_card_style(2200.0, 2200.0, PositionMode::Absolute),
            true,
            false,
            false,
            false,
        );
        let fixed = tree.create_compiled_node(
            Some(off_with_fixed),
            "button",
            None,
            None,
            abs_card_style(10.0, 10.0, PositionMode::Fixed),
            true,
            false,
            false,
            false,
        );
        let mut scene = PaintScene::new(300, 300, Color::TRANSPARENT);
        let _ = tree.build_paint_scene_with_damage_into(300, 300, &mut scene);
        let inner = tree.inner.borrow();
        let root_env = StackEnv::top_layer((0.0, 0.0), Affine2::IDENTITY);
        assert!(!inner
            .node(off_plain)
            .expect("off_plain")
            .has_unbounded_visual());
        assert!(subtree_culled_by_point(
            &inner,
            off_plain,
            &root_env,
            (20.0, 20.0)
        ));
        assert!(!subtree_culled_by_point(
            &inner,
            off_with_fixed,
            &root_env,
            (20.0, 20.0)
        ));
        assert_eq!(
            hit_test_stacked_scene(&inner, 20.0, 20.0, HitFilter::Interactive),
            Some(fixed)
        );
    }
}
