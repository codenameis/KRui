//! End-to-end Linux DRM DumbBuffer + `evdev` kiosk host (`KioskAppHost`).

use crate::commit_planner::{UNION_BLOAT_SPLIT_RATIO_X10, plan_dirtyfb_commits};
use crate::drm_sink::{DrmPixelFormat, DrmPresentSink};
use crate::evdev_input::{EvdevInputEvent, KioskInputRouter};
use crate::flush_worker::{FlushWorker, FlushWorkerStats};
use krui_a11y::AccessTree;
use krui_host_api::{ColdBudget, FrameCommit, HostEnvPatch, HostedApp};
use krui_renderer::{RendererBackend, TinySkiaRenderer};
use krui_scene::{FrameRenderStats, GpuResourceLimits};
use krui_ui_types::{
    ColorDepthBits, DamageRect, DamageTrackingMode, DisplayShape, RootProfileAttrs, TierProfile,
};
use krui_ui_types::{FocusableCandidate, NodeId, Size, Timestamp};
use std::time::Instant;

/// Stage-by-stage kiosk cold-start timing telemetry (microseconds).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BootStageTimings {
    pub host_init_us: u64,
    pub first_layout_us: u64,
    pub first_render_us: u64,
    pub first_flush_us: u64,
}

/// Configuration for [`KioskAppHost`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KioskHostConfig {
    pub width: u32,
    pub height: u32,
    pub format: DrmPixelFormat,
    pub split_ratio_x10: u64,
    pub hangul_enabled: bool,
    pub reduced_motion: bool,
}

impl Default for KioskHostConfig {
    fn default() -> Self {
        Self {
            width: 480,
            height: 320,
            format: DrmPixelFormat::Rgb565,
            split_ratio_x10: UNION_BLOAT_SPLIT_RATIO_X10,
            hangul_enabled: true,
            reduced_motion: false,
        }
    }
}

/// Per-frame output returned by [`KioskAppHost::render_and_submit`].
#[derive(Clone, Debug, PartialEq)]
pub struct KioskFrameReport {
    pub flush_seq: u64,
    pub did_relayout: bool,
    pub damage_rect_count: usize,
    pub commit_count: usize,
    pub stats: FrameRenderStats,
}

enum KioskRenderMode {
    CompositorAnim,
    Damaged,
    Full,
}

/// Self-contained embedded kiosk host pairing any [`HostedApp`] with `TinySkiaRenderer`,
/// partial `DamageTracker`, `hx8357d` `DIRTYFB` commit planning, and background `FlushWorker`.
pub struct KioskAppHost<A: HostedApp> {
    app: A,
    renderer: TinySkiaRenderer,
    worker: FlushWorker,
    input: KioskInputRouter,
    config: KioskHostConfig,
    timings: BootStageTimings,
    commit_slot: FrameCommit,
    first_frame_done: bool,
    had_active_anims: bool,
    elapsed_us: u64,
    last_presented_at: Timestamp,
    last_render_instant: Option<Instant>,
}

impl<A: HostedApp> KioskAppHost<A> {
    /// Initializes `CpuKiosk` profile attributes, `BoundingRects` damage tracking, and the
    /// background DRM flush worker around any [`HostedApp`].
    pub fn new<S>(mut app: A, sink: S, mut config: KioskHostConfig) -> std::io::Result<Self>
    where
        S: DrmPresentSink + Send + 'static,
    {
        config.width = config.width.max(1);
        config.height = config.height.max(1);
        let init_start = Instant::now();
        app.resize(
            Size {
                width: config.width as f32,
                height: config.height as f32,
            },
            1.0,
        );
        app.configure(HostEnvPatch {
            root_profile: Some(RootProfileAttrs {
                tier: TierProfile::CpuKiosk,
                shape: DisplayShape::Rectangular,
                color_depth: match config.format {
                    DrmPixelFormat::Rgb565 => ColorDepthBits::Bpp16Rgb565,
                    DrmPixelFormat::Xrgb8888 => ColorDepthBits::Bpp24OrMore,
                },
                reduced_motion: config.reduced_motion,
            }),
            damage_mode: Some(DamageTrackingMode::BoundingRects {
                split_area_ratio_x10: config.split_ratio_x10.min(u16::MAX as u64) as u16,
                max_rects_per_commit: 8,
            }),
            ..HostEnvPatch::default()
        });
        let renderer =
            TinySkiaRenderer::new(config.width, config.height, GpuResourceLimits::default());
        let worker = FlushWorker::spawn(sink, config.format)?;
        let mut input = KioskInputRouter::default();
        input.set_hangul_enabled(config.hangul_enabled, &mut app);
        let timings = BootStageTimings {
            host_init_us: init_start.elapsed().as_micros() as u64,
            ..Default::default()
        };
        Ok(Self {
            app,
            renderer,
            worker,
            input,
            config,
            timings,
            commit_slot: FrameCommit::with_capacity(
                config.width,
                config.height,
                krui_style::Color::TRANSPARENT,
                256,
            ),
            first_frame_done: false,
            had_active_anims: false,
            elapsed_us: 0,
            last_presented_at: Timestamp::default(),
            last_render_instant: None,
        })
    }

    /// Evaluates layout/paint if dirty, rasterizes only damaged sub-rects, plans `DIRTYFB`
    /// commits, and hands off encoding/SPI transfer to [`FlushWorker`] without blocking UI work.
    pub fn render_and_submit(&mut self) -> KioskFrameReport {
        let now = Instant::now();
        let dt_us = self
            .last_render_instant
            .replace(now)
            .map_or(0, |prev| (now - prev).as_micros().min(100_000) as u64);
        self.elapsed_us = self.elapsed_us.saturating_add(dt_us);
        let layout_t0 = Instant::now();
        let now_ts = Timestamp::from_micros(self.elapsed_us);
        self.app.commit(now_ts, &mut self.commit_slot);
        let layout_us = layout_t0.elapsed().as_micros() as u64;
        let has_tagged_anims =
            !self.commit_slot.anims.is_empty() && !self.commit_slot.scene.prim_layer_ids.is_empty();
        let active_anims = has_tagged_anims && self.commit_slot.anims.has_active(now_ts);
        let use_anim_compose = has_tagged_anims && (active_anims || self.had_active_anims);
        let dirty_rect_count = self.commit_slot.damage.rects.len();
        let settling_cleared_anim = self.had_active_anims && !has_tagged_anims;
        let force_full =
            self.commit_slot.damage.full_repaint || !self.first_frame_done || settling_cleared_anim;
        let shifts_empty = self.commit_slot.damage.scroll_shift.is_none();
        let pending_glyphs = self.renderer.pending_glyphs();
        if !force_full
            && !use_anim_compose
            && !pending_glyphs
            && (self.commit_slot.scene_unchanged || (dirty_rect_count == 0 && shifts_empty))
        {
            if self.first_frame_done {
                let _ = self.app.run_cold(ColdBudget::post_present_small());
            }
            return KioskFrameReport {
                flush_seq: 0,
                did_relayout: self.commit_slot.did_relayout,
                damage_rect_count: 0,
                commit_count: 0,
                stats: FrameRenderStats::default(),
            };
        }

        let render_mode = if use_anim_compose {
            KioskRenderMode::CompositorAnim
        } else if force_full {
            KioskRenderMode::Full
        } else {
            KioskRenderMode::Damaged
        };
        let render_t0 = Instant::now();
        let (stats, plan) = self.render_and_plan_frame(now_ts, render_mode);
        let render_us = render_t0.elapsed().as_micros() as u64;

        let flush_seq = if let Some(rgba8) = self.renderer.framebuffer_rgba() {
            self.worker
                .submit_frame(rgba8, self.config.width, self.config.height, &plan.commits)
        } else {
            0
        };
        if flush_seq > 0 {
            self.last_presented_at = now_ts;
            self.app.note_presented(now_ts);
        }

        let was_first_done = self.first_frame_done;
        if !self.first_frame_done {
            self.first_frame_done = true;
            self.timings.first_layout_us = layout_us;
            self.timings.first_render_us = render_us;
        }
        // [Perf Why]: Defer cold-lane application until after the first frame (<= 120ms warm boot).
        if was_first_done {
            let _ = self.app.run_cold(ColdBudget::post_present_small());
        }
        KioskFrameReport {
            flush_seq,
            did_relayout: self.commit_slot.did_relayout,
            damage_rect_count: dirty_rect_count,
            commit_count: plan.commits.len(),
            stats,
        }
    }

    fn render_and_plan_frame(
        &mut self,
        now_ts: Timestamp,
        mode: KioskRenderMode,
    ) -> (FrameRenderStats, crate::commit_planner::DrmCommitPlan) {
        let full_rect = [DamageRect::new(0, 0, self.config.width, self.config.height)];
        let force_full = matches!(
            mode,
            KioskRenderMode::CompositorAnim | KioskRenderMode::Full
        );
        let shifts = if force_full || self.commit_slot.scene_unchanged {
            &[][..]
        } else {
            self.commit_slot.damage.scroll_shift.as_slice()
        };
        let effective_dirty: &[DamageRect] = if force_full {
            &full_rect
        } else if self.commit_slot.scene_unchanged {
            &[][..]
        } else {
            &self.commit_slot.damage.rects
        };
        let (outcome, report) = self.renderer.render_composed_damaged_report(
            krui_renderer::CompositorSceneInput {
                scene: &self.commit_slot.scene,
                layers: &self.commit_slot.layers,
                anims: &self.commit_slot.anims,
                now: now_ts,
            },
            effective_dirty,
            shifts,
        );
        self.had_active_anims = outcome.active_anims;
        let plan = if report.did_full_redraw {
            plan_dirtyfb_commits(
                &full_rect,
                self.config.width,
                self.config.height,
                self.config.split_ratio_x10,
            )
        } else if shifts.is_empty() {
            plan_dirtyfb_commits(
                &report.rendered_rects,
                self.config.width,
                self.config.height,
                self.config.split_ratio_x10,
            )
        } else {
            let mut commit_inputs = Vec::with_capacity(report.rendered_rects.len() + shifts.len());
            commit_inputs.extend_from_slice(&report.rendered_rects);
            commit_inputs.extend(shifts.iter().map(|s| s.clip_rect_px));
            plan_dirtyfb_commits(
                &commit_inputs,
                self.config.width,
                self.config.height,
                self.config.split_ratio_x10,
            )
        };
        (report.stats, plan)
    }

    /// Blocks until `flush_seq` finishes committing on the background worker.
    pub fn wait_flushed(&mut self, flush_seq: u64) -> FlushWorkerStats {
        let stats = self.worker.wait_until_flushed(flush_seq);
        if self.timings.first_flush_us == 0 && stats.completed_seq > 0 {
            self.timings.first_flush_us = stats.last_flush_us;
        }
        stats
    }

    /// Blocks until `flush_seq` is attempted, propagating sink failure or worker shutdown.
    pub fn try_wait_flushed(&mut self, flush_seq: u64) -> Result<FlushWorkerStats, String> {
        let stats = self.worker.try_wait_until_flushed(flush_seq)?;
        if self.timings.first_flush_us == 0 && stats.completed_seq > 0 {
            self.timings.first_flush_us = stats.last_flush_us;
        }
        Ok(stats)
    }

    /// Returns the most recent sink commit error reported by the background flush worker.
    #[must_use]
    pub fn last_flush_error(&self) -> Option<String> {
        self.worker.last_error()
    }

    /// Returns `true` if the renderer left deferred glyphs pending rasterization (I1).
    #[must_use]
    pub fn pending_glyphs(&self) -> bool {
        self.renderer.pending_glyphs()
    }

    /// Dispatches one `evdev` hardware input event into the hosted [`HostedApp`].
    pub fn dispatch_evdev(
        &mut self,
        event: EvdevInputEvent,
        focusables: &[FocusableCandidate],
        current_focus: Option<NodeId>,
    ) -> bool {
        self.app.note_presented(self.last_presented_at);
        self.input
            .dispatch(&mut self.app, event, focusables, current_focus)
    }

    /// Returns the current accessibility semantics tree from the hosted app.
    pub fn semantics(&mut self) -> AccessTree {
        self.app.semantics()
    }

    /// Returns shared access to the hosted [`HostedApp`].
    #[must_use]
    pub const fn app(&self) -> &A {
        &self.app
    }

    /// Returns mutable access to the hosted [`HostedApp`].
    pub fn app_mut(&mut self) -> &mut A {
        &mut self.app
    }

    /// Provides mutable access to [`KioskInputRouter`] (calibration / IME toggle).
    pub fn input_mut(&mut self) -> &mut KioskInputRouter {
        &mut self.input
    }

    /// Returns measured cold-boot stage timings in microseconds.
    #[must_use]
    pub fn boot_timings(&self) -> BootStageTimings {
        self.timings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drm_sink::MockDrmSink;
    use krui_core::{CoreApp, ElementAttrs, ElementRoleFlags, ViewTree};
    use krui_signals::Signal;
    use krui_style::{
        Color, CompiledStyle, Dimension, InsetEdges, LayoutStyle, PaintStyle, PositionMode,
    };

    fn abs_box(x: f32, y: f32, w: f32, h: f32, color: Color) -> CompiledStyle {
        CompiledStyle {
            layout: LayoutStyle {
                position: PositionMode::Absolute,
                inset: InsetEdges {
                    left: Dimension::Px(x),
                    top: Dimension::Px(y),
                    ..InsetEdges::AUTO
                },
                width: Dimension::Px(w),
                height: Dimension::Px(h),
                ..LayoutStyle::default()
            },
            paint: PaintStyle {
                background_color: color,
                ..PaintStyle::default()
            },
            ..CompiledStyle::default()
        }
    }

    #[test]
    fn kiosk_host_submits_full_first_frame_then_partial_and_split_commits() {
        let sink = MockDrmSink::new();
        let commits = sink.log_handle();
        let mut tree = ViewTree::new();
        let root = tree.create_compiled_node(
            None,
            "div",
            ElementAttrs::default(),
            abs_box(0.0, 0.0, 480.0, 320.0, Color::BLACK),
            ElementRoleFlags::NONE,
        );
        let tl_node = tree.create_compiled_node(
            Some(root),
            "div",
            ElementAttrs::default(),
            abs_box(10.0, 10.0, 40.0, 20.0, Color::WHITE),
            ElementRoleFlags::NONE,
        );
        let br_node = tree.create_compiled_node(
            Some(root),
            "div",
            ElementAttrs::default(),
            abs_box(420.0, 280.0, 40.0, 20.0, Color::WHITE),
            ElementRoleFlags::NONE,
        );
        let sig_tl = Signal::new(1.0_f32);
        let sig_br = Signal::new(1.0_f32);
        tree.bind_paint_opacity(tl_node, sig_tl);
        tree.bind_paint_opacity(br_node, sig_br);

        let mut host =
            KioskAppHost::new(CoreApp::from_tree(tree), sink, KioskHostConfig::default()).unwrap();
        let first = host.render_and_submit();
        assert_eq!(first.commit_count, 1);
        let _ = host.wait_flushed(first.flush_seq);
        assert_eq!(commits.lock().unwrap()[0].payload_bytes, 480 * 320 * 2);

        let idle = host.render_and_submit();
        assert_eq!(idle.commit_count, 0);

        sig_tl.set(0.5);
        let partial = host.render_and_submit();
        assert_eq!(partial.commit_count, 1);
        let _ = host.wait_flushed(partial.flush_seq);
        assert!(commits.lock().unwrap().last().unwrap().payload_bytes < 480 * 320 * 2);

        sig_tl.set(0.8);
        sig_br.set(0.4);
        let split = host.render_and_submit();
        assert_eq!(split.commit_count, 2);
        let _ = host.wait_flushed(split.flush_seq);
        assert_eq!(commits.lock().unwrap().len(), 4);
    }

    #[test]
    fn kiosk_router_reads_live_password_kind_without_swallowing_or_leaking_hangul() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let sink = MockDrmSink::new();
        let mut tree = ViewTree::new();
        let root = tree.create_compiled_node(
            None,
            "div",
            ElementAttrs::default(),
            abs_box(0.0, 0.0, 480.0, 320.0, Color::BLACK),
            ElementRoleFlags::NONE,
        );
        let pw = tree.create_compiled_node(
            Some(root),
            "input",
            ElementAttrs::default(),
            abs_box(10.0, 10.0, 200.0, 40.0, Color::WHITE),
            ElementRoleFlags::INPUT.union(ElementRoleFlags::SECRET),
        );
        let text_inp = tree.create_compiled_node(
            Some(root),
            "input",
            ElementAttrs::default(),
            abs_box(10.0, 60.0, 200.0, 40.0, Color::WHITE),
            ElementRoleFlags::INPUT,
        );
        let pw_val = Rc::new(RefCell::new(String::new()));
        let text_val = Rc::new(RefCell::new(String::new()));
        let pw_val_c = Rc::clone(&pw_val);
        let text_val_c = Rc::clone(&text_val);
        tree.set_on_input(pw, move |v| *pw_val_c.borrow_mut() = v);
        tree.set_on_input(text_inp, move |v| *text_val_c.borrow_mut() = v);

        let mut host =
            KioskAppHost::new(CoreApp::from_tree(tree), sink, KioskHostConfig::default()).unwrap();
        drop(
            host.app_mut()
                .input(krui_host_api::HostInputEvent::FocusNode(pw)),
        );
        assert!(host.dispatch_evdev(EvdevInputEvent::AsciiKey('r'), &[], None));
        assert_eq!(pw_val.borrow().as_str(), "r");

        drop(
            host.app_mut()
                .input(krui_host_api::HostInputEvent::FocusNode(text_inp)),
        );
        host.input.flush_hangul_to_app(&mut host.app);
        assert_eq!(text_val.borrow().as_str(), "");
    }

    struct ScrollShiftStubApp {
        frame_idx: usize,
        scenes: [krui_scene::PaintScene; 2],
        damages: [krui_scene::FrameDamageOutput; 2],
    }

    impl HostedApp for ScrollShiftStubApp {
        fn resize(&mut self, _size: Size, _scale_factor: f32) {}
        fn configure(&mut self, _patch: HostEnvPatch) {}
        fn input(&mut self, _event: krui_host_api::HostInputEvent) -> krui_host_api::InputOutcome {
            krui_host_api::InputOutcome::default()
        }
        fn poll(&mut self, _now: Timestamp) -> krui_host_api::PollOutcome {
            krui_host_api::PollOutcome::default()
        }
        fn commit(&mut self, _now: Timestamp, slot: &mut krui_host_api::FrameCommit) {
            let idx = self.frame_idx;
            self.frame_idx = (self.frame_idx + 1).min(1);
            slot.scene.copy_from_reusing_capacity(&self.scenes[idx]);
            slot.damage = self.damages[idx].clone();
            slot.scene_unchanged = false;
            slot.did_relayout = false;
            slot.next_frame = krui_host_api::NextFrame::Idle;
            slot.platform = krui_host_api::PlatformOutput::default();
        }
        fn set_waker(&mut self, _waker: std::sync::Arc<dyn krui_ui_types::UiWaker>) {}
        fn trim_idle_memory(&mut self) {}
        fn invalidate_damage(&mut self) {}
        fn semantics(&mut self) -> AccessTree {
            AccessTree {
                root_id: 1,
                focus_id: 1,
                nodes: Vec::new(),
            }
        }
        fn ime_output(&self) -> krui_host_api::ImeOutput {
            krui_host_api::ImeOutput::default()
        }
    }

    #[test]
    fn kiosk_host_applies_scroll_shift_and_flushes_entire_clip_rect() {
        use krui_renderer::RendererBackend;
        use krui_scene::{DrawPrimitive, PaintScene, ScrollShiftHint};
        use krui_style::LayoutRect;

        let build = |scroll_y: f32| {
            let mut s = PaintScene::new(120, 100, Color::rgb(12, 16, 24));
            let vp = LayoutRect {
                x: 10.0,
                y: 10.0,
                width: 100.0,
                height: 80.0,
            };
            s.primitives.push(DrawPrimitive::PushLayer {
                bounds: vp,
                clip: Some(std::sync::Arc::new(krui_scene::ClipEntry::new(
                    vp, [0.0; 4],
                ))),
                opacity: 1.0,
                extras: None,
            });
            let colors = [
                Color::rgb(30, 41, 59),
                Color::rgb(59, 130, 246),
                Color::rgb(34, 197, 94),
                Color::rgb(234, 179, 8),
                Color::rgb(239, 68, 68),
            ];
            for (idx, col) in colors.into_iter().enumerate() {
                s.primitives.push(DrawPrimitive::StyledBox {
                    rect: LayoutRect {
                        x: 12.0,
                        y: 10.0 + idx as f32 * 30.0 - scroll_y,
                        width: 96.0,
                        height: 24.0,
                    },
                    clip: Some(std::sync::Arc::new(krui_scene::ClipEntry::new(
                        vp, [0.0; 4],
                    ))),
                    transform: krui_style::Affine2::IDENTITY,
                    opacity: 1.0,
                    background_color: col,
                    border_color: Color::TRANSPARENT,
                    border_width: 0.0,
                    corner_radii: [0.0; 4],
                    effects: None,
                });
            }
            s.primitives.push(DrawPrimitive::PopLayer);
            s
        };

        let s0 = build(0.0);
        let s1 = build(20.0);
        let mut expected_renderer = TinySkiaRenderer::new(120, 100, GpuResourceLimits::default());
        expected_renderer.render_scene(&s1);

        let clip = DamageRect::new(10, 10, 100, 80);
        let stub = ScrollShiftStubApp {
            frame_idx: 0,
            scenes: [s0, s1],
            damages: [
                krui_scene::FrameDamageOutput {
                    rects: vec![DamageRect::new(0, 0, 120, 100)],
                    scroll_shift: None,
                    full_repaint: true,
                },
                krui_scene::FrameDamageOutput {
                    rects: vec![DamageRect::new(10, 70, 100, 20)],
                    scroll_shift: Some(ScrollShiftHint {
                        clip_rect_px: clip,
                        dx_px: 0,
                        dy_px: -20,
                    }),
                    full_repaint: false,
                },
            ],
        };
        let sink = MockDrmSink::new();
        let commits = sink.log_handle();
        let cfg = KioskHostConfig {
            width: 120,
            height: 100,
            ..KioskHostConfig::default()
        };
        let mut host = KioskAppHost::new(stub, sink, cfg).expect("kiosk host");
        let f1 = host.render_and_submit();
        let _ = host.wait_flushed(f1.flush_seq);
        let f2 = host.render_and_submit();
        let _ = host.wait_flushed(f2.flush_seq);

        assert_eq!(
            host.renderer.framebuffer_rgba(),
            expected_renderer.framebuffer_rgba(),
            "scroll-shifted frame must match fresh full render pixel-for-pixel"
        );
        let log = commits.lock().expect("commit log");
        let last = log.last().expect("scroll frame commit");
        assert!(last.rect.x <= clip.x && last.rect.y <= clip.y);
        assert!(last.rect.x + last.rect.width >= clip.x + clip.width);
        assert!(last.rect.y + last.rect.height >= clip.y + clip.height);
    }

    #[test]
    fn kiosk_host_flushes_full_frame_on_first_frame_or_fallback_scroll_shift() {
        use krui_scene::{PaintScene, ScrollShiftHint};

        let s0 = PaintScene::new(120, 100, Color::rgb(12, 16, 24));
        let s1 = PaintScene::new(120, 100, Color::rgb(12, 16, 24));
        let partial_clip = DamageRect::new(10, 10, 100, 80);
        let stub = ScrollShiftStubApp {
            frame_idx: 0,
            scenes: [s0, s1],
            damages: [
                krui_scene::FrameDamageOutput {
                    rects: Vec::new(),
                    scroll_shift: Some(ScrollShiftHint {
                        clip_rect_px: partial_clip,
                        dx_px: 0,
                        dy_px: -20,
                    }),
                    full_repaint: false,
                },
                krui_scene::FrameDamageOutput {
                    rects: Vec::new(),
                    scroll_shift: Some(ScrollShiftHint {
                        clip_rect_px: partial_clip,
                        dx_px: 0,
                        dy_px: -20,
                    }),
                    full_repaint: false,
                },
            ],
        };
        let sink = MockDrmSink::new();
        let commits = sink.log_handle();
        let cfg = KioskHostConfig {
            width: 120,
            height: 100,
            ..KioskHostConfig::default()
        };
        let mut host = KioskAppHost::new(stub, sink, cfg).expect("kiosk host");

        // Frame 1 with full_repaint=false and a partial scroll_shift must flush the full 120x100 panel.
        let f1 = host.render_and_submit();
        let _ = host.wait_flushed(f1.flush_seq);
        {
            let log = commits.lock().expect("commit log");
            let first = log.last().expect("frame 1 commit");
            assert_eq!(
                (
                    first.rect.x,
                    first.rect.y,
                    first.rect.width,
                    first.rect.height
                ),
                (0, 0, 120, 100)
            );
        }

        // Frame 2 with empty dirty_rects + non-empty scroll_shift triggers full-render fallback and must flush 120x100.
        let f2 = host.render_and_submit();
        let _ = host.wait_flushed(f2.flush_seq);
        let log = commits.lock().expect("commit log");
        let second = log.last().expect("frame 2 fallback commit");
        assert_eq!(
            (
                second.rect.x,
                second.rect.y,
                second.rect.width,
                second.rect.height
            ),
            (0, 0, 120, 100)
        );
    }

    #[test]
    fn kiosk_host_flushes_expanded_sibling_box_shadow_damage() {
        use krui_scene::{DrawPrimitive, PaintScene};
        use krui_style::{Affine2, BoxShadow, LayoutRect};

        let build = || {
            let mut s = PaintScene::new(120, 100, Color::rgb(12, 16, 24));
            s.primitives.push(DrawPrimitive::StyledBox {
                rect: LayoutRect {
                    x: 40.0,
                    y: 40.0,
                    width: 20.0,
                    height: 20.0,
                },
                clip: None,
                transform: Affine2::IDENTITY,
                opacity: 1.0,
                background_color: Color::rgb(60, 130, 246),
                border_color: Color::TRANSPARENT,
                border_width: 0.0,
                corner_radii: [0.0; 4],
                effects: Some(std::sync::Arc::new(krui_scene::BoxEffects {
                    box_shadow: Some(BoxShadow {
                        offset_x: 0.0,
                        offset_y: 0.0,
                        blur_radius: 10.0,
                        spread_radius: 0.0,
                        color: Color::rgba(0, 0, 0, 180),
                        inset: false,
                    }),
                    ..krui_scene::BoxEffects::default()
                })),
            });
            s
        };
        let raw_dirty = DamageRect::new(50, 50, 12, 12);
        let stub = ScrollShiftStubApp {
            frame_idx: 0,
            scenes: [build(), build()],
            damages: [
                krui_scene::FrameDamageOutput {
                    rects: vec![DamageRect::new(0, 0, 120, 100)],
                    scroll_shift: None,
                    full_repaint: true,
                },
                krui_scene::FrameDamageOutput {
                    rects: vec![raw_dirty],
                    scroll_shift: None,
                    full_repaint: false,
                },
            ],
        };
        let sink = MockDrmSink::new();
        let commits = sink.log_handle();
        let cfg = KioskHostConfig {
            width: 120,
            height: 100,
            ..KioskHostConfig::default()
        };
        let mut host = KioskAppHost::new(stub, sink, cfg).expect("kiosk host");
        let f1 = host.render_and_submit();
        let _ = host.wait_flushed(f1.flush_seq);
        let f2 = host.render_and_submit();
        let _ = host.wait_flushed(f2.flush_seq);

        let log = commits.lock().expect("commit log");
        let last = log.last().expect("expanded shadow commit");
        assert!(
            last.rect.x < raw_dirty.x
                && last.rect.y < raw_dirty.y
                && last.rect.x + last.rect.width > raw_dirty.x + raw_dirty.width
                && last.rect.y + last.rect.height > raw_dirty.y + raw_dirty.height,
            "expected DRM commit {:?} to expand beyond raw dirty {:?} for sibling box-shadow",
            last.rect,
            raw_dirty
        );
    }
}
