//! Regression test verifying `KioskAppHost` drains deferred glyph backlogs on idle frames (I1).

use krui_a11y::AccessTree;
use krui_host_api::{
    FrameCommit, HostEnvPatch, HostInputEvent, HostedApp, ImeOutput, InputOutcome, NextFrame,
    PlatformOutput, PollOutcome,
};
use krui_kms::{DrmPixelFormat, DrmPresentSink, KioskAppHost, KioskHostConfig};
use krui_scene::{
    DecodedGlyphBitmap, DeferredGlyphSource, DrawPrimitive, GlyphResolve, PaintScene,
    PositionedGlyph,
};
use krui_style::{Affine2, Color};
use krui_ui_types::{DamageRect, Size, Timestamp, UiWaker};
use std::sync::{Arc, Mutex};

const WIDTH: u32 = 480;
const HEIGHT: u32 = 320;
const COLS: usize = 30;
const ROWS: usize = 20;
const GLYPH_COUNT: usize = COLS * ROWS;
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
            cache_key: 2_000 + idx as u64,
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

struct RecordingRgb565Sink {
    fb: Arc<Mutex<Vec<u16>>>,
    rects: Arc<Mutex<Vec<DamageRect>>>,
}

impl DrmPresentSink for RecordingRgb565Sink {
    fn commit_damage(
        &mut self,
        rect: DamageRect,
        _format: DrmPixelFormat,
        encoded_rect_bytes: &[u8],
    ) -> Result<(), String> {
        self.rects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(rect);
        let mut fb = self.fb.lock().unwrap_or_else(|e| e.into_inner());
        let rw = rect.width as usize;
        for row in 0..rect.height as usize {
            let y = rect.y as usize + row;
            if y >= HEIGHT as usize {
                break;
            }
            for col in 0..rw {
                let x = rect.x as usize + col;
                if x >= WIDTH as usize {
                    break;
                }
                let src = (row * rw + col) * 2;
                if src + 1 < encoded_rect_bytes.len() {
                    fb[y * WIDTH as usize + x] =
                        u16::from_le_bytes([encoded_rect_bytes[src], encoded_rect_bytes[src + 1]]);
                }
            }
        }
        Ok(())
    }
}

fn glyph_center_is_lit(fb: &[u16], idx: usize) -> bool {
    let col = idx % COLS;
    let row = idx / COLS;
    let x = col * 6 + 10;
    let y = row * 6 + 10;
    let px = fb[y * WIDTH as usize + x];
    let r = (px >> 11) & 0x1f;
    let g = (px >> 5) & 0x3f;
    let b = px & 0x1f;
    r > 20 && g > 40 && b > 20
}

#[test]
fn kiosk_host_drains_deferred_glyph_backlog_and_flushes_to_idle() {
    let fb = Arc::new(Mutex::new(vec![0_u16; (WIDTH * HEIGHT) as usize]));
    let rects = Arc::new(Mutex::new(Vec::new()));
    let sink = RecordingRgb565Sink {
        fb: Arc::clone(&fb),
        rects: Arc::clone(&rects),
    };
    let app = StaticGlyphApp {
        scene: build_600_glyph_scene(),
        emitted: false,
    };
    let cfg = KioskHostConfig {
        width: WIDTH,
        height: HEIGHT,
        ..KioskHostConfig::default()
    };
    let mut host = KioskAppHost::new(app, sink, cfg).expect("kiosk host");

    let f1 = host.render_and_submit();
    assert!(f1.flush_seq > 0 && f1.commit_count > 0);
    let _ = host.wait_flushed(f1.flush_seq);
    assert!(
        host.pending_glyphs(),
        "600 unique glyphs must leave backlog pending after frame 1"
    );

    let max_partial_area = u64::from(WIDTH) * u64::from(HEIGHT) * 65 / 100;
    rects.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let f2 = host.render_and_submit();
    assert!(f2.flush_seq > 0 && f2.commit_count > 0);
    let _ = host.wait_flushed(f2.flush_seq);
    let f2_area: u64 = rects
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|r| r.area())
        .sum();
    assert!(
        f2_area > 0 && f2_area < max_partial_area,
        "frame 2 must take partial glyph damage (<65%), got {f2_area} px^2"
    );
    assert!(host.pending_glyphs());

    rects.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let f3 = host.render_and_submit();
    assert!(f3.flush_seq > 0 && f3.commit_count > 0);
    let _ = host.wait_flushed(f3.flush_seq);
    let f3_area: u64 = rects
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|r| r.area())
        .sum();
    assert!(
        f3_area > 0 && f3_area < max_partial_area,
        "frame 3 must take partial glyph damage (<65%), got {f3_area} px^2"
    );
    assert!(
        !host.pending_glyphs(),
        "idle backlog must converge within 3 frames"
    );

    let f4 = host.render_and_submit();
    assert_eq!(f4.flush_seq, 0);
    assert_eq!(f4.commit_count, 0);

    let pixels = fb.lock().unwrap_or_else(|e| e.into_inner());
    assert!(glyph_center_is_lit(&pixels, 0), "glyph #0 missing");
    assert!(glyph_center_is_lit(&pixels, 599), "glyph #599 missing");
    for idx in 0..GLYPH_COUNT {
        assert!(
            glyph_center_is_lit(&pixels, idx),
            "glyph #{idx} remained blank in DRM framebuffer"
        );
    }
}

struct SettledAnimApp {
    scene: PaintScene,
    step: u32,
    note_presented_calls: Arc<std::sync::atomic::AtomicU32>,
}

impl HostedApp for SettledAnimApp {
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
    fn note_presented(&mut self, _at: Timestamp) {
        self.note_presented_calls
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }
    fn commit(&mut self, _now: Timestamp, slot: &mut FrameCommit) {
        self.step += 1;
        slot.scene.copy_from_reusing_capacity(&self.scene);
        slot.anims.clear();
        slot.anims.upsert(krui_scene::CompositorAnimSpec {
            layer_id: krui_scene::LayerId(1),
            target: krui_scene::AnimTarget::TranslateX,
            start_at: Timestamp(0),
            duration_us: 0,
            from: 0.0,
            to: 10.0,
            curve: krui_scene::AnimCurve::Linear,
        });
        slot.damage.rects.clear();
        slot.damage.scroll_shift = None;
        slot.damage.full_repaint = false;
        if self.step == 2 {
            slot.damage.rects.push(DamageRect::new(10, 10, 24, 24));
            slot.scene_unchanged = false;
        } else {
            slot.scene_unchanged = self.step > 1;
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
fn settled_anim_uses_partial_damage_and_unsubmitted_frame_skips_note_presented() {
    let fb = Arc::new(Mutex::new(vec![0_u16; (WIDTH * HEIGHT) as usize]));
    let rects = Arc::new(Mutex::new(Vec::new()));
    let note_calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let mut scene = PaintScene::new(WIDTH, HEIGHT, Color::BLACK);
    scene.primitives.push(DrawPrimitive::PopLayer);
    scene.prim_layer_ids.push(Some(krui_scene::LayerId(1)));
    let mut host = KioskAppHost::new(
        SettledAnimApp {
            scene,
            step: 0,
            note_presented_calls: Arc::clone(&note_calls),
        },
        RecordingRgb565Sink {
            fb,
            rects: Arc::clone(&rects),
        },
        KioskHostConfig {
            width: WIDTH,
            height: HEIGHT,
            ..KioskHostConfig::default()
        },
    )
    .expect("kiosk host");

    let f1 = host.render_and_submit();
    assert!(f1.flush_seq > 0);
    let _ = host.wait_flushed(f1.flush_seq);
    assert_eq!(note_calls.load(std::sync::atomic::Ordering::Acquire), 1);

    rects.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let f2 = host.render_and_submit();
    assert!(f2.flush_seq > 0);
    let _ = host.wait_flushed(f2.flush_seq);
    let f2_area: u64 = rects
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|r| r.area())
        .sum();
    assert!(
        f2_area > 0 && f2_area < u64::from(WIDTH) * u64::from(HEIGHT) / 4,
        "settled anim must commit partial damage (<25%), got {f2_area} px^2"
    );
    assert_eq!(note_calls.load(std::sync::atomic::Ordering::Acquire), 2);

    let f3 = host.render_and_submit();
    assert_eq!(f3.flush_seq, 0);
    assert_eq!(note_calls.load(std::sync::atomic::Ordering::Acquire), 2);
}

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

#[test]
fn clearing_active_anim_on_settle_frame_forces_full_repaint_and_clears_active_flag() {
    let fb = Arc::new(Mutex::new(vec![0_u16; (WIDTH * HEIGHT) as usize]));
    let rects = Arc::new(Mutex::new(Vec::new()));
    let mut scene = PaintScene::new(WIDTH, HEIGHT, Color::BLACK);
    scene.primitives.push(DrawPrimitive::PopLayer);
    scene.prim_layer_ids.push(Some(krui_scene::LayerId(1)));
    let mut host = KioskAppHost::new(
        ClearAnimApp { scene, step: 0 },
        RecordingRgb565Sink {
            fb,
            rects: Arc::clone(&rects),
        },
        KioskHostConfig {
            width: WIDTH,
            height: HEIGHT,
            ..KioskHostConfig::default()
        },
    )
    .expect("kiosk host");

    let f1 = host.render_and_submit();
    assert!(f1.flush_seq > 0);
    let _ = host.wait_flushed(f1.flush_seq);

    rects.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let f2 = host.render_and_submit();
    assert!(
        f2.flush_seq > 0,
        "cleared active anim must force settle commit"
    );
    let _ = host.wait_flushed(f2.flush_seq);
    let f2_area: u64 = rects
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|r| r.area())
        .sum();
    assert_eq!(f2_area, u64::from(WIDTH) * u64::from(HEIGHT));

    let f3 = host.render_and_submit();
    assert_eq!(f3.flush_seq, 0, "subsequent frame must return to idle");
}

struct RecordingPresentedApp {
    scene: PaintScene,
    step: u32,
    last_noted: Arc<Mutex<Option<Timestamp>>>,
    last_commit_ts: Arc<Mutex<Option<Timestamp>>>,
}

impl HostedApp for RecordingPresentedApp {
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
    fn note_presented(&mut self, at: Timestamp) {
        *self.last_noted.lock().unwrap_or_else(|e| e.into_inner()) = Some(at);
    }
    fn commit(&mut self, now: Timestamp, slot: &mut FrameCommit) {
        self.step += 1;
        *self
            .last_commit_ts
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(now);
        slot.scene.copy_from_reusing_capacity(&self.scene);
        slot.damage.rects.clear();
        slot.damage.scroll_shift = None;
        slot.damage.full_repaint = self.step == 1;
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

#[test]
fn evdev_after_unpresented_frame_notes_last_presented_timestamp() {
    let fb = Arc::new(Mutex::new(vec![0_u16; (WIDTH * HEIGHT) as usize]));
    let rects = Arc::new(Mutex::new(Vec::new()));
    let last_noted = Arc::new(Mutex::new(None));
    let last_commit_ts = Arc::new(Mutex::new(None));
    let mut host = KioskAppHost::new(
        RecordingPresentedApp {
            scene: PaintScene::new(WIDTH, HEIGHT, Color::BLACK),
            step: 0,
            last_noted: Arc::clone(&last_noted),
            last_commit_ts: Arc::clone(&last_commit_ts),
        },
        RecordingRgb565Sink { fb, rects },
        KioskHostConfig {
            width: WIDTH,
            height: HEIGHT,
            ..KioskHostConfig::default()
        },
    )
    .expect("kiosk host");

    let f1 = host.render_and_submit();
    assert!(f1.flush_seq > 0);
    let _ = host.wait_flushed(f1.flush_seq);
    let presented_ts = last_noted
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .expect("f1 presented ts");

    let gate = std::time::Instant::now();
    while gate.elapsed() < std::time::Duration::from_millis(2) {
        std::hint::spin_loop();
    }
    let f2 = host.render_and_submit();
    assert_eq!(f2.flush_seq, 0);
    let f2_commit_ts = last_commit_ts
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .expect("f2 commit ts");
    assert!(f2_commit_ts > presented_ts);

    let _ = host.dispatch_evdev(
        krui_kms::EvdevInputEvent::TouchDown {
            slot: 0,
            raw_x: 10.0,
            raw_y: 10.0,
        },
        &[],
        None,
    );
    let evdev_ts = last_noted
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .expect("evdev ts");
    assert_eq!(evdev_ts, presented_ts);
}
