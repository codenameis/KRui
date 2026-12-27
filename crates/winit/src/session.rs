//! Frame-budget telemetry (`FrameTelemetry`) and `EngineSession` runner.

#[cfg(feature = "gpu")]
use krui_core::ExternalTextureId;
use krui_core::{
    FrameDamageOutput, FrameRenderStats, GpuResourceLimits, NodeId, PaintScene,
    RenderBackendPreference, ScrollShiftHint, ViewFragment, ViewTree,
};
use krui_renderer::AdaptiveRenderer;
#[cfg(feature = "gpu")]
use krui_renderer::GpuContext;
use krui_signals::FrameClock;
use krui_style::{Color, DamageRect, DamageTrackingMode};
#[cfg(feature = "gpu")]
use std::sync::Arc;
use std::time::Instant;

/// Per-frame timing and budget report (Section 4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameTelemetry {
    pub frame_number: u64,
    pub total_frame_us: u64,
    pub layout_ran: bool,
    pub total_relayout_passes: u64,
    pub render_stats: FrameRenderStats,
}

impl FrameTelemetry {
    /// 240 FPS frame budget in microseconds (4,167 us = 4.17 ms).
    pub const BUDGET_240FPS_US: u64 = 4_167;
    /// 144 FPS frame budget in microseconds (6,944 us = 6.94 ms).
    pub const BUDGET_144FPS_US: u64 = 6_944;
    /// 120 FPS frame budget in microseconds (8,333 us = 8.33 ms).
    pub const BUDGET_120FPS_US: u64 = 8_333;
    /// 60 FPS frame budget in microseconds (16,667 us = 16.67 ms).
    pub const BUDGET_60FPS_US: u64 = 16_667;

    /// Returns `true` if `total_frame_us` is within an arbitrary `budget_us`.
    pub const fn meets_budget_us(&self, budget_us: u64) -> bool {
        self.total_frame_us <= budget_us
    }

    /// Returns `true` if `total_frame_us` is within the 120 FPS budget (`<= 8,333 us`).
    pub const fn meets_120fps_budget(&self) -> bool {
        self.total_frame_us <= Self::BUDGET_120FPS_US
    }

    /// Returns `true` if `total_frame_us` is within the 60 FPS budget (`<= 16,667 us`).
    pub const fn meets_60fps_budget(&self) -> bool {
        self.total_frame_us <= Self::BUDGET_60FPS_US
    }
}

/// High-level KRui engine session combining `ReactiveSession`, `ViewTree`, `FrameClock`, and `AdaptiveRenderer`.
pub struct EngineSession {
    pub reactive_session: krui_signals::ReactiveSession,
    pub tree: ViewTree,
    pub clock: FrameClock,
    pub renderer: AdaptiveRenderer,
    pub width: u32,
    pub height: u32,
    /// Display DPI scale factor (default `1.0`). Layout runs in logical pixels while
    /// surface rendering runs at physical resolution.
    pub scale_factor: f64,
    /// Most recent incremental frame damage summary emitted by `build_paint_scene_with_damage_into`.
    pub last_frame_damage: FrameDamageOutput,
    pub(crate) cached_scene: PaintScene,
}

pub(crate) const WIN_DAMAGE_MODE: DamageTrackingMode = DamageTrackingMode::BoundingRects {
    split_area_ratio_x10: 15,
    max_rects_per_commit: 32,
};

pub(crate) fn resolve_damage_slices<'a>(
    damage: &'a FrameDamageOutput,
    width: u32,
    height: u32,
    scale_factor: f64,
    full_buf: &'a mut [DamageRect; 1],
) -> (&'a [DamageRect], &'a [ScrollShiftHint]) {
    if damage.full_repaint {
        let s = if scale_factor.is_finite() {
            (scale_factor as f32).clamp(1.0, 4.0)
        } else {
            1.0
        };
        let pw = ((width.max(1) as f32 * s).round() as u32).max(1);
        let ph = ((height.max(1) as f32 * s).round() as u32).max(1);
        full_buf[0] = DamageRect::new(0, 0, pw, ph);
        (full_buf, &[])
    } else {
        (&damage.rects, damage.scroll_shift.as_slice())
    }
}

pub(crate) fn merge_frame_damage(dst: &mut FrameDamageOutput, earlier: FrameDamageOutput) {
    if earlier.full_repaint
        || dst.full_repaint
        || earlier.scroll_shift.is_some()
        || dst.scroll_shift.is_some()
    {
        dst.full_repaint = true;
        dst.rects.clear();
        dst.scroll_shift = None;
    } else {
        dst.rects.extend(earlier.rects);
    }
}

pub(crate) fn clamp_display_native_deadline(
    flow: winit::event_loop::ControlFlow,
    pacing: krui_style::FramePacingMode,
    has_anim: bool,
    last_frame: Instant,
    interval: std::time::Duration,
    now: Instant,
) -> winit::event_loop::ControlFlow {
    if matches!(
        pacing,
        krui_style::FramePacingMode::DisplayNative | krui_style::FramePacingMode::LowLatency
    ) && has_anim
    {
        if let winit::event_loop::ControlFlow::WaitUntil(t) = flow {
            return winit::event_loop::ControlFlow::WaitUntil(
                t.min((last_frame + interval).max(now)),
            );
        }
    }
    flow
}

impl EngineSession {
    /// Creates a new `EngineSession` bound to the current active [`krui_signals::ReactiveSession`].
    pub fn new(width: u32, height: u32, preference: RenderBackendPreference) -> Self {
        let reactive_session = krui_signals::ReactiveSession::current();
        let renderer =
            AdaptiveRenderer::new(width, height, preference, GpuResourceLimits::default());
        let mut tree = reactive_session.enter(ViewTree::new);
        tree.set_damage_tracking_mode(WIN_DAMAGE_MODE);
        let _ = tree.sync_viewport_and_media(width.max(1) as f32, height.max(1) as f32);
        let clock = reactive_session.enter(FrameClock::new);
        Self {
            reactive_session,
            tree,
            clock,
            renderer,
            width,
            height,
            scale_factor: 1.0,
            last_frame_damage: FrameDamageOutput::default(),
            cached_scene: PaintScene::new(width.max(1), height.max(1), Color::TRANSPARENT),
        }
    }

    /// Creates an `EngineSession` owning a brand-new isolated [`krui_signals::ReactiveSession`].
    pub fn new_isolated(width: u32, height: u32, preference: RenderBackendPreference) -> Self {
        let reactive_session = krui_signals::ReactiveSession::new();
        reactive_session.enter(|| {
            let renderer =
                AdaptiveRenderer::new(width, height, preference, GpuResourceLimits::default());
            let mut tree = ViewTree::new();
            tree.set_damage_tracking_mode(WIN_DAMAGE_MODE);
            let _ = tree.sync_viewport_and_media(width.max(1) as f32, height.max(1) as f32);
            Self {
                reactive_session: reactive_session.clone(),
                tree,
                clock: FrameClock::new(),
                renderer,
                width,
                height,
                scale_factor: 1.0,
                last_frame_damage: FrameDamageOutput::default(),
                cached_scene: PaintScene::new(width.max(1), height.max(1), Color::TRANSPARENT),
            }
        })
    }

    /// Creates an isolated `EngineSession` sharing an existing `Arc<krui_renderer::GpuContext>`
    /// (falling back to `fallback_preference` when `gpu_context` is `None`).
    #[cfg(feature = "gpu")]
    pub fn new_isolated_with_shared_gpu(
        width: u32,
        height: u32,
        gpu_context: Option<std::sync::Arc<krui_renderer::GpuContext>>,
        fallback_preference: RenderBackendPreference,
    ) -> Self {
        let reactive_session = krui_signals::ReactiveSession::new();
        reactive_session.enter(|| {
            let limits = GpuResourceLimits::default();
            let renderer = match gpu_context {
                Some(ctx) => AdaptiveRenderer::from_shared_gpu_context(ctx, width, height, limits),
                None => AdaptiveRenderer::new(width, height, fallback_preference, limits),
            };
            let mut tree = ViewTree::new();
            tree.set_damage_tracking_mode(WIN_DAMAGE_MODE);
            let _ = tree.sync_viewport_and_media(width.max(1) as f32, height.max(1) as f32);
            Self {
                reactive_session: reactive_session.clone(),
                tree,
                clock: FrameClock::new(),
                renderer,
                width,
                height,
                scale_factor: 1.0,
                last_frame_damage: FrameDamageOutput::default(),
                cached_scene: PaintScene::new(width.max(1), height.max(1), Color::TRANSPARENT),
            }
        })
    }

    /// Updates the display DPI scale factor (`ScaleFactorChanged`).
    pub fn set_scale_factor(&mut self, scale_factor: f64) {
        if scale_factor.is_finite() && scale_factor > 0.0 {
            self.scale_factor = scale_factor;
            self.tree.set_scale_factor(scale_factor as f32);
        }
    }

    /// Resizes the logical viewport and updates active `@media` breakpoints and `vw`/`dvh` bindings.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
        let _ = self
            .tree
            .sync_viewport_and_media(self.width as f32, self.height as f32);
    }

    /// Replaces the current root view with `fragment` and triggers a smooth spring-based
    /// slide + fade-in page transition driven by `self.clock`.
    pub fn transition_to_view(&mut self, fragment: ViewFragment) -> Vec<NodeId> {
        let tree = &mut self.tree;
        let clock = &mut self.clock;
        self.reactive_session
            .enter(|| tree.transition_to(clock, fragment))
    }

    /// Evaluates `build` inside a fresh page `Scope` and triggers a smooth spring-based
    /// slide + fade-in page transition driven by `self.clock`.
    pub fn transition_to_view_with(
        &mut self,
        build: impl FnOnce(&mut FrameClock) -> ViewFragment,
    ) -> Vec<NodeId> {
        let tree = &mut self.tree;
        let clock = &mut self.clock;
        self.reactive_session
            .enter(|| tree.transition_to_with(clock, build))
    }

    /// Routes and executes a key-down event against `self.tree` with zero hardcoded global key hijacks.
    pub fn handle_key_down(
        &mut self,
        key_info: &krui_core::KeyInfo,
        mods: krui_core::Mods,
        repeat: bool,
    ) -> bool {
        let tree = &mut self.tree;
        self.reactive_session.enter(|| {
            let action = tree.dispatch_routed_key(key_info, mods, repeat);
            crate::frame_pacing::key_action::apply_key_action(tree, action)
        })
    }

    /// Returns the shared `Arc<GpuContext>`, initializing lazily if running in Hybrid mode.
    #[cfg(feature = "gpu")]
    pub fn gpu_context(&self) -> Option<Arc<GpuContext>> {
        self.renderer.gpu_context()
    }

    /// Ensures `wgpu` is initialized and immediately promotes Hybrid sessions to `WgpuRenderer`.
    #[cfg(feature = "gpu")]
    pub fn ensure_gpu_context(&mut self) -> Option<Arc<GpuContext>> {
        self.renderer.ensure_gpu_context()
    }

    /// Registers an external host `wgpu::TextureView` for [`ExternalTextureId`] slots.
    #[cfg(feature = "gpu")]
    pub fn register_external_texture(
        &self,
        id: ExternalTextureId,
        view: &wgpu::TextureView,
    ) -> bool {
        if let Some(ctx) = self.renderer.gpu_context() {
            ctx.register_external_texture(id, view);
            true
        } else {
            false
        }
    }

    /// Unregisters a previously registered [`ExternalTextureId`] binding.
    #[cfg(feature = "gpu")]
    pub fn unregister_external_texture(&self, id: ExternalTextureId) {
        if let Some(ctx) = self.renderer.gpu_context() {
            ctx.unregister_external_texture(id);
        }
    }

    /// Advances the frame clock by `dt_seconds`, runs layout (only if dirty), renders the scene,
    /// and returns `FrameTelemetry` for frame-budget verification.
    pub fn step_frame(&mut self, dt_seconds: f32) -> FrameTelemetry {
        self.step_frame_internal(dt_seconds, false)
    }

    /// Advances the frame clock by `dt_seconds`, renders the scene, and waits for GPU completion
    /// (`device.poll(wgpu::Maintain::Wait)`) before recording `total_frame_us`.
    pub fn step_frame_with_gpu_wait(&mut self, dt_seconds: f32) -> FrameTelemetry {
        self.step_frame_internal(dt_seconds, true)
    }

    /// Dispatches an `accesskit::ActionRequest` (`Focus`, `Click`, `SetValue`) to the active `ViewTree`.
    pub fn dispatch_accesskit_action(
        &mut self,
        request: &krui_core::accesskit::ActionRequest,
    ) -> bool {
        let tree = &mut self.tree;
        self.reactive_session
            .enter(|| tree.dispatch_accesskit_action(request))
    }

    fn step_frame_internal(&mut self, dt_seconds: f32, wait_for_gpu: bool) -> FrameTelemetry {
        let start = Instant::now();
        let clock = &mut self.clock;
        let tree = &mut self.tree;
        let renderer = &mut self.renderer;
        let cached_scene = &mut self.cached_scene;
        let last_damage = &mut self.last_frame_damage;
        let (width, height, scale) = (self.width, self.height, self.scale_factor);
        self.reactive_session.enter(|| {
            let tick = clock.tick(dt_seconds);
            let _ = tree.sync_viewport_and_media(width.max(1) as f32, height.max(1) as f32);
            let _ = tree.tick_transitions(dt_seconds);
            let (layout_ran, damage) =
                tree.build_paint_scene_with_damage_into(width, height, cached_scene);
            *last_damage = damage;
            let mut full_buf = [DamageRect::default(); 1];
            let (dirty, shifts) =
                resolve_damage_slices(last_damage, width, height, scale, &mut full_buf);
            let render_stats = renderer.render_scene_damaged(cached_scene, dirty, shifts);
            if wait_for_gpu {
                renderer.finish_gpu_work();
            }
            let total_frame_us = start.elapsed().as_micros() as u64;

            FrameTelemetry {
                frame_number: tick.frame_number,
                total_frame_us,
                layout_ran,
                total_relayout_passes: tree.relayout_passes(),
                render_stats,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use winit::event_loop::ControlFlow;

    #[test]
    fn merge_frame_damage_combines_rects_and_promotes_full_and_scroll() {
        let mut second = FrameDamageOutput {
            rects: vec![DamageRect::new(20, 20, 10, 10)],
            scroll_shift: None,
            full_repaint: false,
        };
        let first = FrameDamageOutput {
            rects: vec![DamageRect::new(0, 0, 12, 12)],
            scroll_shift: None,
            full_repaint: false,
        };
        merge_frame_damage(&mut second, first);
        assert!(!second.full_repaint);
        assert_eq!(second.rects.len(), 2);

        let mut with_full = FrameDamageOutput {
            rects: vec![DamageRect::new(5, 5, 5, 5)],
            scroll_shift: None,
            full_repaint: false,
        };
        merge_frame_damage(
            &mut with_full,
            FrameDamageOutput {
                full_repaint: true,
                ..Default::default()
            },
        );
        assert!(with_full.full_repaint);
        assert!(with_full.rects.is_empty());

        let mut with_shift = FrameDamageOutput {
            rects: vec![DamageRect::new(5, 5, 5, 5)],
            scroll_shift: None,
            full_repaint: false,
        };
        merge_frame_damage(
            &mut with_shift,
            FrameDamageOutput {
                rects: Vec::new(),
                scroll_shift: Some(ScrollShiftHint {
                    clip_rect_px: DamageRect::new(0, 0, 50, 50),
                    dx_px: 0,
                    dy_px: -10,
                }),
                full_repaint: false,
            },
        );
        assert!(with_shift.full_repaint);
        assert!(with_shift.scroll_shift.is_none());
    }

    #[test]
    fn clamp_display_native_deadline_caps_wait_to_last_frame_interval() {
        let interval = Duration::from_millis(8);
        let last = Instant::now();
        let now = last + Duration::from_millis(6);
        let flow = ControlFlow::WaitUntil(now + interval);
        assert_eq!(
            clamp_display_native_deadline(
                flow,
                krui_style::FramePacingMode::DisplayNative,
                true,
                last,
                interval,
                now,
            ),
            ControlFlow::WaitUntil(last + interval)
        );
        assert_eq!(
            clamp_display_native_deadline(
                flow,
                krui_style::FramePacingMode::Uncapped,
                true,
                last,
                interval,
                now,
            ),
            flow
        );
    }

    #[test]
    fn clamp_display_native_deadline_caps_low_latency_too() {
        let interval = Duration::from_millis(8);
        let last = Instant::now();
        let now = last + Duration::from_millis(6);
        let flow = ControlFlow::WaitUntil(now + interval);
        assert_eq!(
            clamp_display_native_deadline(
                flow,
                krui_style::FramePacingMode::LowLatency,
                true,
                last,
                interval,
                now,
            ),
            ControlFlow::WaitUntil(last + interval)
        );
    }
}
