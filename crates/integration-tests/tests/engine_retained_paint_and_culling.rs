//! Engine regression suite: stacking flags, viewport culling, retained subtree replay, and damage rects.

#![forbid(unsafe_code)]

use krui_core::{ElementRoleFlags, ViewTree};
use krui_renderer::{RendererBackend, TinySkiaRenderer};
use krui_scene::{GpuResourceLimits, PaintScene};
use krui_style::Color;
use krui_ui_types::DamageTrackingMode;
use krui_ui_types::NodeId;

fn elem(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    tag: &'static str,
    classes: &[&str],
) -> NodeId {
    let id = tree.create_element_node(parent, tag, None, None, ElementRoleFlags::NONE);
    tree.set_element_classes(id, classes);
    id
}

fn px_at(fb: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [fb[i], fb[i + 1], fb[i + 2], fb[i + 3]]
}

#[test]
fn stacking_z_index_negative_and_top_layer_dialog_paint_in_order() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.add_author_stylesheet(
        r#"
        #stage { position: relative; width: 200px; height: 160px; background-color: #101010; }
        .mid { position: relative; width: 120px; height: 120px; background-color: #16a34a; }
        .back { position: absolute; left: 20px; top: 20px; width: 80px; height: 80px; background-color: #dc2626; z-index: 2; }
        .back.neg { z-index: -1; }
        dialog { position: fixed; left: 30px; top: 30px; width: 90px; height: 90px; background-color: #2563eb; border: none; }
        "#,
    );
    let stage = tree.create_element_node(
        None,
        "div",
        Some("stage".into()),
        None,
        ElementRoleFlags::NONE,
    );
    let _mid = elem(&mut tree, Some(stage), "div", &["mid"]);
    let back = elem(&mut tree, Some(stage), "div", &["back"]);
    let dlg = elem(&mut tree, Some(stage), "dialog", &[]);

    let mut r = TinySkiaRenderer::new(200, 160, GpuResourceLimits::default());
    let (s0, _) = tree.build_paint_scene(200, 160);
    r.render_scene(&s0);
    let fb0 = r.framebuffer_rgba().expect("fb0");
    assert!(
        px_at(fb0, 200, 50, 50)[0] > 200,
        "z-index: 2 red must be on top"
    );

    tree.set_element_classes(back, &["back", "neg"]);
    let (s1, _) = tree.build_paint_scene(200, 160);
    r.render_scene(&s1);
    let fb1 = r.framebuffer_rgba().expect("fb1");
    assert!(
        px_at(fb1, 200, 50, 50)[1] > 140 && px_at(fb1, 200, 50, 50)[0] < 60,
        "z-index: -1 red must paint behind green mid"
    );

    tree.set_element_classes(back, &["back"]);
    assert!(
        tree.show_modal_dialog(dlg),
        "show_modal_dialog must open modal <dialog>"
    );
    let (s2, _) = tree.build_paint_scene(200, 160);
    r.render_scene(&s2);
    let fb2 = r.framebuffer_rgba().expect("fb2");
    assert!(
        px_at(fb2, 200, 50, 50)[2] > 200 && px_at(fb2, 200, 50, 50)[0] < 80,
        "open <dialog> top layer must paint above z-index: 2 red"
    );
}

#[test]
fn viewport_culling_retained_cache_and_bounding_damage_rects() {
    let mut tree = ViewTree::new();
    tree.set_unstyled(true);
    tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
        split_area_ratio_x10: 15,
        max_rects_per_commit: 32,
    });
    tree.add_author_stylesheet(
        r#"
        .scroller { display: flex; flex-direction: column; width: 320px; height: 160px; overflow: hidden; }
        .row { width: 320px; height: 40px; flex-shrink: 0; background-color: #1e293b; }
        .row.hot { background-color: #f43f5e; }
        "#,
    );
    let scroller = elem(&mut tree, None, "div", &["scroller"]);
    let mut rows = Vec::with_capacity(40);
    for _ in 0..40 {
        rows.push(elem(&mut tree, Some(scroller), "div", &["row"]));
    }

    let mut scene = PaintScene::new(320, 160, Color::BLACK);
    let (_, dmg0) = tree.build_paint_scene_with_damage_into(320, 160, &mut scene);
    assert!(dmg0.full_repaint, "first frame must be full repaint");
    let stats0 = tree.perf_scene_stats();
    assert!(
        stats0.culled_subtrees >= 30,
        "offscreen rows must be culled on initial full frame, got {stats0:?}"
    );

    tree.reset_perf_scene_stats();
    tree.set_element_classes(rows[0], &["row", "hot"]);
    let (did_relayout, dmg1) = tree.build_paint_scene_with_damage_into(320, 160, &mut scene);
    let stats1 = tree.perf_scene_stats();
    assert!(!did_relayout, "background-only update must skip relayout");
    assert!(
        stats1.cached_subtree_replays > 0 || stats1.slot_fast_patches > 0,
        "expected retained cache replay or slot fast-patch, got {stats1:?}"
    );
    assert!(
        !dmg1.full_repaint,
        "single-row paint update must stay partial"
    );
    assert!(
        !dmg1.rects.is_empty(),
        "expected non-empty bounding damage rects"
    );
    assert!(
        dmg1.damage_area_ratio(320, 160) < 0.5,
        "damage ratio must remain localized, got {}",
        dmg1.damage_area_ratio(320, 160)
    );
}
