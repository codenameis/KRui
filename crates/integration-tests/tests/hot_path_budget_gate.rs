//! Stage 3 (`S3`) hot-path budget gate enforcing ColdLane ceilings (H1–H5 / H10) plus
//! behavioral proofs for Invariants I1, I4, I6, I7, and I13.
//!
//! Run with:
//! `cargo test -p krui-integration-tests --test hot_path_budget_gate -- --nocapture`

#![forbid(unsafe_code)]

use krui::{ColdBudget, FrameCommit, HostedApp, Signal, Size, Timestamp, reset_reactive_runtime};
use krui_core::{
    ColdPriority, CoreApp, ElementRoleFlags, ViewTree, core_hot_path_counters,
    reset_core_hot_path_counters,
};
use krui_renderer::{
    RendererBackend, TinySkiaRenderer, renderer_hot_path_counters, reset_renderer_hot_path_counters,
};
use krui_scene::{
    DEFAULT_GLYPH_RASTER_BUDGET, DecodedGlyphBitmap, DrawPrimitive, GpuResourceLimits,
    InlineGlyphSource, PaintScene, PositionedGlyph,
};
use krui_style::{Affine2, Color, TextStyle};
use krui_text::{TextEngine, reset_text_hot_path_counters, text_hot_path_counters};
use std::sync::{Arc, Mutex};

// Serialize tests because hot-path counters are process-wide atomics.
static COUNTER_LOCK: Mutex<()> = Mutex::new(());

// Stage S3 ratchets: ColdLane eliminates hot-path font/asset/pipeline/double-raster violations.
const MAX_S3_FONT_LOADS_IN_FRAME: u64 = 0;
const MAX_S3_PIPELINES_CREATED_AFTER_PREWARM: u64 = 0;
const MAX_S3_SHAPING_DOUBLE_RASTERS: u64 = 0;
const MAX_S3_GLYPH_RASTERS_IN_FRAME: u64 = DEFAULT_GLYPH_RASTER_BUDGET as u64;
// Lowered to 0 in Stage S5 when Tier-1 animations move into CompositorAnims.
const MAX_BASELINE_ANIM_UI_TURNS: u64 = 24;

#[test]
fn s2_baseline_records_h1_h5_h10_text_hot_path_counters() {
    let _guard = COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_text_hot_path_counters();
    reset_renderer_hot_path_counters();

    let mut engine = TextEngine::new();
    engine.set_deferred_glyph_bitmaps(true);
    let style = TextStyle {
        font_size: 17.5,
        ..TextStyle::default()
    };
    let sample = "안녕하세요 KRui Hot/Cold Frame Pipeline Baseline 한글 문단 0123456789";
    let shaped = engine.shape_styled_text_shared(sample, &style, Some(320.0), 1.0);
    assert!(
        !shaped.glyphs.is_empty(),
        "expected shaped glyphs for Hangul+ASCII sample"
    );

    let rasters_after_shape = text_hot_path_counters().glyph_rasters_in_frame;
    assert!(
        rasters_after_shape > 0,
        "shaping must record real glyph rasters: {rasters_after_shape}"
    );
    let mut deferred_count = 0_usize;
    for g in shaped.glyphs.iter() {
        if g.raster_desc.is_some() {
            deferred_count += 1;
        }
        assert!(krui_text::rasterize_deferred_glyph(g).is_some());
    }
    assert!(deferred_count >= 1, "expected deferred glyphs");

    let text_snap = text_hot_path_counters();
    eprintln!("S3_GATE text: {text_snap:?}");
    assert_eq!(
        text_snap.font_loads_in_frame, MAX_S3_FONT_LOADS_IN_FRAME,
        "font_loads_in_frame must be 0 under FontLoadPolicy::NoLoad: {text_snap:?}"
    );
    assert_eq!(
        text_snap.shaping_double_rasters, MAX_S3_SHAPING_DOUBLE_RASTERS,
        "shaping_double_rasters must be 0 (I14): {text_snap:?}"
    );
    assert_eq!(
        text_snap.glyph_rasters_in_frame, rasters_after_shape,
        "deferred glyph resolve must hit bitmap cache (I14): {text_snap:?}"
    );
    assert!(
        text_snap.glyph_rasters_in_frame <= MAX_S3_GLYPH_RASTERS_IN_FRAME,
        "glyph_rasters_in_frame exceeded budget: {text_snap:?}"
    );
}

#[test]
fn s2_baseline_records_h2_sync_svg_asset_load_counter() {
    let _guard = COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_core_hot_path_counters();

    let mut tree = ViewTree::new();
    let img = tree.create_element_node(None, "img", None, None, ElementRoleFlags::NONE);
    tree.set_inline_style(img, "width: 12px; height: 12px;");
    let uri = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='12' height='12'><rect width='12' height='12' fill='red'/></svg>";
    tree.load_node_image_src_async(img, uri);

    assert!(
        tree.cold_queue_stats().queued >= 1,
        "SVG data URI must enqueue into ColdQueue"
    );
    let (pre_scene, _) = tree.build_paint_scene(64, 64);
    assert!(
        !pre_scene
            .primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::CanvasBatch { .. })),
        "SVG data URI must not synchronously decode on the hot path"
    );
    let cold = tree.run_cold(ColdBudget::idle());
    assert!(cold.decodes_applied >= 1 && cold.needs_frame);
    let (post_scene, _) = tree.build_paint_scene(64, 64);
    assert!(
        post_scene
            .primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::CanvasBatch { .. })),
        "SVG data URI must emit CanvasBatch after run_cold"
    );
}

#[test]
fn s2_baseline_records_h3_and_animation_frame_counters() {
    let _guard = COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_reactive_runtime();
    reset_core_hot_path_counters();
    reset_renderer_hot_path_counters();

    let mut app = CoreApp::new();
    let tx = Signal::new(0.0_f32);
    app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        tree.add_author_stylesheet(
            ".root { width: 320px; height: 240px; } .chip { width: 80px; height: 32px; background-color: rgb(64, 128, 220); backdrop-filter: blur(8px); border-radius: 8px; }",
        );
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(root, &["root"]);
        let chip = tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(chip, &["chip"]);
        tree.bind_paint_eval(
            chip,
            move || tx.get(),
            |p, v| p.transform.translate_x = v,
        );
    });
    let mut tree_cpu = TinySkiaRenderer::new(320, 240, GpuResourceLimits::default());
    let mut commit = FrameCommit::with_capacity(320, 240, Color::TRANSPARENT, 64);
    let mut ts_us: u64 = 0;

    // Warm initial layout once.
    {
        app.resize(Size::new(320.0, 240.0), 1.0);
        app.commit(Timestamp::from_micros(ts_us), &mut commit);
        let _ = tree_cpu.render_scene(&commit.scene);
    }

    reset_core_hot_path_counters();
    reset_renderer_hot_path_counters();

    for i in 0..12_u64 {
        ts_us = ts_us.saturating_add(16_667);
        tx.set((i as f32) * 2.0);
        app.commit(Timestamp::from_micros(ts_us), &mut commit);
        let _ = tree_cpu.render_scene(&commit.scene);
    }

    let core_snap = core_hot_path_counters();
    let ren_snap = renderer_hot_path_counters();
    eprintln!("S3_GATE anim_core: {core_snap:?}");
    eprintln!("S3_GATE anim_renderer_cpu: {ren_snap:?}");
    assert_eq!(
        core_snap.layout_visits, 0,
        "transform animation must execute 0 layout visits"
    );
    assert!(
        core_snap.ui_turns <= MAX_BASELINE_ANIM_UI_TURNS,
        "ui_turns regressed: {core_snap:?}"
    );
    assert_eq!(
        ren_snap.pipelines_created_in_frame, MAX_S3_PIPELINES_CREATED_AFTER_PREWARM,
        "CPU pipelines_created_in_frame must be 0: {ren_snap:?}"
    );

    #[cfg(feature = "desktop")]
    if let Some(mut gpu) = require_wgpu_renderer(320, 240, GpuResourceLimits::default()) {
        gpu.prewarm();
        reset_renderer_hot_path_counters();
        app.commit(Timestamp::from_micros(ts_us + 16_667), &mut commit);
        let _ = gpu.render_scene(&commit.scene);
        let gpu_snap = renderer_hot_path_counters();
        eprintln!("S3_GATE first_blur_gpu_after_prewarm: {gpu_snap:?}");
        assert_eq!(
            gpu_snap.pipelines_created_in_frame, MAX_S3_PIPELINES_CREATED_AFTER_PREWARM,
            "gpu pipelines_created_in_frame must be 0 after prewarm(): {gpu_snap:?}"
        );
    }
}

fn build_600_glyph_scene() -> PaintScene {
    let mut scene = PaintScene::new(480, 400, Color::rgba(14, 18, 24, 255));
    let mut glyphs = Vec::with_capacity(600);
    let mut entries = Vec::with_capacity(600);
    for idx in 0..600_usize {
        let col = (idx % 30) as f32;
        let row = (idx / 30) as f32;
        let key = (idx as u64) + 10_000;
        let shade = 120 + (idx % 120) as u8;
        glyphs.push(PositionedGlyph {
            x: col * 6.0,
            y: row * 6.0,
            width: 4,
            height: 4,
            cache_key: key,
            is_notdef: false,
            is_color: false,
            span_index: 0,
            char_start: 0,
            char_end: 1,
            glyph_color: Some(Color::rgba(shade, 220, 255, 255)),
        });
        entries.push((
            key,
            DecodedGlyphBitmap {
                alpha_mask: Arc::from([255_u8; 16].as_slice()),
                color_rgba: None,
                is_color: false,
            },
        ));
    }
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: 20.0,
        origin_y: 20.0,
        clip: None,
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: Color::WHITE,
        glyphs: Arc::from(glyphs),
        glyph_source: Some(Arc::new(InlineGlyphSource::from_entries(entries))),
    });
    scene
}

fn max_channel_diff(a: &[u8], b: &[u8]) -> u8 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

#[test]
fn s3_i1_budgeted_glyph_paragraph_converges_without_input() {
    let _guard = COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let scene = build_600_glyph_scene();

    let mut reference = TinySkiaRenderer::new(480, 400, GpuResourceLimits::default());
    reference.set_glyph_raster_budget(u32::MAX);
    let _ = reference.render_scene(&scene);
    let ref_px = reference.framebuffer_rgba().expect("ref fb").to_vec();

    let mut cpu = TinySkiaRenderer::new(480, 400, GpuResourceLimits::default());
    cpu.set_glyph_raster_budget(128);
    reset_renderer_hot_path_counters();
    let _ = cpu.render_scene(&scene);
    assert!(cpu.pending_glyphs(), "frame 1 must leave glyphs pending");
    assert_eq!(renderer_hot_path_counters().glyph_rasters_in_frame, 128);

    let mut frames = 1_usize;
    while cpu.pending_glyphs() && frames < 16 {
        reset_renderer_hot_path_counters();
        let _ = cpu.render_scene_damaged(&scene, &[]);
        assert!(renderer_hot_path_counters().glyph_rasters_in_frame <= 128);
        frames += 1;
    }
    assert!(!cpu.pending_glyphs(), "glyphs must finish filling");
    assert_eq!(frames, 5, "ceil(600 / 128) must be 5 frames");
    let cpu_px = cpu.framebuffer_rgba().expect("cpu fb");
    assert_eq!(max_channel_diff(cpu_px, &ref_px), 0);

    #[cfg(feature = "desktop")]
    if let (Some(mut gpu_ref), Some(mut gpu)) = (
        require_wgpu_renderer(480, 400, GpuResourceLimits::default()),
        require_wgpu_renderer(480, 400, GpuResourceLimits::default()),
    ) {
        gpu_ref.set_glyph_raster_budget(u32::MAX);
        let _ = gpu_ref.render_scene(&scene);
        let gpu_ref_px = gpu_ref.framebuffer_rgba().expect("gpu ref fb").to_vec();

        gpu.set_glyph_raster_budget(128);
        reset_renderer_hot_path_counters();
        let _ = gpu.render_scene(&scene);
        assert!(
            gpu.pending_glyphs(),
            "gpu frame 1 must leave glyphs pending"
        );
        assert_eq!(renderer_hot_path_counters().glyph_rasters_in_frame, 128);

        let mut gpu_frames = 1_usize;
        while gpu.pending_glyphs() && gpu_frames < 16 {
            reset_renderer_hot_path_counters();
            let _ = gpu.render_scene_damaged(&scene, &[], &[]);
            assert!(renderer_hot_path_counters().glyph_rasters_in_frame <= 128);
            gpu_frames += 1;
        }
        assert!(!gpu.pending_glyphs(), "gpu glyphs must finish filling");
        assert_eq!(gpu_frames, 5, "gpu ceil(600 / 128) must be 5 frames");
        let gpu_px = gpu.framebuffer_rgba().expect("gpu fb");
        assert_eq!(max_channel_diff(gpu_px, &gpu_ref_px), 0);
    }
}

#[test]
fn s3_i4_cold_queue_eviction_dedup_and_unmounted_discard() {
    let _guard = COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut tree = ViewTree::new();
    let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    let live_svg = tree.create_element_node(Some(root), "img", None, None, ElementRoleFlags::NONE);
    let dead_svg = tree.create_element_node(Some(root), "img", None, None, ElementRoleFlags::NONE);

    let live_uri = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><circle cx='4' cy='4' r='3'/></svg>";
    let dead_uri = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='10' height='10'/></svg>";
    tree.load_node_image_src_async(live_svg, live_uri);
    tree.load_node_image_src_async(dead_svg, dead_uri);
    // Duplicate font request must deduplicate in queue.
    tree.request_cold_font("Nonexistent-ColdQueue-Test-Font", ColdPriority::Prefetch);
    tree.request_cold_font("Nonexistent-ColdQueue-Test-Font", ColdPriority::Visible);
    assert_eq!(tree.cold_queue_stats().queued, 3);

    tree.unmount_batch(&[dead_svg]);
    let out = tree.run_cold(ColdBudget::idle());
    let stats = tree.cold_queue_stats();
    assert_eq!(out.decodes_applied, 1);
    assert!(out.needs_frame);
    assert!(stats.applied >= 1);
    assert!(stats.discarded_stale >= 1);
}

#[test]
fn s3_i4_cold_queue_media_burst_never_evicts_queued_font_family() {
    let _guard = COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut tree = ViewTree::new();
    let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
    tree.request_cold_font("Nonexistent-Protected-Font-A", ColdPriority::Visible);
    for i in 0..260_u32 {
        let img = tree.create_element_node(Some(root), "img", None, None, ElementRoleFlags::NONE);
        let uri = format!(
            "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='{}' height='1'/>",
            i + 1
        );
        tree.load_node_image_src_async(img, &uri);
    }
    let after_media = tree.run_cold(ColdBudget {
        font_loads: 0,
        decode_applies: 260,
        glyph_rasters: 0,
        gpu_upload_bytes: 0,
    });
    assert!(
        after_media.has_pending && tree.cold_queue_stats().queued == 1,
        "media burst must never evict queued FontFamily: {:?}, {after_media:?}",
        tree.cold_queue_stats()
    );
    let after_font = tree.run_cold(ColdBudget {
        font_loads: 1,
        decode_applies: 0,
        glyph_rasters: 0,
        gpu_upload_bytes: 0,
    });
    assert!(!after_font.has_pending && tree.cold_queue_stats().queued == 0);
}

#[test]
fn s3_i6_post_present_small_budget_prevents_cold_starvation() {
    let _guard = COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_reactive_runtime();
    let mut app = CoreApp::new();
    let tx = Signal::new(0.0_f32);
    app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        let img = tree.create_element_node(Some(root), "img", None, None, ElementRoleFlags::NONE);
        let uri = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='6' height='6'><rect width='6' height='6'/></svg>";
        tree.load_node_image_src_async(img, uri);
        tree.bind_paint_eval(
            root,
            move || tx.get(),
            |p, v| p.transform.translate_x = v,
        );
    });

    // Simulate continuous animation frames that never enter Idle; post-present small budget still drains cold work.
    app.resize(Size::new(200.0, 120.0), 1.0);
    tx.set(1.0);
    let mut commit = FrameCommit::default();
    app.commit(Timestamp(16_666_667), &mut commit);
    let cold = app.run_cold(ColdBudget::post_present_small());
    assert_eq!(cold.decodes_applied, 1);
    assert!(cold.needs_frame);
}

#[test]
fn s3_i7_i13_prewarm_and_idle_trim_keep_zero_pipeline_compiles() {
    let _guard = COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(feature = "desktop")]
    {
        let mut gpu = krui_renderer::WgpuRenderer::try_new(320, 240, GpuResourceLimits::default())
            .expect("wgpu adapter required");
        let mut scene = PaintScene::new(320, 240, Color::rgba(20, 24, 32, 255));
        scene.primitives.push(DrawPrimitive::StyledBox {
            rect: krui_style::LayoutRect {
                x: 24.0,
                y: 24.0,
                width: 120.0,
                height: 60.0,
            },
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 0.9,
            background_color: Color::rgba(40, 80, 160, 200),
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [8.0; 4],
            effects: Some(Arc::new(krui_scene::BoxEffects {
                backdrop_blur_px: 8.0,
                ..krui_scene::BoxEffects::default()
            })),
        });
        gpu.prewarm();
        reset_renderer_hot_path_counters();
        let _ = gpu.render_scene(&scene);
        assert_eq!(
            renderer_hot_path_counters().pipelines_created_in_frame,
            0,
            "prewarmed blur render must create 0 pipelines"
        );
        gpu.shared_context().trim_idle_caches();
        reset_renderer_hot_path_counters();
        let _ = gpu.render_scene(&scene);
        assert_eq!(
            renderer_hot_path_counters().pipelines_created_in_frame,
            0,
            "idle trim must preserve prewarmed pipelines (I13)"
        );
    }
    #[cfg(not(feature = "desktop"))]
    {
        let mut cpu = TinySkiaRenderer::new(320, 240, GpuResourceLimits::default());
        let scene = PaintScene::new(320, 240, Color::rgba(20, 24, 32, 255));
        reset_renderer_hot_path_counters();
        let _ = cpu.render_scene(&scene);
        assert_eq!(renderer_hot_path_counters().pipelines_created_in_frame, 0);
    }
}

fn assert_spring_parity_multi_hz() {
    use krui::step_analytical_spring;
    use krui_scene::{AnimCurve, AnimTarget, CompositorAnimSpec, LayerId, evaluate_anim};

    for dt_us in [4_167_u64, 6_944, 16_667, 50_000, 120_000] {
        let spec = CompositorAnimSpec {
            layer_id: LayerId(1),
            target: AnimTarget::TranslateX,
            start_at: Timestamp(0),
            duration_us: 2_000_000,
            from: 0.0,
            to: 200.0,
            curve: AnimCurve::ClosedFormSpring {
                stiffness: 180.0,
                damping: 22.0,
                initial_velocity: 10.0,
            },
        };
        let (scene_val, _) = evaluate_anim(&spec, Timestamp::from_micros(dt_us));
        let (sig_val, _) =
            step_analytical_spring(0.0, 10.0, 200.0, 180.0, 22.0, (dt_us as f64 * 1e-6) as f32);
        assert_eq!(
            scene_val.to_bits(),
            sig_val.to_bits(),
            "evaluate_anim must match step_analytical_spring bit-for-bit at dt_us={dt_us}"
        );
    }
}

fn find_layer_box_tx(scene: &PaintScene, layer_id: krui_scene::LayerId) -> Option<f32> {
    scene
        .primitives
        .iter()
        .zip(scene.prim_layer_ids.iter())
        .find_map(|(p, lid)| match (p, lid) {
            (DrawPrimitive::StyledBox { transform, .. }, Some(id)) if *id == layer_id => {
                Some(transform.tx)
            }
            _ => None,
        })
}

fn click_at(app: &mut CoreApp, x: f32, y: f32, now: Timestamp) {
    drop(app.input(krui::HostInputEvent::PointerButton {
        x,
        y,
        button: krui_ui_types::PointerButton::Primary,
        pressed: true,
        mods: krui_ui_types::Mods::default(),
        now,
    }));
    drop(app.input(krui::HostInputEvent::PointerButton {
        x,
        y,
        button: krui_ui_types::PointerButton::Primary,
        pressed: false,
        mods: krui_ui_types::Mods::default(),
        now,
    }));
}

fn advance_compose_steps(
    cpu: &mut TinySkiaRenderer,
    commit: &FrameCommit,
    steps_us: &[u64],
) -> u64 {
    let mut ts_us = 0_u64;
    for &step_us in steps_us {
        ts_us += step_us;
        let out = cpu.compose_scene_with_anims(
            &commit.scene,
            &commit.layers,
            &commit.anims,
            Timestamp::from_micros(ts_us),
        );
        assert!(out.active_anims, "anims must stay active before 1s");
    }
    ts_us
}

#[test]
fn s5_i2_i12_i15_compositor_anim_zero_turns_bit_exact_and_tap_stop() {
    use krui_scene::{AnimCurve, AnimTarget, CompositorAnimSpec, LayerId, evaluate_anim};

    let _guard = COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_reactive_runtime();
    assert_spring_parity_multi_hz();

    // Verify 0 ui_turns / 0 layout_visits across 60Hz, 144Hz, and 240Hz compose-only frames,
    // moving button hit-test accuracy (I12), and 0.0px inertia tap-stop jump (I2).
    let mut app = CoreApp::new();
    let clicked = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let clicked_c = Arc::clone(&clicked);
    let (btn_id, scroller_id) = app.with_tree_reactive(|tree| {
        tree.set_unstyled(true);
        tree.add_author_stylesheet(
            ".root { width: 400px; height: 240px; }
             .btn { width: 60px; height: 40px; background-color: rgb(64, 160, 240); }
             .scroll { width: 200px; height: 80px; overflow-y: scroll; }
             .tall { width: 180px; height: 400px; }",
        );
        let root = tree.create_element_node(None, "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(root, &["root"]);
        let btn =
            tree.create_element_node(Some(root), "button", None, None, ElementRoleFlags::BUTTON);
        tree.set_element_classes(btn, &["btn"]);
        tree.set_on_click(btn, move || {
            clicked_c.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        let scroller =
            tree.create_element_node(Some(root), "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(scroller, &["scroll"]);
        let tall =
            tree.create_element_node(Some(scroller), "div", None, None, ElementRoleFlags::NONE);
        tree.set_element_classes(tall, &["tall"]);
        (btn, scroller)
    });

    app.resize(Size::new(400.0, 240.0), 1.0);
    let mut commit = FrameCommit::with_capacity(400, 240, Color::TRANSPARENT, 64);
    app.commit(Timestamp(0), &mut commit);

    let btn_spec = CompositorAnimSpec {
        layer_id: LayerId(btn_id.index),
        target: AnimTarget::TranslateX,
        start_at: Timestamp(0),
        duration_us: 1_000_000,
        from: 0.0,
        to: 200.0,
        curve: AnimCurve::Linear,
    };
    let scroll_spec = CompositorAnimSpec {
        layer_id: LayerId(scroller_id.index),
        target: AnimTarget::ScrollY,
        start_at: Timestamp(0),
        duration_us: 1_000_000,
        from: 0.0,
        to: 200.0,
        curve: AnimCurve::Linear,
    };
    app.tree_mut().start_compositor_anim(btn_spec);
    app.tree_mut().start_compositor_anim(scroll_spec);
    app.commit(Timestamp(0), &mut commit);
    assert!(!commit.anims.is_empty());

    let mut cpu = TinySkiaRenderer::new(400, 240, GpuResourceLimits::default());
    reset_core_hot_path_counters();

    let ts_us = advance_compose_steps(&mut cpu, &commit, &[16_667, 6_944, 4_167, 25_000, 447_222]);
    assert_eq!(ts_us, 500_000);
    let core_snap = core_hot_path_counters();
    assert_eq!(
        core_snap.ui_turns, 0,
        "compose-only anims must run 0 ui_turns"
    );
    assert_eq!(
        core_snap.layout_visits, 0,
        "compose-only anims must run 0 layout_visits"
    );

    let t_half = Timestamp::from_micros(500_000);
    app.note_presented(t_half);

    // Double-apply guard: a subsequent full commit mid-animation keeps base tx=0.0,
    // while composing at t_half places it at 100.0 (never 200.0).
    app.invalidate_damage();
    app.commit(t_half, &mut commit);
    let base_btn_tx = find_layer_box_tx(&commit.scene, LayerId(btn_id.index))
        .expect("button primitive must be tagged with its compositor LayerId");
    assert_eq!(
        base_btn_tx, 0.0,
        "commit must not double-bake compositor transform"
    );

    let mut composed = PaintScene::new(400, 240, Color::TRANSPARENT);
    assert!(krui_scene::apply_compositor_anims_to_scene(
        &commit.scene,
        &mut composed,
        &commit.layers,
        &commit.anims,
        t_half,
    ));
    assert_eq!(
        find_layer_box_tx(&composed, LayerId(btn_id.index)),
        Some(100.0)
    );

    let (expected_scroll, _) = evaluate_anim(&scroll_spec, t_half);
    assert_eq!(expected_scroll, 100.0);

    // Clicking live position (x = 100 + 20 = 120, y = 20) hits the moving button (I12).
    click_at(&mut app, 120.0, 20.0, t_half);
    assert_eq!(clicked.load(std::sync::atomic::Ordering::Relaxed), 1);

    // Tap-stop scroll inertia yields 0.0px jump vs presented value (I2).
    assert_eq!(
        app.tree_mut().stop_compositor_scroll_inertia(scroller_id),
        Some((0.0, expected_scroll))
    );
}

#[cfg(feature = "desktop")]
fn require_wgpu_renderer(
    width: u32,
    height: u32,
    limits: GpuResourceLimits,
) -> Option<krui_renderer::WgpuRenderer> {
    if let Some(gpu) = krui_renderer::WgpuRenderer::try_new(width, height, limits) {
        return Some(gpu);
    }
    assert!(
        std::env::var("KRUI_ALLOW_MISSING_WGPU").ok().as_deref() == Some("1"),
        "wgpu adapter required (set KRUI_ALLOW_MISSING_WGPU=1 to opt out)"
    );
    None
}

#[cfg(feature = "desktop")]
#[test]
fn s7_wgpu_fused_damage_zero_redundant_binds_and_gpu_mipmaps() {
    use krui_ui_types::{DamageRect, DecodedImage, ImageSource};

    let _guard = COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut gpu) = require_wgpu_renderer(320, 240, GpuResourceLimits::default()) else {
        assert_eq!(
            std::env::var("KRUI_ALLOW_MISSING_WGPU").ok().as_deref(),
            Some("1")
        );
        return;
    };
    gpu.shared_context().prewarm(gpu.target_format());

    let rects = [
        DamageRect::new(8, 8, 40, 40),
        DamageRect::new(260, 8, 40, 40),
        DamageRect::new(8, 180, 40, 40),
        DamageRect::new(260, 180, 40, 40),
    ];
    let make_scene = |c: Color| {
        let mut s = PaintScene::new(320, 240, Color::rgb(12, 16, 22));
        for r in rects {
            s.primitives.push(DrawPrimitive::StyledBox {
                rect: krui_style::LayoutRect {
                    x: r.x as f32,
                    y: r.y as f32,
                    width: r.width as f32,
                    height: r.height as f32,
                },
                clip: None,
                transform: Affine2::IDENTITY,
                opacity: 1.0,
                background_color: c,
                border_color: Color::TRANSPARENT,
                border_width: 0.0,
                corner_radii: [4.0; 4],
                effects: None,
            });
        }
        s
    };

    let base = make_scene(Color::rgb(40, 80, 160));
    let _ = gpu.render_scene(&base);

    reset_renderer_hot_path_counters();
    let next = make_scene(Color::rgb(220, 90, 50));
    let _ = gpu.render_scene_damaged(&next, &rects, &[]);
    let dmg_snap = renderer_hot_path_counters();
    eprintln!("S7_GATE fused_damage: {dmg_snap:?}");
    assert_eq!(
        dmg_snap.render_passes, 1,
        "4 disjoint damage rects must fuse into 1 RenderPass: {dmg_snap:?}"
    );
    assert!(dmg_snap.draw_calls >= 4, "expected >=4 draws: {dmg_snap:?}");
    assert_eq!(
        dmg_snap.state_binds, 3,
        "fused lean damage rects must bind pipeline+bg1+vbuf once: {dmg_snap:?}"
    );
    assert_eq!(
        dmg_snap.state_bind_cache_hits,
        3 * (dmg_snap.draw_calls - 1),
        "subsequent draws must hit PassStateCache on all 3 state slots: {dmg_snap:?}"
    );
    assert_eq!(
        dmg_snap.pipelines_created_in_frame, 0,
        "pipelines_created_in_frame must be 0 after prewarm: {dmg_snap:?}"
    );

    let img = DecodedImage::from_rgba8(256, 256, vec![160_u8; 256 * 256 * 4]).expect("256x256");
    let mut img_scene = PaintScene::new(320, 240, Color::BLACK);
    img_scene.primitives.push(DrawPrimitive::Image {
        rect: krui_style::LayoutRect {
            x: 16.0,
            y: 16.0,
            width: 128.0,
            height: 128.0,
        },
        clip: None,
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        payload: Arc::new(krui_scene::ImagePayload {
            source: ImageSource::Decoded(img),
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            border_radius: 0.0,
        }),
    });
    reset_renderer_hot_path_counters();
    let _ = gpu.render_scene(&img_scene);
    let img_snap = renderer_hot_path_counters();
    eprintln!("S7_GATE gpu_mipmaps: {img_snap:?}");
    assert_eq!(
        img_snap.gpu_mipmaps_generated, 8,
        "256x256 image must generate 8 GPU mip levels via MipmapBlitter: {img_snap:?}"
    );
    assert_eq!(
        img_snap.pipelines_created_in_frame, 0,
        "mipmap pipeline must be prewarmed: {img_snap:?}"
    );
}
