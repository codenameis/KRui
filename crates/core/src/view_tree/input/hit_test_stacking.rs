//! Reverse W3C Stacking Context and Top-Layer hit-testing paired with `stacking.rs`.

mod geom;
mod walk;
use geom::{
    ScHitSelfBehavior, active_visible_hit_node, compute_sc_in_child_clip,
    node_culled_by_visual_bounds, resolve_sc_scroll_and_clip,
};
use walk::{collect_hit_sc_parts, hit_test_non_sc_inflow_child, hit_test_non_sc_inflow_node};

use super::hit_test_3d;
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::hit_test::{
    HitFilter, HitTransformState, NodePaintGeom, PointerHit, compute_node_hit_geometry,
    node_matches_role, subtree_scroll_and_clip,
};
use crate::view_tree::style_bridge::perspective_geom::sorted_preserve_3d_children;
use crate::view_tree::style_bridge::stacking_env::{
    HoistedClipStack, SceneFastFlags, StackEnv, collect_top_layer_entries, is_flex_or_grid,
    is_top_layer_node,
};
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_style::LayoutRect;
use krui_style::{Affine2, PaintStyle};

pub(super) struct HitScEntry {
    pub(super) node_id: NodeId,
    pub(super) z_index: i32,
    pub(super) env: StackEnv,
}

pub(super) enum HitStep5 {
    Sc(HitScEntry),
    PositionedNonSc(NodeId, StackEnv),
}

#[derive(Default)]
pub(super) struct HitScParts {
    pub(super) neg: Vec<HitScEntry>,
    pub(super) zero_pos: Vec<HitStep5>,
    pub(super) pos: Vec<HitScEntry>,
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
                return hit_test_3d::resolve_occluded_ancestor(inner, occ, filter);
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
                return Some(hit_test_3d::resolve_occluded_ancestor(inner, occ, filter));
            }
            None if entry.is_dialog => return Some(None),
            None => {}
        }
    }
    None
}

struct ScHitPrepared {
    self_behavior: ScHitSelfBehavior,
    in_child_clip: bool,
    child_pt: Option<(f32, f32)>,
    eff_transform: Affine2,
    world_rect: LayoutRect,
    eff_paint: PaintStyle,
    eff_clip: ClipState,
    self_scroll: (f32, f32),
    next_clip: ClipState,
    eff_opacity: f32,
    parent_is_flex_or_grid: bool,
    hit_3d: hit_test_3d::ScHit3d,
}

pub(super) fn subtree_culled_by_point(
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
    let flattens_3d = n.style.layout.clips_overflow()
        || eff_opacity < 1.0 - 1e-4
        || !eff_paint.filter.is_identity()
        || eff_paint.clip_path.is_some();
    let hit_3d =
        hit_test_3d::eval_sc_hit_3d(env, &eff_paint, world_rect, eff_transform, flattens_3d);
    if hit_3d.is_culled_all() {
        return None;
    }
    let eff_transform = hit_3d.flat_affine().unwrap_or(eff_transform);
    let geom = NodePaintGeom {
        world_rect,
        eff_paint: &eff_paint,
        eff_transform,
        clip_state: eff_clip,
    };
    let (is_scroll, self_scroll, next_clip) = subtree_scroll_and_clip(inner, n, node_id, geom);
    let (child_pt, in_child_clip) = resolve_sc_child_pt_and_clip(pt, n, geom, &hit_3d, is_scroll);
    Some(ScHitPrepared {
        self_behavior: ScHitSelfBehavior {
            is_scroll,
            is_shielding,
        },
        in_child_clip,
        child_pt,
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

fn resolve_sc_child_pt_and_clip(
    pt: (f32, f32),
    n: &crate::view_tree::ElementNode,
    geom: NodePaintGeom<'_>,
    hit_3d: &hit_test_3d::ScHit3d,
    is_scroll: bool,
) -> (Option<(f32, f32)>, bool) {
    if !crate::view_tree::hit_test_geom::point_inside_clip(pt.0, pt.1, geom.clip_state) {
        return (None, false);
    }
    let clip_path_ok = hit_test_3d::ancestor_clip_path_allows(
        pt,
        geom.eff_transform,
        hit_3d.inv_homography(),
        geom.world_rect,
        geom.eff_paint,
    );
    if hit_3d.is_projected() && !hit_3d.preserve_3d {
        let proj_pt = hit_3d
            .inv_homography()
            .and_then(|h| krui_style::inverse_project_point(&h, pt.0, pt.1));
        let ok = clip_path_ok
            && proj_pt.is_some_and(|cpt| {
                compute_sc_in_child_clip(
                    cpt,
                    n,
                    NodePaintGeom {
                        eff_transform: Affine2::IDENTITY,
                        clip_state: ClipState::NONE,
                        ..geom
                    },
                    is_scroll,
                )
            });
        (proj_pt, ok)
    } else {
        (
            Some(pt),
            clip_path_ok && compute_sc_in_child_clip(pt, n, geom, is_scroll),
        )
    }
}

pub(super) fn hit_test_stacking_context(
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
    let cv_skipped =
        crate::view_tree::style_bridge::content_visibility::is_node_cv_skipped(inner, node_id);
    if prep.hit_3d.preserve_3d {
        if !cv_skipped {
            for cid in sorted_preserve_3d_children(inner, node_id, child_env)
                .into_iter()
                .rev()
            {
                if let Some(h) = hit_test_stacking_context(inner, cid, child_env, false, pt, filter)
                {
                    return Some(h);
                }
            }
        }
        let inside_self = !prep.hit_3d.is_self_culled()
            && hit_test_3d::point_inside_box_with_3d(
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
    let mut parts = HitScParts::default();
    if let Some(cpt) = prep.child_pt
        && (prep.in_child_clip || n.has_fixed_or_top_layer_descendant())
        && !cv_skipped
    {
        collect_hit_sc_parts(inner, &n.children, child_env, cpt, &mut parts);
    }
    resolve_sc_reverse_hit(
        inner,
        ScReverseHitCtx {
            node_id,
            children: if cv_skipped { &[] } else { &n.children },
            prep: &prep,
            child_env,
            pt,
            filter,
        },
        &mut parts,
    )
}

struct ScReverseHitCtx<'a> {
    node_id: NodeId,
    children: &'a [NodeId],
    prep: &'a ScHitPrepared,
    child_env: StackEnv,
    pt: (f32, f32),
    filter: HitFilter,
}

fn resolve_sc_reverse_hit(
    inner: &ViewTreeInner,
    ctx: ScReverseHitCtx<'_>,
    parts: &mut HitScParts,
) -> Option<PointerHit> {
    let ScReverseHitCtx {
        node_id,
        children,
        prep,
        mut child_env,
        pt,
        filter,
    } = ctx;
    let n = inner.node(node_id)?;
    let child_pt = prep.child_pt;
    if let Some(cpt) = child_pt {
        parts.pos.sort_by_key(|e| e.z_index);
        for entry in parts.pos.iter().rev() {
            if let Some(h) =
                hit_test_stacking_context(inner, entry.node_id, entry.env, false, cpt, filter)
            {
                return Some(h);
            }
        }
        for item in parts.zero_pos.iter().rev() {
            let hit = match item {
                HitStep5::Sc(e) => {
                    hit_test_stacking_context(inner, e.node_id, e.env, false, cpt, filter)
                }
                HitStep5::PositionedNonSc(nid, env) => {
                    hit_test_non_sc_inflow_node(inner, *nid, *env, cpt, filter)
                }
            };
            if hit.is_some() {
                return hit;
            }
        }
    }
    (child_env.hoisted_clip, child_env.scene_flags) =
        (HoistedClipStack::EMPTY, SceneFastFlags::ALL);
    let mut inflow_occ = None;
    if let Some(cpt) = child_pt.filter(|_| prep.in_child_clip) {
        for &cid in children.iter().rev() {
            match hit_test_non_sc_inflow_child(inner, cid, child_env, cpt, filter) {
                Some(PointerHit::Matched(m)) => return Some(PointerHit::Matched(m)),
                Some(PointerHit::Occluded(o)) => {
                    inflow_occ = Some(o);
                    break;
                }
                _ => {}
            }
        }
    }
    let inside_self = !prep.hit_3d.is_self_culled()
        && hit_test_3d::point_inside_box_with_3d(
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
    if let Some(cpt) = child_pt {
        parts.neg.sort_by_key(|e| e.z_index);
        for entry in parts.neg.iter().rev() {
            if let Some(h) =
                hit_test_stacking_context(inner, entry.node_id, entry.env, false, cpt, filter)
            {
                return Some(h);
            }
        }
    }
    (inside_self && prep.self_behavior.is_shielding).then_some(PointerHit::Occluded(node_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_tree::ViewTree;
    use krui_scene::PaintScene;
    use krui_style::{BoxShadow, Color, CompiledStyle, Dimension, PositionMode};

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
        let root = tree.create_compiled_node(
            None,
            "div",
            crate::view_tree::ElementAttrs::default(),
            root_s,
            crate::view_tree::ElementRoleFlags::NONE,
        );
        let off_plain = tree.create_compiled_node(
            Some(root),
            "button",
            crate::view_tree::ElementAttrs::default(),
            abs_card_style(2000.0, 2000.0, PositionMode::Absolute),
            crate::view_tree::ElementRoleFlags::BUTTON,
        );
        let off_with_fixed = tree.create_compiled_node(
            Some(root),
            "button",
            crate::view_tree::ElementAttrs::default(),
            abs_card_style(2200.0, 2200.0, PositionMode::Absolute),
            crate::view_tree::ElementRoleFlags::BUTTON,
        );
        let fixed = tree.create_compiled_node(
            Some(off_with_fixed),
            "button",
            crate::view_tree::ElementAttrs::default(),
            abs_card_style(10.0, 10.0, PositionMode::Fixed),
            crate::view_tree::ElementRoleFlags::BUTTON,
        );
        let mut scene = PaintScene::new(300, 300, Color::TRANSPARENT);
        drop(tree.build_paint_scene_with_damage_into(300, 300, &mut scene));
        let inner = tree.inner.borrow();
        let root_env = StackEnv::top_layer((0.0, 0.0), Affine2::IDENTITY);
        assert!(
            !inner
                .node(off_plain)
                .expect("off_plain")
                .has_unbounded_visual()
        );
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
