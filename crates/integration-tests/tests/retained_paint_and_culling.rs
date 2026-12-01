//! Task 5 tests: O(1) stacking flags, viewport culling, retained subtree cache,
//! `PaintSlot` fast-patch, `FrameDamageOutput`, and `ScrollShiftHint`.

#![forbid(unsafe_code)]

use krui::*;

#[derive(Clone, Copy, PartialEq)]
struct ItemId {
    id: usize,
}

fn make_items(n: usize) -> Signal<Vec<ItemId>> {
    Signal::new((0..n).map(|id| ItemId { id }).collect())
}

fn bounding_mode() -> DamageTrackingMode {
    DamageTrackingMode::BoundingRects {
        split_area_ratio_x10: 15,
        max_rects_per_commit: 32,
    }
}

fn px_at(fb: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [fb[i], fb[i + 1], fb[i + 2], fb[i + 3]]
}

#[test]
fn o1_stacking_flags_match_behavior_across_mount_z_change_and_unmount() {
    let show_dialog = Signal::new(false);
    let neg_z = Signal::new(false);

    let mut tree = ViewTree::new();
    tree.mount_with(move || {
        krui!(
            r#"
            <style>
                #stage { position: relative; width: 300px; height: 200px; background: #101010; }
                .mid { position: relative; width: 120px; height: 120px; background: #16a34a; }
                .back { position: absolute; left: 20px; top: 20px; width: 80px; height: 80px; background: #dc2626; }
                .back.neg-true { z-index: -1; }
                dialog { position: fixed; left: 40px; top: 40px; width: 100px; height: 100px; background: #2563eb; border: none; }
            </style>
            <div id="stage">
                <div class="mid"></div>
                <div class="back neg-{neg_z}"></div>
                <if test="{show_dialog}">
                    <dialog id="dlg" open="true"></dialog>
                </if>
            </div>
            "#
        )
    });

    let (s0, _) = tree.build_paint_scene(300, 200);
    let mut cpu = TinySkiaRenderer::new(300, 200, GpuResourceLimits::default());
    let _ = cpu.render_scene(&s0);
    let p0 = px_at(cpu.framebuffer_rgba().expect("fb"), 300, 40, 40);
    assert!(
        p0[0] > 200 && p0[1] < 60,
        "expected red .back initially, got {p0:?}"
    );

    neg_z.set(true);
    let (s1, _) = tree.build_paint_scene(300, 200);
    let _ = cpu.render_scene(&s1);
    let p1 = px_at(cpu.framebuffer_rgba().expect("fb"), 300, 40, 40);
    assert!(
        p1[1] > 140 && p1[0] < 60,
        "expected green .mid over negative-z child, got {p1:?}"
    );

    show_dialog.set(true);
    let (s2, _) = tree.build_paint_scene(300, 200);
    let _ = cpu.render_scene(&s2);
    let p2 = px_at(cpu.framebuffer_rgba().expect("fb"), 300, 50, 50);
    assert!(
        p2[2] > 200,
        "expected blue <dialog> in top layer, got {p2:?}"
    );

    show_dialog.set(false);
    neg_z.set(false);
    let (s3, _) = tree.build_paint_scene(300, 200);
    let _ = cpu.render_scene(&s3);
    let p3 = px_at(cpu.framebuffer_rgba().expect("fb"), 300, 40, 40);
    assert!(
        p3[0] > 200 && p3[1] < 60,
        "expected red .back restored after unmount, got {p3:?}"
    );
}

#[test]
fn viewport_culling_skips_offscreen_subtrees_but_preserves_fixed_and_shadow_protrusions() {
    let items = make_items(120);
    let mut tree = ViewTree::new();
    tree.mount_with(move || {
        krui!(
            r#"
            <style>
                #page { display: flex; flex-direction: column; width: 400px; }
                .row { width: 400px; height: 80px; background: #1e293b; flex-shrink: 0; }
                .offscreen-host { width: 400px; height: 80px; background: #0f172a; }
                .fixed-badge { position: fixed; left: 12px; top: 12px; width: 40px; height: 40px; background: #22c55e; }
                .shadow-just-below { width: 100px; height: 40px; background: #ffffff; box-shadow: 0 -24px 30px 4px #ef4444; }
            </style>
            <div id="page">
                <for each="{it in items}" key="{it.id}">
                    <div class="row"><div class="inner">item</div></div>
                </for>
                <div class="shadow-just-below"></div>
                <div class="offscreen-host">
                    <div id="badge" class="fixed-badge"></div>
                </div>
            </div>
            "#
        )
    });

    tree.reset_perf_scene_stats();
    let mut scene = PaintScene::new(400, 400, Color::TRANSPARENT);
    let _ = tree.build_paint_scene_with_damage_into(400, 400, &mut scene);
    let stats = tree.perf_scene_stats();
    assert!(
        stats.culled_subtrees >= 50,
        "expected >= 50 offscreen subtrees culled, got {:?}",
        stats
    );

    let mut cpu = TinySkiaRenderer::new(400, 400, GpuResourceLimits::default());
    let _ = cpu.render_scene(&scene);
    let badge_px = px_at(cpu.framebuffer_rgba().expect("fb"), 400, 24, 24);
    assert!(
        badge_px[1] > 180 && badge_px[0] < 40,
        "fixed descendant inside offscreen host must NEVER be culled, got {badge_px:?}"
    );
}

#[test]
fn retained_subtree_cache_replays_clean_siblings_bit_identically() {
    let hot = Signal::new(false);
    let mut tree = ViewTree::new();
    tree.set_damage_tracking_mode(bounding_mode());
    tree.mount_with(move || {
        krui!(
            r#"
            <style>
                #list { display: flex; flex-direction: column; gap: 6px; width: 320px; padding: 8px; }
                .card { padding: 8px; background: #1e293b; border-radius: 6px; color: #f8fafc; }
                .card.hot-true { background: #dc2626; }
            </style>
            <div id="list">
                <div class="card hot-{hot}"><span>Card Zero</span></div>
                <div class="card"><span>Card One</span></div>
                <div class="card"><span>Card Two</span></div>
                <div class="card"><span>Card Three</span></div>
            </div>
            "#
        )
    });

    let mut scene = PaintScene::new(320, 400, Color::TRANSPARENT);
    let _ = tree.build_paint_scene_with_damage_into(320, 400, &mut scene);

    tree.reset_perf_scene_stats();
    hot.set(true);
    let _ = tree.build_paint_scene_with_damage_into(320, 400, &mut scene);
    let stats = tree.perf_scene_stats();
    assert!(
        stats.cached_subtree_replays >= 3 || stats.slot_fast_patches >= 1,
        "expected retained subtree replays across clean siblings or slot fast-patch, got {:?}",
        stats
    );

    let hot_cold = Signal::new(true);
    let mut fresh_tree = ViewTree::new();
    fresh_tree.mount_with(move || {
        krui!(
            r#"
            <style>
                #list { display: flex; flex-direction: column; gap: 6px; width: 320px; padding: 8px; }
                .card { padding: 8px; background: #1e293b; border-radius: 6px; color: #f8fafc; }
                .card.hot-true { background: #dc2626; }
            </style>
            <div id="list">
                <div class="card hot-{hot_cold}"><span>Card Zero</span></div>
                <div class="card"><span>Card One</span></div>
                <div class="card"><span>Card Two</span></div>
                <div class="card"><span>Card Three</span></div>
            </div>
            "#
        )
    });
    let (cold_scene, _) = fresh_tree.build_paint_scene(320, 400);
    assert_eq!(scene.primitives, cold_scene.primitives);
}

#[test]
fn paint_slot_fast_patch_emits_narrow_damage_and_matches_cold_build() {
    let hot_is_1 = Signal::new(false);
    let mut tree = ViewTree::new();
    tree.set_damage_tracking_mode(bounding_mode());
    tree.mount_with(move || {
        krui!(
            r#"
            <style>
                #grid { display: flex; flex-wrap: wrap; width: 400px; height: 400px; }
                .cell { width: 36px; height: 36px; margin: 2px; background: #334155; border-radius: 4px; }
                .cell.hot-true { background: #ef4444; }
            </style>
            <div id="grid">
                <div class="cell"></div>
                <div id="target-cell" class="cell hot-{hot_is_1}"></div>
                <div class="cell"></div>
                <div class="cell"></div>
            </div>
            "#
        )
    });

    let mut scene = PaintScene::new(400, 400, Color::TRANSPARENT);
    let _ = tree.build_paint_scene_with_damage_into(400, 400, &mut scene);

    tree.reset_perf_scene_stats();
    hot_is_1.set(true);
    let (did_relayout, dmg) = tree.build_paint_scene_with_damage_into(400, 400, &mut scene);
    assert!(!did_relayout);
    let stats = tree.perf_scene_stats();
    assert!(
        stats.slot_fast_patches >= 1,
        "expected paint-only class toggle to use PaintSlot fast-patch, got {:?}",
        stats
    );
    let ratio = dmg.damage_area_ratio(400, 400);
    assert!(
        ratio > 0.0 && ratio < 0.10,
        "expected tight <10% damage ratio, got {ratio} ({dmg:?})"
    );
}

#[test]
fn scroll_shift_hint_is_emitted_only_without_fixed_descendants() {
    let rows = make_items(40);
    let mut tree = ViewTree::new();
    tree.set_damage_tracking_mode(bounding_mode());
    tree.mount_with(move || {
        krui!(
            r#"
            <style>
                #scroller { width: 200px; height: 200px; overflow-y: scroll; background: #0f172a; }
                .item { width: 180px; height: 24px; background: #1e293b; }
            </style>
            <div id="scroller">
                <for each="{it in rows}" key="{it.id}">
                    <div class="item"></div>
                </for>
            </div>
            "#
        )
    });

    let scroller = tree.find_by_id("scroller").expect("scroller");
    let mut scene = PaintScene::new(200, 200, Color::TRANSPARENT);
    let _ = tree.build_paint_scene_with_damage_into(200, 200, &mut scene);

    assert!(tree.set_scroll_offsets(scroller, 0.0, 20.0));
    let (relayout, dmg) = tree.build_paint_scene_with_damage_into(200, 200, &mut scene);
    assert!(!relayout);
    let hint = dmg
        .scroll_shift
        .expect("expected ScrollShiftHint on simple integer vertical scroll");
    assert_eq!(hint.dx_px, 0);
    assert_eq!(hint.dy_px, -20);

    let unsafe_rows = make_items(30);
    let mut unsafe_tree = ViewTree::new();
    unsafe_tree.set_damage_tracking_mode(bounding_mode());
    unsafe_tree.mount_with(move || {
        krui!(
            r#"
            <style>
                #scroller { width: 200px; height: 200px; overflow-y: scroll; }
                .item { width: 180px; height: 40px; }
                .pin { position: fixed; top: 8px; left: 8px; width: 20px; height: 20px; background: #22c55e; }
            </style>
            <div id="scroller">
                <div class="pin"></div>
                <for each="{it in unsafe_rows}" key="{it.id}">
                    <div class="item"></div>
                </for>
            </div>
            "#
        )
    });
    let sc2 = unsafe_tree.find_by_id("scroller").expect("sc2");
    let mut s2 = PaintScene::new(200, 200, Color::TRANSPARENT);
    let _ = unsafe_tree.build_paint_scene_with_damage_into(200, 200, &mut s2);
    assert!(unsafe_tree.set_scroll_offsets(sc2, 0.0, 20.0));
    let (_, dmg2) = unsafe_tree.build_paint_scene_with_damage_into(200, 200, &mut s2);
    assert!(
        dmg2.scroll_shift.is_none(),
        "scroll container with fixed descendant must disable ScrollShiftHint, got {:?}",
        dmg2.scroll_shift
    );
}

#[test]
fn canvas_interleaved_fill_rect_emits_sdf_styled_box_and_preserves_clip_fallback() {
    let mut tree = ViewTree::new();
    let draw = CanvasDraw::new(|ctx: &mut CanvasContext2D, _| {
        ctx.fill_rect(10.0, 12.0, 80.0, 24.0, Color::rgb(30, 64, 175));
        ctx.draw_text("A1", 14.0, 18.0, 12.0, Color::rgb(255, 255, 255));
        ctx.begin_path();
        ctx.move_to(0.0, 0.0);
        ctx.line_to(50.0, 0.0);
        ctx.line_to(25.0, 50.0);
        ctx.close_path();
        ctx.clip_path();
        ctx.fill_rect(0.0, 0.0, 50.0, 50.0, Color::rgb(220, 38, 38));
    });
    tree.mount_with(move || {
        krui!(r#"<canvas id="cv" style="width: 200px; height: 120px;" draw="{draw}" />"#)
    });
    let (scene, _) = tree.build_paint_scene(200, 120);
    let box_idx = scene.primitives.iter().position(
        |p| matches!(p, DrawPrimitive::StyledBox { rect, .. } if (rect.width - 80.0).abs() < 0.1),
    );
    let txt_idx = scene
        .primitives
        .iter()
        .position(|p| matches!(p, DrawPrimitive::TextGlyphs { .. }));
    let batch_idx = scene
        .primitives
        .iter()
        .position(|p| matches!(p, DrawPrimitive::CanvasBatch { .. }));
    assert!(
        box_idx.is_some(),
        "unclipped canvas fill_rect must emit StyledBox"
    );
    assert!(txt_idx.is_some(), "canvas draw_text must emit TextGlyphs");
    assert!(
        batch_idx.is_some(),
        "non-rect path-clipped canvas fill_rect must fall back to CanvasBatch"
    );
    assert!(box_idx < txt_idx && txt_idx < batch_idx);
}

#[test]
fn damage_tracker_coalesces_adjacent_grid_rects_and_preserves_disjoint_clusters() {
    let phase = Signal::new(0_u8);
    let mut tree = ViewTree::new();
    tree.set_damage_tracking_mode(bounding_mode());
    let draw = CanvasDraw::new(move |ctx: &mut CanvasContext2D, _| {
        let p = phase.get();
        ctx.draw_text(".", 480.0, 0.0, 10.0, Color::rgb(255, 255, 255));
        for c in 0..8 {
            let x = c as f32 * 20.0;
            let shade = if p == 1 { 200 } else { 40 };
            ctx.fill_rect(x, 0.0, 20.0, 20.0, Color::rgb(shade, 80, 120));
        }
        let far_shade = if p == 2 { 220 } else { 60 };
        ctx.fill_rect(420.0, 320.0, 24.0, 24.0, Color::rgb(far_shade, 20, 20));
        if p == 2 {
            ctx.fill_rect(10.0, 320.0, 24.0, 24.0, Color::rgb(20, 220, 20));
        }
    });
    tree.mount_with(move || {
        krui!(r#"<canvas style="width: 500px; height: 400px;" draw="{draw}" />"#)
    });
    let mut scene = PaintScene::new(500, 400, Color::TRANSPARENT);
    let _ = tree.build_paint_scene_with_damage_into(500, 400, &mut scene);

    phase.set(1);
    let (_, d1) = tree.build_paint_scene_with_damage_into(500, 400, &mut scene);
    assert_eq!(
        d1.rects.len(),
        1,
        "contiguous changed row must coalesce into 1 rect: {d1:?}"
    );
    assert!(
        d1.rects[0].width >= 160 && d1.rects[0].height <= 30,
        "unexpected coalesced rect: {:?}",
        d1.rects
    );

    phase.set(2);
    let (_, d2) = tree.build_paint_scene_with_damage_into(500, 400, &mut scene);
    assert!(
        d2.rects.len() >= 2,
        "disjoint left+right+top clusters must remain separate rather than over-merging: {d2:?}"
    );
}

fn scroll_hint_after_scroll(mut tree: ViewTree) -> Option<krui::ScrollShiftHint> {
    tree.set_damage_tracking_mode(bounding_mode());
    let mut scene = PaintScene::new(300, 200, Color::TRANSPARENT);
    let _ = tree.build_paint_scene_with_damage_into(300, 200, &mut scene);
    let sc_id = tree.find_by_id("sc").expect("sc");
    assert!(tree.set_scroll_offsets(sc_id, 0.0, 20.0));
    let (_, dmg) = tree.build_paint_scene_with_damage_into(300, 200, &mut scene);
    dmg.scroll_shift
}

#[test]
fn scroll_shift_guard_blocks_fixed_sibling_and_gradient_and_allows_solid_parent() {
    let mut t1 = ViewTree::new();
    t1.mount(krui!(
        r#"
        <style>
            .wrap { width: 300px; height: 200px; }
            #sc { width: 300px; height: 200px; overflow-y: scroll; background: #112233; }
            .item { height: 120px; }
            .badge { position: fixed; top: 8px; left: 8px; width: 60px; height: 24px; background: #ef4444; }
        </style>
        <div class="wrap"><div id="sc"><div class="item"></div><div class="item"></div><div class="item"></div></div><div class="badge"></div></div>
        "#
    ));
    assert!(scroll_hint_after_scroll(t1).is_none());

    let mut t2 = ViewTree::new();
    t2.mount(krui!(
        r#"
        <style>
            .wrap { position: relative; width: 300px; height: 200px; }
            #sc { width: 300px; height: 200px; overflow-y: scroll; background: #112233; }
            .item { height: 120px; }
            .overlay { position: absolute; top: 8px; left: 8px; z-index: 5; width: 60px; height: 24px; background: #ef4444; }
        </style>
        <div class="wrap"><div id="sc"><div class="item"></div><div class="item"></div><div class="item"></div></div><div class="overlay"></div></div>
        "#
    ));
    assert!(scroll_hint_after_scroll(t2).is_none());

    let mut t3 = ViewTree::new();
    t3.mount(krui!(
        r#"
        <style>
            .grad { width: 300px; height: 200px; background: linear-gradient(180deg, #112233, #334455); }
            #sc { width: 300px; height: 200px; overflow-y: scroll; }
            .item { height: 120px; }
        </style>
        <div class="grad"><div id="sc"><div class="item"></div><div class="item"></div><div class="item"></div></div></div>
        "#
    ));
    assert!(scroll_hint_after_scroll(t3).is_none());

    let mut t4 = ViewTree::new();
    t4.mount(krui!(
        r#"
        <style>
            .shell { width: 300px; height: 200px; background: #0f172a; }
            #sc { width: 300px; height: 200px; overflow-y: scroll; }
            .item { height: 120px; }
        </style>
        <div class="shell"><div id="sc"><div class="item"></div><div class="item"></div><div class="item"></div></div></div>
        "#
    ));
    assert!(scroll_hint_after_scroll(t4).is_some());
}

#[test]
fn textarea_wheel_scroll_updates_when_sibling_already_set_paint_dirty() {
    let ta_val = Signal::new("L1\nL2\nL3\nL4\nL5\nL6\nL7\nL8\nL9".to_string());
    let mut tree = ViewTree::new();
    tree.set_damage_tracking_mode(bounding_mode());
    tree.mount_with(move || {
        krui!(
            r#"
            <style>
                .root { display: flex; flex-direction: column; width: 300px; height: 200px; }
                #ta { width: 200px; height: 60px; font-size: 16px; }
                #pill { width: 80px; height: 30px; background: #334155; }
                #pill:hover { background: #ef4444; }
            </style>
            <div class="root">
                <textarea id="ta" bind:value="{ta_val}"></textarea>
                <button id="pill">Hover</button>
            </div>
            "#
        )
    });
    let mut scene = PaintScene::new(300, 200, Color::TRANSPARENT);
    let _ = tree.build_paint_scene_with_damage_into(300, 200, &mut scene);
    let before_ys: Vec<f32> = scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            DrawPrimitive::TextGlyphs {
                origin_y, glyphs, ..
            } if !glyphs.is_empty() => Some(*origin_y + glyphs[0].y),
            _ => None,
        })
        .collect();

    assert!(tree.dispatch_pointer_move(40.0, 75.0));
    assert!(tree.dispatch_scroll(40.0, 30.0, -40.0));
    let _ = tree.build_paint_scene_with_damage_into(300, 200, &mut scene);
    let after_ys: Vec<f32> = scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            DrawPrimitive::TextGlyphs {
                origin_y, glyphs, ..
            } if !glyphs.is_empty() => Some(*origin_y + glyphs[0].y),
            _ => None,
        })
        .collect();
    assert_ne!(
        before_ys, after_ys,
        "textarea glyphs must shift after wheel scroll even when sibling already dirtied paint"
    );
}
