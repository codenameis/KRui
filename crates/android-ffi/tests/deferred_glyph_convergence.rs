//! Regression test verifying `AndroidSession` drains deferred glyph backlogs on idle frames (I1).

use krui_a11y::AccessTree;
use krui_android_ffi::AndroidSession;
use krui_host_api::{
    FrameCommit, HostEnvPatch, HostInputEvent, HostedApp, ImeOutput, InputOutcome, NextFrame,
    PlatformOutput, PollOutcome,
};
use krui_renderer::{RendererBackend, TinySkiaRenderer};
use krui_scene::{
    DecodedGlyphBitmap, DeferredGlyphSource, DrawPrimitive, GlyphResolve, GpuResourceLimits,
    PaintScene, PositionedGlyph,
};
use krui_style::{Affine2, Color};
use krui_ui_types::{DamageRect, Size, Timestamp, UiWaker};
use std::sync::Arc;

const WIDTH: u32 = 480;
const HEIGHT: u32 = 320;
const COLS: usize = 30;
const ROWS: usize = 20;
const GLYPH_COUNT: usize = COLS * ROWS; // 600 > DEFAULT_GLYPH_RASTER_BUDGET (256)
const GLYPH_SIZE: u32 = 4;
const CELL_PX: f32 = 6.0;
const ORIGIN_OFFSET: f32 = 8.0;

#[derive(Debug)]
struct GridGlyphSource {
    mask: Arc<[u8]>,
}

impl DeferredGlyphSource for GridGlyphSource {
    fn resolve_glyph(&self, _glyph_index: usize, _cache_key: u64) -> GlyphResolve {
        GlyphResolve::Ready(DecodedGlyphBitmap {
            alpha_mask: Arc::clone(&self.mask),
            color_rgba: None,
            is_color: false,
        })
    }
}

fn build_600_glyph_scene() -> PaintScene {
    let mut glyphs = Vec::with_capacity(GLYPH_COUNT);
    for idx in 0..GLYPH_COUNT {
        let col = idx % COLS;
        let row = idx / COLS;
        glyphs.push(PositionedGlyph {
            x: col as f32 * CELL_PX + ORIGIN_OFFSET,
            y: row as f32 * CELL_PX + ORIGIN_OFFSET,
            width: GLYPH_SIZE,
            height: GLYPH_SIZE,
            cache_key: 1_000 + idx as u64,
            is_notdef: false,
            is_color: false,
            span_index: 0,
            char_start: idx as u32,
            char_end: (idx + 1) as u32,
            glyph_color: None,
        });
    }
    let source = Arc::new(GridGlyphSource {
        mask: Arc::from(vec![255_u8; (GLYPH_SIZE * GLYPH_SIZE) as usize]),
    });
    let mut scene = PaintScene::new(WIDTH, HEIGHT, Color::BLACK);
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: 0.0,
        origin_y: 0.0,
        clip: None,
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: Color::WHITE,
        glyphs: Arc::from(glyphs),
        glyph_source: Some(source),
    });
    scene
}

struct StaticGlyphApp {
    scene: PaintScene,
    emitted: bool,
}

impl HostedApp for StaticGlyphApp {
    fn set_waker(&mut self, _waker: Arc<dyn UiWaker>) {}
    fn resize(&mut self, _size: Size, _scale: f32) {}
    fn configure(&mut self, _patch: HostEnvPatch) {}
    fn invalidate_damage(&mut self) {}
    fn trim_idle_memory(&mut self) {}

    fn poll(&mut self, _now: Timestamp) -> PollOutcome {
        PollOutcome::default()
    }

    fn input(&mut self, _event: HostInputEvent) -> InputOutcome {
        InputOutcome::default()
    }

    fn commit(&mut self, _now: Timestamp, slot: &mut FrameCommit) {
        if !self.emitted {
            self.emitted = true;
            slot.scene.copy_from_reusing_capacity(&self.scene);
            slot.damage.rects.clear();
            slot.damage.rects.push(DamageRect::new(0, 0, WIDTH, HEIGHT));
            slot.damage.scroll_shift = None;
            slot.damage.full_repaint = true;
            slot.scene_unchanged = false;
        } else {
            slot.damage.rects.clear();
            slot.damage.scroll_shift = None;
            slot.damage.full_repaint = false;
            slot.scene_unchanged = true;
        }
        slot.next_frame = NextFrame::Idle;
        slot.platform = PlatformOutput::default();
    }

    fn semantics(&mut self) -> AccessTree {
        AccessTree {
            root_id: 1,
            focus_id: 1,
            nodes: Vec::new(),
        }
    }

    fn ime_output(&self) -> ImeOutput {
        ImeOutput::default()
    }
}

fn glyph_center_is_lit(fb: &[u8], idx: usize) -> bool {
    let col = idx % COLS;
    let row = idx / COLS;
    let x = col * 6 + 10;
    let y = row * 6 + 10;
    let off = (y * WIDTH as usize + x) * 4;
    fb[off] > 200 && fb[off + 1] > 200 && fb[off + 2] > 200
}

#[test]
fn android_session_drains_deferred_glyph_backlog_on_idle_frames() {
    let scene = build_600_glyph_scene();
    let app = Box::new(StaticGlyphApp {
        scene: scene.clone(),
        emitted: false,
    });
    let mut session = AndroidSession::with_app(app, WIDTH, HEIGHT, 1.0, false);

    assert!(session.step_frame(1.0 / 60.0));
    assert!(
        session
            .renderer
            .as_ref()
            .expect("renderer")
            .last_damage_summary()
            .did_full_redraw,
        "frame 1 must render the full scene"
    );
    assert!(
        session
            .renderer
            .as_ref()
            .expect("renderer")
            .pending_glyphs(),
        "600 unique glyphs must exceed default 256/frame budget on frame 1"
    );
    assert!(
        session.poll_needs_frame(),
        "poll_needs_frame must stay true while deferred glyphs remain pending"
    );

    let max_partial_area = u64::from(WIDTH) * u64::from(HEIGHT) * 65 / 100;
    // Idle frames 2 and 3 (scene_unchanged = true, zero input) must converge via partial <65% damage.
    assert!(session.step_frame(1.0 / 60.0));
    let f2_dmg = session
        .renderer
        .as_ref()
        .expect("renderer")
        .last_damage_summary();
    assert!(
        !f2_dmg.did_full_redraw
            && f2_dmg.rendered_area_px > 0
            && f2_dmg.rendered_area_px < max_partial_area,
        "frame 2 must drain via partial glyph damage (<65%), got {f2_dmg:?}"
    );
    assert!(
        session
            .renderer
            .as_ref()
            .expect("renderer")
            .pending_glyphs()
    );
    assert!(session.poll_needs_frame());

    assert!(session.step_frame(1.0 / 60.0));
    let f3_dmg = session
        .renderer
        .as_ref()
        .expect("renderer")
        .last_damage_summary();
    assert!(
        !f3_dmg.did_full_redraw
            && f3_dmg.rendered_area_px > 0
            && f3_dmg.rendered_area_px < max_partial_area,
        "frame 3 must drain via partial glyph damage (<65%), got {f3_dmg:?}"
    );
    assert!(
        !session
            .renderer
            .as_ref()
            .expect("renderer")
            .pending_glyphs(),
        "all 600 glyphs must finish rasterizing by frame 3"
    );
    assert!(
        !session.poll_needs_frame(),
        "poll_needs_frame must settle false once backlog finishes"
    );

    let actual_fb = session
        .renderer
        .as_mut()
        .expect("renderer")
        .framebuffer_rgba()
        .expect("rendered fb")
        .to_vec();
    let mut reference = TinySkiaRenderer::new(WIDTH, HEIGHT, GpuResourceLimits::default());
    reference.set_glyph_raster_budget(1024);
    let _ = reference.render_scene(&scene);
    let ref_fb = reference.framebuffer_rgba().expect("ref fb");
    assert_eq!(actual_fb.len(), ref_fb.len());
    for idx in 0..GLYPH_COUNT {
        assert!(
            glyph_center_is_lit(&actual_fb, idx),
            "glyph #{idx} remained blank after idle convergence"
        );
    }
    assert_eq!(actual_fb, ref_fb);
}

struct SurfaceRecreateApp {
    scene: PaintScene,
    step: u32,
    invalidate_calls: Arc<std::sync::atomic::AtomicU32>,
}

impl HostedApp for SurfaceRecreateApp {
    fn set_waker(&mut self, _waker: Arc<dyn UiWaker>) {}
    fn resize(&mut self, _size: Size, _scale: f32) {}
    fn configure(&mut self, _patch: HostEnvPatch) {}
    fn invalidate_damage(&mut self) {
        self.invalidate_calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    fn trim_idle_memory(&mut self) {}
    fn poll(&mut self, _now: Timestamp) -> PollOutcome {
        PollOutcome::default()
    }
    fn input(&mut self, _event: HostInputEvent) -> InputOutcome {
        InputOutcome::default()
    }
    fn commit(&mut self, _now: Timestamp, slot: &mut FrameCommit) {
        self.step += 1;
        slot.scene.copy_from_reusing_capacity(&self.scene);
        slot.anims.clear();
        slot.anims.upsert(krui_scene::CompositorAnimSpec {
            layer_id: krui_scene::LayerId(1),
            target: krui_scene::AnimTarget::TranslateX,
            start_at: Timestamp(0),
            duration_us: 30_000,
            from: 0.0,
            to: 20.0,
            curve: krui_scene::AnimCurve::Linear,
        });
        slot.damage.rects.clear();
        slot.damage.scroll_shift = None;
        if self.step == 3 {
            slot.damage.rects.push(DamageRect::new(10, 10, 24, 24));
            slot.damage.full_repaint = false;
            slot.scene_unchanged = false;
        } else {
            slot.damage.full_repaint = false;
            slot.scene_unchanged = true;
        }
        slot.next_frame = NextFrame::Idle;
        slot.platform = PlatformOutput::default();
    }
    fn semantics(&mut self) -> AccessTree {
        AccessTree {
            root_id: 1,
            focus_id: 1,
            nodes: Vec::new(),
        }
    }
    fn ime_output(&self) -> ImeOutput {
        ImeOutput::default()
    }
}

#[test]
fn surface_recreate_repaints_blank_surface_and_settled_anims_use_partial_damage() {
    let mut scene = PaintScene::new(WIDTH, HEIGHT, Color::rgb(200, 40, 40));
    scene.primitives.push(DrawPrimitive::PopLayer);
    scene.prim_layer_ids.push(Some(krui_scene::LayerId(1)));
    let invalidate_calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let mut session = AndroidSession::with_app(
        Box::new(SurfaceRecreateApp {
            scene,
            step: 0,
            invalidate_calls: Arc::clone(&invalidate_calls),
        }),
        WIDTH,
        HEIGHT,
        1.0,
        false,
    );
    // Step 1 (16ms): active anim compose. Step 2 (36ms): settle frame.
    assert!(session.step_frame(0.016));
    assert!(session.step_frame(0.020));
    // Step 3 (52ms): settled anim remains in commit_slot.anims, small dirty rect must take partial damage.
    assert!(session.step_frame(0.016));
    let f3 = session
        .renderer
        .as_ref()
        .expect("renderer")
        .last_damage_summary();
    assert!(
        !f3.did_full_redraw
            && f3.rendered_area_px > 0
            && f3.rendered_area_px < u64::from(WIDTH) * u64::from(HEIGHT) / 4,
        "settled anim must fall back to partial damage, got {f3:?}"
    );

    assert!(session.on_surface_destroyed());
    assert!(session.on_surface_created(WIDTH, HEIGHT, 1.0));
    assert!(
        invalidate_calls.load(std::sync::atomic::Ordering::Relaxed) >= 1,
        "on_surface_created must invalidate app damage"
    );
    assert!(session.step_frame(0.016));
    let f4 = session
        .renderer
        .as_ref()
        .expect("renderer")
        .last_damage_summary();
    assert!(
        f4.did_full_redraw,
        "recreated blank surface must force full repaint even when scene_unchanged"
    );
    let fb = session
        .renderer
        .as_mut()
        .expect("renderer")
        .framebuffer_rgba()
        .expect("recreated fb");
    let off = (10 * WIDTH as usize + 10) * 4;
    assert!(
        fb[off] > 150 && fb[off + 3] == 255,
        "recreated surface pixel remained blank: {:?}",
        &fb[off..off + 4]
    );
}

#[test]
fn clearing_active_anim_forces_full_settle_repaint() {
    struct ClearAnimApp {
        scene: PaintScene,
        step: u32,
    }
    impl HostedApp for ClearAnimApp {
        fn set_waker(&mut self, _waker: Arc<dyn UiWaker>) {}
        fn resize(&mut self, _size: Size, _scale: f32) {}
        fn configure(&mut self, _patch: HostEnvPatch) {}
        fn invalidate_damage(&mut self) {}
        fn trim_idle_memory(&mut self) {}
        fn poll(&mut self, _now: Timestamp) -> PollOutcome {
            PollOutcome::default()
        }
        fn input(&mut self, _event: HostInputEvent) -> InputOutcome {
            InputOutcome::default()
        }
        fn commit(&mut self, _now: Timestamp, slot: &mut FrameCommit) {
            self.step += 1;
            slot.scene.copy_from_reusing_capacity(&self.scene);
            slot.anims.clear();
            if self.step == 1 {
                slot.anims.upsert(krui_scene::CompositorAnimSpec {
                    layer_id: krui_scene::LayerId(1),
                    target: krui_scene::AnimTarget::TranslateX,
                    start_at: Timestamp(0),
                    duration_us: 5_000_000,
                    from: 0.0,
                    to: 100.0,
                    curve: krui_scene::AnimCurve::Linear,
                });
            }
            slot.damage.rects.clear();
            slot.damage.scroll_shift = None;
            slot.damage.full_repaint = false;
            slot.scene_unchanged = self.step > 1;
            slot.next_frame = NextFrame::Idle;
            slot.platform = PlatformOutput::default();
        }
        fn semantics(&mut self) -> AccessTree {
            AccessTree {
                root_id: 1,
                focus_id: 1,
                nodes: Vec::new(),
            }
        }
        fn ime_output(&self) -> ImeOutput {
            ImeOutput::default()
        }
    }
    let mut scene = PaintScene::new(WIDTH, HEIGHT, Color::BLACK);
    scene.primitives.push(DrawPrimitive::PopLayer);
    scene.prim_layer_ids.push(Some(krui_scene::LayerId(1)));
    let mut session = AndroidSession::with_app(
        Box::new(ClearAnimApp { scene, step: 0 }),
        WIDTH,
        HEIGHT,
        1.0,
        false,
    );
    assert!(session.step_frame(0.016));
    assert!(session.step_frame(0.016));
    let f2 = session
        .renderer
        .as_ref()
        .expect("renderer")
        .last_damage_summary();
    assert!(
        f2.did_full_redraw,
        "clearing active anim must force full settle repaint, got {f2:?}"
    );
}

#[test]
fn android_anim_compose_records_presented_timestamp_for_subsequent_touch() {
    use std::sync::Mutex;

    struct AnimTimestampApp {
        scene: PaintScene,
        presented: Arc<Mutex<Vec<Timestamp>>>,
    }
    impl HostedApp for AnimTimestampApp {
        fn set_waker(&mut self, _waker: Arc<dyn UiWaker>) {}
        fn resize(&mut self, _size: Size, _scale: f32) {}
        fn configure(&mut self, _patch: HostEnvPatch) {}
        fn invalidate_damage(&mut self) {}
        fn trim_idle_memory(&mut self) {}
        fn poll(&mut self, _now: Timestamp) -> PollOutcome {
            PollOutcome::default()
        }
        fn note_presented(&mut self, at: Timestamp) {
            if let Ok(mut log) = self.presented.lock() {
                log.push(at);
            }
        }
        fn input(&mut self, _event: HostInputEvent) -> InputOutcome {
            InputOutcome::default()
        }
        fn commit(&mut self, _now: Timestamp, slot: &mut FrameCommit) {
            slot.scene.copy_from_reusing_capacity(&self.scene);
            slot.anims.clear();
            slot.anims.upsert(krui_scene::CompositorAnimSpec {
                layer_id: krui_scene::LayerId(1),
                target: krui_scene::AnimTarget::TranslateX,
                start_at: Timestamp(0),
                duration_us: 5_000_000,
                from: 0.0,
                to: 100.0,
                curve: krui_scene::AnimCurve::Linear,
            });
            slot.damage.rects.clear();
            slot.damage.scroll_shift = None;
            slot.damage.full_repaint = false;
            slot.scene_unchanged = false;
            slot.next_frame = NextFrame::Idle;
            slot.platform = PlatformOutput::default();
        }
        fn semantics(&mut self) -> AccessTree {
            AccessTree {
                root_id: 1,
                focus_id: 1,
                nodes: Vec::new(),
            }
        }
        fn ime_output(&self) -> ImeOutput {
            ImeOutput::default()
        }
    }

    let presented = Arc::new(Mutex::new(Vec::new()));
    let mut scene = PaintScene::new(WIDTH, HEIGHT, Color::BLACK);
    scene.primitives.push(DrawPrimitive::PopLayer);
    scene.prim_layer_ids.push(Some(krui_scene::LayerId(1)));
    let mut session = AndroidSession::with_app(
        Box::new(AnimTimestampApp {
            scene,
            presented: Arc::clone(&presented),
        }),
        WIDTH,
        HEIGHT,
        1.0,
        false,
    );

    assert!(session.step_frame(0.05));
    let after_step = presented.lock().expect("lock").clone();
    assert_eq!(after_step, vec![Timestamp::from_micros(50_000)]);

    let _ = session.on_touch(1, 0, 50.0, 50.0, 0.0);
    let after_touch = presented.lock().expect("lock").clone();
    assert_eq!(
        after_touch,
        vec![
            Timestamp::from_micros(50_000),
            Timestamp::from_micros(50_000),
        ]
    );
}

#[test]
fn android_anim_compose_refreshes_ime_anchor_after_note_presented() {
    use std::sync::Mutex;

    struct ImeAnchorApp {
        scene: PaintScene,
        presented_at: Arc<Mutex<Timestamp>>,
    }
    impl ImeAnchorApp {
        fn ime_at(&self, ts: Timestamp) -> ImeOutput {
            ImeOutput {
                show_keyboard: true,
                cursor_area: Some(krui_style::LayoutRect {
                    x: (ts.as_micros() as f32) * 0.001,
                    y: 10.0,
                    width: 2.0,
                    height: 16.0,
                }),
                ..ImeOutput::default()
            }
        }
    }
    impl HostedApp for ImeAnchorApp {
        fn set_waker(&mut self, _waker: Arc<dyn UiWaker>) {}
        fn resize(&mut self, _size: Size, _scale: f32) {}
        fn configure(&mut self, _patch: HostEnvPatch) {}
        fn invalidate_damage(&mut self) {}
        fn trim_idle_memory(&mut self) {}
        fn poll(&mut self, _now: Timestamp) -> PollOutcome {
            PollOutcome::default()
        }
        fn note_presented(&mut self, at: Timestamp) {
            if let Ok(mut guard) = self.presented_at.lock() {
                *guard = at;
            }
        }
        fn input(&mut self, _event: HostInputEvent) -> InputOutcome {
            InputOutcome::default()
        }
        fn commit(&mut self, _now: Timestamp, slot: &mut FrameCommit) {
            let stale_ts = *self.presented_at.lock().expect("lock");
            slot.scene.copy_from_reusing_capacity(&self.scene);
            slot.anims.clear();
            slot.anims.upsert(krui_scene::CompositorAnimSpec {
                layer_id: krui_scene::LayerId(1),
                target: krui_scene::AnimTarget::TranslateX,
                start_at: Timestamp(0),
                duration_us: 5_000_000,
                from: 0.0,
                to: 100.0,
                curve: krui_scene::AnimCurve::Linear,
            });
            slot.damage.rects.clear();
            slot.damage.scroll_shift = None;
            slot.damage.full_repaint = false;
            slot.scene_unchanged = false;
            slot.next_frame = NextFrame::Idle;
            slot.platform = PlatformOutput {
                ime: self.ime_at(stale_ts),
                ..PlatformOutput::default()
            };
        }
        fn semantics(&mut self) -> AccessTree {
            AccessTree {
                root_id: 1,
                focus_id: 1,
                nodes: Vec::new(),
            }
        }
        fn ime_output(&self) -> ImeOutput {
            let ts = *self.presented_at.lock().expect("lock");
            self.ime_at(ts)
        }
    }

    let mut scene = PaintScene::new(WIDTH, HEIGHT, Color::BLACK);
    scene.primitives.push(DrawPrimitive::PopLayer);
    scene.prim_layer_ids.push(Some(krui_scene::LayerId(1)));
    let mut session = AndroidSession::with_app(
        Box::new(ImeAnchorApp {
            scene,
            presented_at: Arc::new(Mutex::new(Timestamp(0))),
        }),
        WIDTH,
        HEIGHT,
        1.0,
        false,
    );
    assert!(session.step_frame(0.05));
    assert!(
        (session.ime_host.caret_rect.x - 50.0).abs() < 1e-3,
        "expected fresh post-note_presented caret_rect.x=50.0, got {}",
        session.ime_host.caret_rect.x
    );
}

#[test]
fn android_poll_needs_frame_is_false_when_active_anims_have_no_tagged_layers() {
    struct UntaggedAnimApp;
    impl HostedApp for UntaggedAnimApp {
        fn set_waker(&mut self, _waker: Arc<dyn UiWaker>) {}
        fn resize(&mut self, _size: Size, _scale: f32) {}
        fn configure(&mut self, _patch: HostEnvPatch) {}
        fn invalidate_damage(&mut self) {}
        fn trim_idle_memory(&mut self) {}
        fn poll(&mut self, _now: Timestamp) -> PollOutcome {
            PollOutcome::default()
        }
        fn input(&mut self, _event: HostInputEvent) -> InputOutcome {
            InputOutcome::default()
        }
        fn commit(&mut self, _now: Timestamp, slot: &mut FrameCommit) {
            slot.scene.width = WIDTH;
            slot.scene.height = HEIGHT;
            slot.scene.primitives.clear();
            slot.scene.prim_layer_ids.clear();
            slot.anims.clear();
            slot.anims.upsert(krui_scene::CompositorAnimSpec {
                layer_id: krui_scene::LayerId(1),
                target: krui_scene::AnimTarget::TranslateX,
                start_at: Timestamp(0),
                duration_us: 5_000_000,
                from: 0.0,
                to: 100.0,
                curve: krui_scene::AnimCurve::Linear,
            });
            slot.damage.rects.clear();
            slot.damage.scroll_shift = None;
            slot.damage.full_repaint = false;
            slot.scene_unchanged = false;
            slot.next_frame = NextFrame::Idle;
            slot.platform = PlatformOutput::default();
        }
        fn semantics(&mut self) -> AccessTree {
            AccessTree {
                root_id: 1,
                focus_id: 1,
                nodes: Vec::new(),
            }
        }
        fn ime_output(&self) -> ImeOutput {
            ImeOutput::default()
        }
    }

    let mut session =
        AndroidSession::with_app(Box::new(UntaggedAnimApp), WIDTH, HEIGHT, 1.0, false);
    assert!(session.step_frame(0.016));
    assert!(
        !session.poll_needs_frame(),
        "untagged active anim must not keep poll_needs_frame spinning"
    );
}

#[test]
fn android_surface_resize_forces_full_repaint_even_when_scene_unchanged() {
    let mut scene = PaintScene::new(WIDTH, HEIGHT, Color::rgb(40, 120, 200));
    scene.primitives.push(DrawPrimitive::PopLayer);
    scene.prim_layer_ids.push(Some(krui_scene::LayerId(1)));
    let invalidate_calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let mut session = AndroidSession::with_app(
        Box::new(SurfaceRecreateApp {
            scene,
            step: 0,
            invalidate_calls,
        }),
        WIDTH,
        HEIGHT,
        1.0,
        false,
    );
    assert!(session.step_frame(0.016));
    assert!(session.step_frame(0.020));
    assert!(session.on_surface_resized(640, 480, 1.0));
    assert!(session.step_frame(0.016));
    let dmg = session
        .renderer
        .as_ref()
        .expect("renderer")
        .last_damage_summary();
    assert!(
        dmg.did_full_redraw,
        "surface resize must force full repaint even when scene_unchanged, got {dmg:?}"
    );
}
