//! End-to-end Linux DRM DumbBuffer + `evdev` kiosk host (`KioskAppHost`).

use crate::commit_planner::{UNION_BLOAT_SPLIT_RATIO_X10, plan_dirtyfb_commits};
use crate::drm_sink::{DrmPixelFormat, DrmPresentSink};
use crate::evdev_input::{EvdevInputEvent, KioskInputRouter};
use crate::flush_worker::{FlushWorker, FlushWorkerStats};
use krui_a11y::AccessTree;
use krui_host_api::{HostEnvPatch, HostedApp};
use krui_renderer::{RendererBackend, TinySkiaRenderer};
use krui_scene::{FrameRenderStats, GpuResourceLimits};
use krui_style::{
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

/// Self-contained embedded kiosk host pairing any [`HostedApp`] with `TinySkiaRenderer`,
/// partial `DamageTracker`, `hx8357d` `DIRTYFB` commit planning, and background `FlushWorker`.
pub struct KioskAppHost<A: HostedApp> {
    app: A,
    renderer: TinySkiaRenderer,
    worker: FlushWorker,
    input: KioskInputRouter,
    config: KioskHostConfig,
    timings: BootStageTimings,
    first_frame_done: bool,
    elapsed_us: u64,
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
            first_frame_done: false,
            elapsed_us: 0,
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
        let frame = self.app.frame(Timestamp::from_micros(self.elapsed_us));
        let layout_us = layout_t0.elapsed().as_micros() as u64;
        let dirty_rects = &frame.damage.rects;
        if !frame.damage.full_repaint && dirty_rects.is_empty() && self.first_frame_done {
            return KioskFrameReport {
                flush_seq: 0,
                did_relayout: frame.did_relayout,
                damage_rect_count: 0,
                commit_count: 0,
                stats: FrameRenderStats::default(),
            };
        }

        let full_fallback;
        let effective_dirty: &[DamageRect] =
            if frame.damage.full_repaint || (dirty_rects.is_empty() && !self.first_frame_done) {
                full_fallback = [DamageRect::new(0, 0, self.config.width, self.config.height)];
                &full_fallback
            } else {
                dirty_rects
            };
        let plan = plan_dirtyfb_commits(
            effective_dirty,
            self.config.width,
            self.config.height,
            self.config.split_ratio_x10,
        );
        let render_t0 = Instant::now();
        let stats = self
            .renderer
            .render_scene_damaged(frame.scene, &plan.commits);
        let render_us = render_t0.elapsed().as_micros() as u64;

        let flush_seq = if let Some(rgba8) = self.renderer.framebuffer_rgba() {
            self.worker
                .submit_frame(rgba8, self.config.width, self.config.height, &plan.commits)
        } else {
            0
        };

        if !self.first_frame_done {
            self.first_frame_done = true;
            self.timings.first_layout_us = layout_us;
            self.timings.first_render_us = render_us;
        }
        KioskFrameReport {
            flush_seq,
            did_relayout: frame.did_relayout,
            damage_rect_count: dirty_rects.len(),
            commit_count: plan.commits.len(),
            stats,
        }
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

    /// Dispatches one `evdev` hardware input event into the hosted [`HostedApp`].
    pub fn dispatch_evdev(
        &mut self,
        event: EvdevInputEvent,
        focusables: &[FocusableCandidate],
        current_focus: Option<NodeId>,
    ) -> bool {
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
}
