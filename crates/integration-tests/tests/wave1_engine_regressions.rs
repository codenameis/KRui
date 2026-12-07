#![forbid(unsafe_code)]

use krui::*;
use krui_compiler::compile_krui_source;
use krui_signals::FastPathTransform;

#[derive(KruiValue, Clone, PartialEq)]
struct CardItem {
    pub id: usize,
    pub title: String,
}

fn find_box_in_scene(scene: &PaintScene, w: f32, h: f32) -> Option<(LayoutRect, Affine2)> {
    scene.primitives.iter().find_map(|p| match p {
        DrawPrimitive::StyledBox {
            rect, transform, ..
        } if (rect.width - w).abs() < 0.5 && (rect.height - h).abs() < 0.5 => {
            Some((*rect, *transform))
        }
        _ => None,
    })
}

fn count_text_glyph_primitives(scene: &PaintScene) -> usize {
    scene
        .primitives
        .iter()
        .filter(|p| matches!(p, DrawPrimitive::TextGlyphs { .. }))
        .count()
}

fn build_200_cv_card_scroller() -> ViewTree {
    let items: Vec<CardItem> = (1..=198)
        .map(|id| CardItem {
            id,
            title: format!("Row #{id}"),
        })
        .collect();
    let cards = Signal::new(items);
    let mut tree = ViewTree::new();
    tree.mount_with(move || {
        krui!(
            r#"
            <style>
                #scroller {
                    width: 600px; height: 400px; overflow-y: scroll;
                    display: flex; flex-direction: column;
                }
                .card {
                    content-visibility: auto; contain-intrinsic-size: auto 72px;
                    display: flex; flex-direction: column; flex-shrink: 0;
                    background-color: #1e293b;
                }
                .inner { width: 40px; height: 20px; padding: 8px; background-color: #38bdf8; }
                .title { font-size: 14px; color: #f8fafc; }
            </style>
            <div id="scroller">
                <div id="card-top" class="card">
                    <div id="inner-top" class="inner"></div>
                    <p class="title">Top Card</p>
                </div>
                <for each={card in cards} key={card.id}>
                    <div class="card"><div class="inner"></div><p class="title">{card.title}</p></div>
                </for>
                <div id="card-bottom" class="card">
                    <div id="inner-bottom" class="inner"></div>
                    <p class="title">Bottom Card</p>
                </div>
            </div>
            "#
        )
    });
    tree
}

#[test]
fn wave1_cascade_layer_tokens_base_components_utilities_order() {
    let mut tree = ViewTree::new();
    tree.mount_with(|| {
        krui!(
            r#"
            <style>
                @layer tokens, base, components, utilities;
                @layer tokens {
                    .box { width: 40px; height: 20px; }
                    #t-base, #t-comp, #t-util { background-color: #ef4444; }
                }
                @layer base {
                    #t-base, #t-comp { background-color: #3b82f6; }
                }
                @layer components {
                    #t-comp, #t-util { background-color: #f59e0b; }
                }
                @layer utilities {
                    #t-util, #t-unlayered { background-color: #16a34a; }
                }
                #t-unlayered { background-color: #a855f7; }
            </style>
            <div>
                <div id="t-base" class="box"></div>
                <div id="t-comp" class="box"></div>
                <div id="t-util" class="box"></div>
                <div id="t-unlayered" class="box"></div>
            </div>
            "#
        )
    });
    let _ = tree.build_paint_scene(400, 200);

    for (id, hex) in [
        ("t-base", "#3b82f6"),
        ("t-comp", "#f59e0b"),
        ("t-util", "#16a34a"),
        ("t-unlayered", "#a855f7"),
    ] {
        assert_eq!(
            tree.node_effective_paint(tree.find_by_id(id).expect(id))
                .expect("paint")
                .background_color,
            Color::parse_css(hex).expect("hex")
        );
    }
}

#[test]
fn wave1_container_units_cqw_cqh_sync_without_at_container_and_resize() {
    let outer_w = Signal::new(400.0_f32);
    let mut tree = ViewTree::new();
    tree.mount_with(move || {
        krui!(
            r#"
            <style>
                #outer { container-type: inline-size; height: 200px; }
                #probe {
                    width: 50cqw; height: 25cqh;
                    transform: translate3d(calc(0.5 * (100cqw - 56px)), 0, 0);
                    background-color: #22c55e;
                }
                #inner { container-type: size; width: 100px; height: 80px; }
                #inner-probe { width: 50cqi; height: 50cqb; background-color: #0ea5e9; }
                #size-box { container-type: size; width: 400px; height: 200px; }
                #size-probe { width: 25cqw; height: 25cqh; }
            </style>
            <div id="outer" style="width: {outer_w}px;">
                <div id="probe"></div>
                <div id="inner"><div id="inner-probe"></div></div>
                <div id="size-box"><div id="size-probe"></div></div>
            </div>
            "#
        )
    });

    let _ = tree.build_paint_scene(800, 400);
    let probe_id = tree.find_by_id("probe").expect("probe");
    let inner_probe_id = tree.find_by_id("inner-probe").expect("inner-probe");
    let size_probe_id = tree.find_by_id("size-probe").expect("size-probe");

    let r0 = tree.node_layout(probe_id).expect("probe layout");
    let p0 = tree.node_effective_paint(probe_id).expect("probe paint");
    let aff0 = p0.effective_affine_for_rect(0.0, 0.0, r0.width, r0.height);
    assert!((r0.width - 200.0).abs() < 0.5 && (r0.height - 100.0).abs() < 0.5);
    assert!((r0.x - 172.0).abs() < 0.5 && (aff0.tx - 172.0).abs() < 0.5);

    let sr0 = tree.node_layout(size_probe_id).expect("size-probe");
    assert!((sr0.width - 100.0).abs() < 0.5 && (sr0.height - 50.0).abs() < 0.5);

    let ir0 = tree.node_layout(inner_probe_id).expect("inner-probe");
    assert!((ir0.width - 50.0).abs() < 0.5 && (ir0.height - 40.0).abs() < 0.5);

    outer_w.set(600.0);
    let _ = tree.build_paint_scene(800, 400);
    let r1 = tree
        .node_layout(probe_id)
        .expect("probe layout after resize");
    let aff1 = tree
        .node_effective_paint(probe_id)
        .expect("probe paint after resize")
        .effective_affine_for_rect(0.0, 0.0, r1.width, r1.height);
    assert!((r1.width - 300.0).abs() < 0.5 && (r1.x - 272.0).abs() < 0.5);
    assert!((aff1.tx - 272.0).abs() < 0.5);

    let ir1 = tree
        .node_layout(inner_probe_id)
        .expect("inner-probe unchanged");
    assert!((ir1.width - 50.0).abs() < 0.5 && (ir1.height - 40.0).abs() < 0.5);
}

#[test]
fn wave1_deferred_transform_calc_and_percentage_eval_against_box_size() {
    let mut tree = ViewTree::new();
    tree.mount_with(|| {
        krui!(
            r#"
            <style>
                #stage { width: 800px; height: 600px; display: flex; align-items: flex-start; }
                #hero {
                    width: 400px; height: 120px; background-color: #3b82f6;
                    transform: translateX(calc(0.5 * (100% - 56px))) translateY(25%);
                }
            </style>
            <div id="stage"><div id="hero"></div></div>
            "#
        )
    });

    let (scene, _) = tree.build_paint_scene(800, 600);
    let layout = tree
        .node_layout(tree.find_by_id("hero").expect("hero"))
        .expect("hero layout");
    assert!((layout.x - 172.0).abs() < 0.5 && (layout.y - 30.0).abs() < 0.5);

    let (rect, affine) = find_box_in_scene(&scene, 400.0, 120.0).expect("hero primitive");
    assert!((rect.width - 400.0).abs() < 0.5);
    assert!((affine.tx - 172.0).abs() < 0.5 && (affine.ty - 30.0).abs() < 0.5);
}

#[test]
fn wave1_style_directive_rejects_quoted_and_preserves_source_spans() {
    assert!(
        compile_krui_source(r#"<div style:transform="{tf}"></div>"#).is_err(),
        "mixed quoted style:transform=\"{{tf}}\" must be rejected"
    );
    let doc = compile_krui_source(
        "<div style:opacity={alpha} style:transform={tf}>\n  <span>ok</span>\n</div>",
    )
    .expect("valid unquoted style:* directives must compile");
    let root_ir = &doc.roots[0];
    assert!(root_ir.source_line == 1 && root_ir.source_column >= 1);
    assert_eq!(root_ir.children[0].source_line, 2);
}

#[test]
fn wave1_style_directive_fast_path_updates_without_restyle() {
    let fast_tf = Signal::new(FastPathTransform {
        translate_x: 10.0,
        ..FastPathTransform::IDENTITY
    });
    let op = Signal::new(0.45_f32);
    let bg = Signal::new("#16a34a".to_string());
    let mut tree = ViewTree::new();
    tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
        split_area_ratio_x10: 15,
        max_rects_per_commit: 32,
    });
    tree.mount_with(move || {
        krui!(
            r#"
            <style>.b { width: 80px; height: 40px; background-color: #334155; }</style>
            <div id="dir-box" class="b" style:transform={fast_tf} style:opacity={op} style:background-color={bg}></div>
            "#
        )
    });

    let mut scene = PaintScene::new(400, 300, Color::TRANSPARENT);
    let _ = tree.build_paint_scene_with_damage_into(400, 300, &mut scene);
    let dir_id = tree.find_by_id("dir-box").expect("dir-box");
    let p0 = tree.node_effective_paint(dir_id).expect("dir paint");
    assert!((p0.transform.translate_x - 10.0).abs() < 1e-3 && (p0.opacity - 0.45).abs() < 1e-3);
    assert_eq!(
        p0.background_color,
        Color::parse_css("#16a34a").expect("green")
    );

    tree.reset_perf_scene_stats();
    op.set(0.8);
    fast_tf.set(FastPathTransform {
        translate_x: 35.0,
        translate_y: 12.0,
        ..FastPathTransform::IDENTITY
    });
    let _ = tree.build_paint_scene_with_damage_into(400, 300, &mut scene);
    let stats = tree.perf_scene_stats();
    assert_eq!(stats.restyle_passes, 0);
    assert!(stats.slot_fast_patches > 0);

    let p1 = tree.node_effective_paint(dir_id).expect("dir paint 1");
    assert!((p1.transform.translate_x - 35.0).abs() < 1e-3);
    assert!((p1.transform.translate_y - 12.0).abs() < 1e-3);
    assert!((p1.opacity - 0.8).abs() < 1e-3);

    bg.set("#2563eb".to_string());
    let _ = tree.build_paint_scene_with_damage_into(400, 300, &mut scene);
    assert_eq!(
        tree.node_effective_paint(dir_id)
            .expect("dir paint bg")
            .background_color,
        Color::parse_css("#2563eb").expect("blue")
    );
}

#[test]
fn wave1_translate3d_dynamic_xyz_hits_zero_restyle_paint_slot() {
    let x = Signal::new(10.0_f32);
    let y = Signal::new(20.0_f32);
    let z = Signal::new(5.0_f32);
    let mut tree = ViewTree::new();
    tree.set_damage_tracking_mode(DamageTrackingMode::BoundingRects {
        split_area_ratio_x10: 15,
        max_rects_per_commit: 32,
    });
    tree.mount_with(move || {
        krui!(
            r#"
            <style>.b { width: 80px; height: 40px; background-color: #334155; }</style>
            <div id="slot-box" class="b" style="transform: translate3d({x}px, {y}px, {z}px);"></div>
            "#
        )
    });

    let mut scene = PaintScene::new(400, 300, Color::TRANSPARENT);
    let _ = tree.build_paint_scene_with_damage_into(400, 300, &mut scene);
    tree.reset_perf_scene_stats();
    for step in 1..=5 {
        x.set(step as f32 * 15.0);
        y.set(step as f32 * 6.0);
        z.set(step as f32 * 2.0);
        let _ = tree.build_paint_scene_with_damage_into(400, 300, &mut scene);
    }
    let stats = tree.perf_scene_stats();
    assert_eq!(stats.restyle_passes, 0);
    assert!(stats.slot_fast_patches >= 5);
    let p = tree
        .node_effective_paint(tree.find_by_id("slot-box").expect("slot-box"))
        .expect("slot paint");
    assert!((p.transform.translate_x - 75.0).abs() < 1e-3);
    assert!((p.transform.translate_y - 30.0).abs() < 1e-3);
    assert!((p.transform.translate_z - 10.0).abs() < 1e-3);
}

#[test]
fn wave1_content_visibility_auto_skips_offscreen_and_unskips_on_scroll() {
    let mut tree = build_200_cv_card_scroller();
    tree.reset_perf_scene_stats();
    let mut scene = PaintScene::new(600, 400, Color::TRANSPARENT);
    let _ = tree.build_paint_scene_with_damage_into(600, 400, &mut scene);
    assert!(tree.perf_scene_stats().text_shape_calls < 60);

    let top_inner = tree
        .node_layout(tree.find_by_id("inner-top").expect("inner-top"))
        .expect("l");
    assert!((top_inner.width - 40.0).abs() < 0.5 && (top_inner.height - 20.0).abs() < 0.5);

    let card_bottom = tree
        .node_layout(tree.find_by_id("card-bottom").expect("card-bottom"))
        .expect("l");
    assert!((card_bottom.height - 72.0).abs() < 0.5);
    let inner_bottom_before = tree
        .node_layout(tree.find_by_id("inner-bottom").expect("inner-bottom"))
        .expect("l");
    assert!(inner_bottom_before.width < 0.5 && inner_bottom_before.height < 0.5);

    let scroller_id = tree.find_by_id("scroller").expect("scroller");
    assert!(tree.set_scroll_offsets(scroller_id, 0.0, 14_200.0));
    let _ = tree.build_paint_scene_with_damage_into(600, 400, &mut scene);

    let inner_bottom_after = tree
        .node_layout(tree.find_by_id("inner-bottom").expect("inner-bottom"))
        .expect("l");
    assert!(
        (inner_bottom_after.width - 40.0).abs() < 0.5
            && (inner_bottom_after.height - 20.0).abs() < 0.5
    );

    tree.reset_perf_scene_stats();
    let _ = tree.build_paint_scene_with_damage_into(480, 400, &mut scene);
    assert!(tree.perf_scene_stats().text_shape_calls < 60);
}

#[test]
fn wave1_content_visibility_hidden_skips_children_and_keeps_intrinsic_box() {
    let mut tree = ViewTree::new();
    tree.mount_with(|| {
        krui!(
            r#"
            <style>
                #stage { display: flex; flex-direction: column; align-items: flex-start; width: 400px; height: 200px; }
                #hidden-box {
                    content-visibility: hidden; contain-intrinsic-size: 160px 64px;
                    background-color: #1e293b;
                }
                #hidden-child { width: 90px; height: 30px; }
            </style>
            <div id="stage">
                <div id="hidden-box"><div id="hidden-child"></div><p>Secret hidden text</p></div>
            </div>
            "#
        )
    });

    tree.reset_perf_scene_stats();
    let (scene, _) = tree.build_paint_scene(400, 200);
    assert_eq!(tree.perf_scene_stats().text_shape_calls, 0);
    assert_eq!(count_text_glyph_primitives(&scene), 0);

    let box_rect = tree
        .node_layout(tree.find_by_id("hidden-box").expect("hidden-box"))
        .expect("box layout");
    assert!((box_rect.width - 160.0).abs() < 0.5 && (box_rect.height - 64.0).abs() < 0.5);
    let child_rect = tree
        .node_layout(tree.find_by_id("hidden-child").expect("hidden-child"))
        .expect("child layout");
    assert!(child_rect.width < 0.5 && child_rect.height < 0.5);
}
