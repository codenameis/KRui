//! Frame-budget telemetry (`FrameTelemetry`) and `EngineSession` runner over [`HostedApp`].

use krui_a11y::A11yActionRequest;
use krui_host_api::{
    ClipboardRequest, ColdBudget, FrameCommit, HostEnvPatch, HostedApp, PlatformOutput,
};
use krui_renderer::AdaptiveRenderer;
#[cfg(feature = "gpu")]
use krui_renderer::GpuContext;
use krui_scene::{
    FrameDamageOutput, FrameRenderStats, GpuResourceLimits, RenderBackendPreference,
    RendererRuntimeConfig, ScrollShiftHint,
};
#[cfg(feature = "gpu")]
use krui_ui_types::ExternalTextureId;
use krui_ui_types::{DamageRect, DamageTrackingMode};
use krui_ui_types::{KeyInfo, Mods, Size, Timestamp};
#[cfg(feature = "gpu")]
use std::sync::Arc;
use std::time::Instant;
use winit::dpi::PhysicalSize;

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
    /// Computes the frame budget in microseconds for a display refresh rate in millihertz.
    #[must_use]
    pub const fn budget_us_for_refresh_mhz(refresh_mhz: u32) -> u64 {
        let mhz = if refresh_mhz > 0 {
            refresh_mhz as u64
        } else {
            60_000
        };
        let us = (1_000_000_000_u64 + (mhz / 2)) / mhz;
        if us > 0 { us } else { 1 }
    }

    /// Returns `true` if `total_frame_us` is within an arbitrary `budget_us`.
    #[must_use]
    pub const fn meets_budget_us(&self, budget_us: u64) -> bool {
        self.total_frame_us <= budget_us
    }
}

#[derive(Default)]
struct FrameStepCounters {
    elapsed_us: u64,
    frame_number: u64,
    total_relayout_passes: u64,
}

/// High-level KRui desktop session pairing any [`HostedApp`] with [`AdaptiveRenderer`].
pub struct EngineSession<A: HostedApp> {
    app: A,
    pub renderer: AdaptiveRenderer,
    /// Logical viewport width in pixels.
    pub width: u32,
    /// Logical viewport height in pixels.
    pub height: u32,
    /// Display DPI scale factor (default `1.0`). Layout runs in logical pixels while
    /// surface rendering runs at physical resolution.
    pub scale_factor: f64,
    /// Most recent incremental frame damage summary emitted by [`HostedApp::commit`].
    pub last_frame_damage: FrameDamageOutput,
    pub(crate) last_platform: PlatformOutput,
    pub(crate) commit_slot: FrameCommit,
    pub(crate) last_compose: krui_renderer::ComposeOutcome,
    consecutive_retries: u8,
    counters: FrameStepCounters,
}

pub(crate) const WIN_DAMAGE_MODE: DamageTrackingMode = DamageTrackingMode::BoundingRects {
    split_area_ratio_x10: 15,
    max_rects_per_commit: 32,
};

pub(crate) fn sanitize_scale_f64(scale_factor: f64) -> f64 {
    if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor.clamp(1.0, 4.0)
    } else {
        1.0
    }
}

pub(crate) fn resolve_damage_slices<'a>(
    damage: &'a FrameDamageOutput,
    width: u32,
    height: u32,
    scale_factor: f64,
    full_buf: &'a mut [DamageRect; 1],
) -> (&'a [DamageRect], &'a [ScrollShiftHint]) {
    if damage.full_repaint {
        let s = sanitize_scale_f64(scale_factor) as f32;
        let pw = ((width.max(1) as f32 * s).round() as u32).max(1);
        let ph = ((height.max(1) as f32 * s).round() as u32).max(1);
        full_buf[0] = DamageRect::new(0, 0, pw, ph);
        (full_buf, &[])
    } else {
        (&damage.rects, damage.scroll_shift.as_slice())
    }
}

#[cfg(test)]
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
    pacing: krui_ui_types::FramePacingMode,
    has_anim: bool,
    last_frame: Instant,
    interval: std::time::Duration,
    now: Instant,
) -> winit::event_loop::ControlFlow {
    if matches!(
        pacing,
        krui_ui_types::FramePacingMode::DisplayNative | krui_ui_types::FramePacingMode::LowLatency
    ) && has_anim
        && let winit::event_loop::ControlFlow::WaitUntil(t) = flow
    {
        return winit::event_loop::ControlFlow::WaitUntil(t.min((last_frame + interval).max(now)));
    }
    flow
}

pub(crate) fn apply_platform_clipboard(
    app: &mut dyn HostedApp,
    clipboard: ClipboardRequest,
) -> Option<PlatformOutput> {
    match clipboard {
        ClipboardRequest::None => None,
        ClipboardRequest::Write(text) => {
            crate::clipboard::set_clipboard_text(&text);
            None
        }
        ClipboardRequest::Read => {
            let text = crate::clipboard::get_clipboard_text();
            (!text.is_empty()).then(|| {
                app.input(crate::input_translate::clipboard_paste(text))
                    .platform
            })
        }
        _ => None,
    }
}

impl<A: HostedApp> EngineSession<A> {
    /// Creates a new `EngineSession` wrapping `app` with logical size `(width, height)`.
    pub fn new(app: A, width: u32, height: u32, preference: RenderBackendPreference) -> Self {
        Self::with_config(
            app,
            width,
            height,
            RendererRuntimeConfig {
                backend_preference: preference,
                ..RendererRuntimeConfig::default()
            },
        )
    }

    fn init_session(mut app: A, renderer: AdaptiveRenderer, lw: u32, lh: u32) -> Self {
        app.configure(HostEnvPatch {
            damage_mode: Some(WIN_DAMAGE_MODE),
            ..HostEnvPatch::default()
        });
        app.resize(
            Size {
                width: lw as f32,
                height: lh as f32,
            },
            1.0,
        );
        Self {
            app,
            renderer,
            width: lw,
            height: lh,
            scale_factor: 1.0,
            last_frame_damage: FrameDamageOutput::default(),
            last_platform: PlatformOutput::default(),
            commit_slot: FrameCommit::with_capacity(lw, lh, krui_style::Color::TRANSPARENT, 256),
            last_compose: krui_renderer::ComposeOutcome::default(),
            consecutive_retries: 0,
            counters: FrameStepCounters::default(),
        }
    }

    /// Creates a new `EngineSession` wrapping `app` using an explicit [`RendererRuntimeConfig`].
    pub fn with_config(app: A, width: u32, height: u32, config: RendererRuntimeConfig) -> Self {
        let (lw, lh) = (width.max(1), height.max(1));
        let renderer =
            AdaptiveRenderer::new_with_config(lw, lh, config, GpuResourceLimits::default());
        Self::init_session(app, renderer, lw, lh)
    }

    /// Creates an `EngineSession` sharing an existing `Arc<krui_renderer::GpuContext>`
    /// (falling back to `fallback_preference` when `gpu_context` is `None`).
    #[cfg(feature = "gpu")]
    pub fn with_shared_gpu(
        app: A,
        width: u32,
        height: u32,
        gpu_context: Option<Arc<GpuContext>>,
        fallback_preference: RenderBackendPreference,
    ) -> Self {
        Self::with_shared_gpu_and_config(
            app,
            width,
            height,
            gpu_context,
            RendererRuntimeConfig {
                backend_preference: fallback_preference,
                ..RendererRuntimeConfig::default()
            },
        )
    }

    /// Creates an `EngineSession` sharing an existing `Arc<krui_renderer::GpuContext>` while
    /// preserving every field of the injected [`RendererRuntimeConfig`].
    #[cfg(feature = "gpu")]
    pub fn with_shared_gpu_and_config(
        app: A,
        width: u32,
        height: u32,
        gpu_context: Option<Arc<GpuContext>>,
        config: RendererRuntimeConfig,
    ) -> Self {
        let (lw, lh) = (width.max(1), height.max(1));
        let limits = GpuResourceLimits::default();
        let renderer = match gpu_context {
            Some(ctx) => {
                AdaptiveRenderer::from_shared_gpu_context_with_config(ctx, lw, lh, limits, config)
            }
            None => AdaptiveRenderer::new_with_config(lw, lh, config, limits),
        };
        Self::init_session(app, renderer, lw, lh)
    }

    /// Borrows the hosted [`HostedApp`].
    #[must_use]
    pub const fn app(&self) -> &A {
        &self.app
    }

    /// Mutably borrows the hosted [`HostedApp`].
    pub fn app_mut(&mut self) -> &mut A {
        &mut self.app
    }

    /// Executes clipboard side effects immediately and returns `(a11y_dirty, window_title)`
    /// without retaining any stale [`ClipboardRequest`] in `self.last_platform`.
    pub(crate) fn drain_platform_side_effects(
        &mut self,
        mut platform: PlatformOutput,
    ) -> (bool, Option<String>) {
        let prev_a11y = self.last_platform.a11y_dirty;
        let prev_title = self.last_platform.window_title.take();
        let clipboard = std::mem::take(&mut platform.clipboard);
        let mut title = platform.window_title.take().or(prev_title);
        let mut a11y_dirty = prev_a11y || platform.a11y_dirty;
        platform.a11y_dirty = false;
        self.last_platform = platform;
        if let Some(mut after_paste) = apply_platform_clipboard(&mut self.app, clipboard) {
            a11y_dirty |= after_paste.a11y_dirty;
            if let Some(t) = after_paste.window_title.take() {
                title = Some(t);
            }
            drop(std::mem::take(&mut after_paste.clipboard));
            after_paste.a11y_dirty = false;
            self.last_platform.merge_from(after_paste);
        }
        (a11y_dirty, title)
    }

    pub(crate) fn absorb_standalone_platform(&mut self, platform: PlatformOutput) {
        let (a11y_dirty, title) = self.drain_platform_side_effects(platform);
        self.last_platform.a11y_dirty = a11y_dirty;
        self.last_platform.window_title = title;
    }

    pub(crate) fn present_frame<R>(
        &mut self,
        now: Timestamp,
        present: impl FnOnce(
            &mut AdaptiveRenderer,
            &FrameCommit,
            &[DamageRect],
            &[ScrollShiftHint],
        ) -> (R, krui_renderer::ComposeOutcome),
    ) -> (R, krui_host_api::NextFrame, PlatformOutput) {
        self.app.commit(now, &mut self.commit_slot);
        if self.commit_slot.did_relayout {
            self.counters.total_relayout_passes =
                self.counters.total_relayout_passes.saturating_add(1);
        }
        self.last_frame_damage.rects.clear();
        self.last_frame_damage
            .rects
            .extend_from_slice(&self.commit_slot.damage.rects);
        self.last_frame_damage.scroll_shift = self.commit_slot.damage.scroll_shift;
        self.last_frame_damage.full_repaint = self.commit_slot.damage.full_repaint;
        let mut full_buf = [DamageRect::default(); 1];
        let (dirty, shifts) = resolve_damage_slices(
            &self.last_frame_damage,
            self.width,
            self.height,
            self.scale_factor,
            &mut full_buf,
        );
        let (result, outcome) = present(&mut self.renderer, &self.commit_slot, dirty, shifts);
        self.record_compose_outcome(outcome, now);
        let mut platform = std::mem::take(&mut self.commit_slot.platform);
        if self.last_compose.was_presented() {
            self.app.note_presented(self.last_compose.presented_at);
            if !self.commit_slot.anims.is_empty() {
                platform.ime = self.app.ime_output();
            }
        }
        let _ = self.app.run_cold(ColdBudget::post_present_small());
        let next_frame = self.commit_slot.next_frame;
        (result, next_frame, platform)
    }

    /// Re-composes the last committed [`FrameCommit`] without invoking [`HostedApp::commit`]
    /// (zero UI turns / zero relayouts during Tier-1 compositor animations or pending glyphs).
    pub(crate) fn compose_only_frame<R>(
        &mut self,
        now: Timestamp,
        compose: impl FnOnce(
            &mut AdaptiveRenderer,
            &FrameCommit,
            Timestamp,
        ) -> (R, krui_renderer::ComposeOutcome),
    ) -> R {
        let (result, outcome) = compose(&mut self.renderer, &self.commit_slot, now);
        self.record_compose_outcome(outcome, now);
        if self.last_compose.was_presented() {
            self.app.note_presented(self.last_compose.presented_at);
        }
        let _ = self.app.run_cold(ColdBudget::post_present_small());
        result
    }

    fn record_compose_outcome(
        &mut self,
        mut outcome: krui_renderer::ComposeOutcome,
        now: Timestamp,
    ) {
        if outcome.needs_retry() {
            self.consecutive_retries = self.consecutive_retries.saturating_add(1).min(5);
            outcome.presented_at = self.last_compose.presented_at;
        } else {
            self.consecutive_retries = 0;
            outcome.presented_at = now;
        }
        self.last_compose = outcome;
    }

    /// Returns the backed-off retry interval after consecutive `Deferred`/`NeedsPrewarm` outcomes.
    pub(crate) fn retry_interval(&self, base: std::time::Duration) -> std::time::Duration {
        let shift = u32::from(self.consecutive_retries.saturating_sub(1).min(4));
        base.saturating_mul(1_u32 << shift)
            .min(std::time::Duration::from_millis(250))
    }

    /// Updates both physical pixel dimensions and display DPI scale factor, keeping
    /// `self.width`/`self.height` logical and passing physical pixels into [`HostedApp::resize`].
    pub fn set_physical_size(&mut self, phys_w: u32, phys_h: u32, scale_factor: f64) {
        let scale = sanitize_scale_f64(scale_factor);
        let pw = phys_w.max(1);
        let ph = phys_h.max(1);
        let logical = PhysicalSize::new(pw, ph).to_logical::<u32>(scale);
        self.scale_factor = scale;
        self.width = logical.width.max(1);
        self.height = logical.height.max(1);
        self.app.resize(
            Size {
                width: pw as f32,
                height: ph as f32,
            },
            scale as f32,
        );
    }

    /// Updates the display DPI scale factor (`ScaleFactorChanged`).
    pub fn set_scale_factor(&mut self, scale_factor: f64) {
        let scale = sanitize_scale_f64(scale_factor);
        self.scale_factor = scale;
        let pw = ((self.width.max(1) as f64) * scale).round().max(1.0) as f32;
        let ph = ((self.height.max(1) as f64) * scale).round().max(1.0) as f32;
        self.app.resize(
            Size {
                width: pw,
                height: ph,
            },
            scale as f32,
        );
    }

    /// Resizes the logical viewport and forwards physical dimensions to [`HostedApp::resize`].
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
        let scale = sanitize_scale_f64(self.scale_factor);
        let pw = ((self.width as f64) * scale).round().max(1.0) as f32;
        let ph = ((self.height as f64) * scale).round().max(1.0) as f32;
        self.app.resize(
            Size {
                width: pw,
                height: ph,
            },
            scale as f32,
        );
    }

    /// Routes and executes a key-down event through [`HostedApp::input`], handling clipboard requests.
    pub fn handle_key_down(&mut self, key_info: &KeyInfo, mods: Mods, repeat: bool) -> bool {
        let outcome = self
            .app
            .input(crate::input_translate::key(key_info.clone(), mods, repeat));
        self.absorb_standalone_platform(outcome.platform);
        outcome.handled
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
        match self.renderer.gpu_context() {
            Some(ctx) => {
                ctx.register_external_texture(id, view);
                true
            }
            _ => false,
        }
    }

    /// Unregisters a previously registered [`ExternalTextureId`] binding.
    #[cfg(feature = "gpu")]
    pub fn unregister_external_texture(&self, id: ExternalTextureId) {
        if let Some(ctx) = self.renderer.gpu_context() {
            ctx.unregister_external_texture(id);
        }
    }

    /// Returns the most recently rendered RGBA framebuffer bytes when supported by the backend.
    pub fn framebuffer_rgba(&mut self) -> Option<&[u8]> {
        self.renderer.framebuffer_rgba()
    }

    /// Advances session time by `dt_seconds`, builds and renders the scene, and returns `FrameTelemetry`.
    pub fn step_frame(&mut self, dt_seconds: f32) -> FrameTelemetry {
        self.step_frame_internal(dt_seconds, false)
    }

    /// Advances session time by `dt_seconds`, renders the scene, and waits for GPU completion.
    pub fn step_frame_with_gpu_wait(&mut self, dt_seconds: f32) -> FrameTelemetry {
        self.step_frame_internal(dt_seconds, true)
    }

    /// Dispatches an `accesskit::ActionRequest` (`Focus`, `Click`, `SetValue`) via neutral conversion.
    pub fn dispatch_accesskit_action(&mut self, request: &accesskit::ActionRequest) -> bool {
        let Some(neutral) = A11yActionRequest::from_accesskit(request) else {
            return false;
        };
        self.app.note_presented(self.last_compose.presented_at);
        let outcome = self.app.input(crate::input_translate::a11y_action(neutral));
        self.absorb_standalone_platform(outcome.platform);
        outcome.handled
    }

    fn step_frame_internal(&mut self, dt_seconds: f32, wait_for_gpu: bool) -> FrameTelemetry {
        let start = Instant::now();
        // Match CoreApp's 100ms frame delta clamp so elapsed_us never drifts ahead of app time.
        let dt = if dt_seconds.is_finite() {
            dt_seconds.clamp(0.0, 0.1)
        } else {
            0.0
        };
        let step_us = (dt * 1_000_000.0).round() as u64;
        self.counters.elapsed_us = self.counters.elapsed_us.saturating_add(step_us);
        self.counters.frame_number = self.counters.frame_number.saturating_add(1);
        let now = Timestamp::from_micros(self.counters.elapsed_us);
        self.app.commit(now, &mut self.commit_slot);
        let layout_ran = self.commit_slot.did_relayout;
        if layout_ran {
            self.counters.total_relayout_passes =
                self.counters.total_relayout_passes.saturating_add(1);
        }
        self.last_frame_damage.rects.clear();
        self.last_frame_damage
            .rects
            .extend_from_slice(&self.commit_slot.damage.rects);
        self.last_frame_damage.scroll_shift = self.commit_slot.damage.scroll_shift;
        self.last_frame_damage.full_repaint = self.commit_slot.damage.full_repaint;
        let platform_copy = std::mem::take(&mut self.commit_slot.platform);
        let mut full_buf = [DamageRect::default(); 1];
        let (dirty, shifts) = resolve_damage_slices(
            &self.last_frame_damage,
            self.width,
            self.height,
            self.scale_factor,
            &mut full_buf,
        );
        let out = self.renderer.compose_scene_with_anims_damaged(
            krui_renderer::CompositorSceneInput {
                scene: &self.commit_slot.scene,
                layers: &self.commit_slot.layers,
                anims: &self.commit_slot.anims,
                now,
            },
            dirty,
            shifts,
        );
        self.record_compose_outcome(out, now);
        if self.last_compose.was_presented() {
            self.app.note_presented(self.last_compose.presented_at);
        }
        let render_stats = out.stats;
        if wait_for_gpu {
            self.renderer.finish_gpu_work();
        }
        let _ = self.app.run_cold(ColdBudget::post_present_small());
        self.absorb_standalone_platform(platform_copy);
        let total_frame_us = start.elapsed().as_micros() as u64;
        FrameTelemetry {
            frame_number: self.counters.frame_number,
            total_frame_us,
            layout_ran,
            total_relayout_passes: self.counters.total_relayout_passes,
            render_stats,
        }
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
                krui_ui_types::FramePacingMode::DisplayNative,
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
                krui_ui_types::FramePacingMode::Uncapped,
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
                krui_ui_types::FramePacingMode::LowLatency,
                true,
                last,
                interval,
                now,
            ),
            ControlFlow::WaitUntil(last + interval)
        );
    }

    #[test]
    fn absorb_standalone_platform_preserves_prior_one_shots_across_calls() {
        let mut session = EngineSession::new(
            krui_core::CoreApp::new(),
            320,
            240,
            krui_scene::RenderBackendPreference::ForceTinySkia,
        );
        let first = PlatformOutput {
            a11y_dirty: true,
            window_title: Some("KRui Headless".into()),
            ..PlatformOutput::default()
        };
        let second = PlatformOutput {
            a11y_dirty: false,
            window_title: None,
            ..PlatformOutput::default()
        };
        session.absorb_standalone_platform(first);
        session.absorb_standalone_platform(second);
        assert!(session.last_platform.a11y_dirty);
        assert_eq!(
            session.last_platform.window_title.as_deref(),
            Some("KRui Headless")
        );
        let (drained_a11y, drained_title) =
            session.drain_platform_side_effects(PlatformOutput::default());
        assert!(drained_a11y);
        assert_eq!(drained_title.as_deref(), Some("KRui Headless"));
        assert!(!session.last_platform.a11y_dirty);
        assert_eq!(session.last_platform.window_title, None);
        assert_eq!(
            session.drain_platform_side_effects(PlatformOutput::default()),
            (false, None)
        );
    }

    struct CountingCommitApp {
        commits: u32,
    }
    impl HostedApp for CountingCommitApp {
        fn poll(&mut self, _: Timestamp) -> krui_host_api::PollOutcome {
            krui_host_api::PollOutcome::default()
        }
        fn commit(&mut self, _: Timestamp, slot: &mut FrameCommit) {
            self.commits += 1;
            slot.scene.primitives.clear();
            slot.scene.prim_layer_ids.clear();
            slot.scene
                .primitives
                .push(krui_scene::DrawPrimitive::PopLayer);
            slot.scene.prim_layer_ids.push(Some(krui_scene::LayerId(1)));
            slot.anims.clear();
            slot.anims.upsert(krui_scene::CompositorAnimSpec {
                layer_id: krui_scene::LayerId(1),
                target: krui_scene::AnimTarget::TranslateX,
                start_at: Timestamp(0),
                duration_us: 1_000_000,
                from: 0.0,
                to: 40.0,
                curve: krui_scene::AnimCurve::Linear,
            });
        }
        fn input(&mut self, _: krui_host_api::HostInputEvent) -> krui_host_api::InputOutcome {
            krui_host_api::InputOutcome::default()
        }
        fn set_waker(&mut self, _: std::sync::Arc<dyn krui_ui_types::UiWaker>) {}
        fn configure(&mut self, _: HostEnvPatch) {}
        fn invalidate_damage(&mut self) {}
        fn trim_idle_memory(&mut self) {}
        fn resize(&mut self, _: Size, _: f32) {}
        fn semantics(&mut self) -> krui_a11y::AccessTree {
            krui_a11y::AccessTree {
                root_id: 0,
                focus_id: 0,
                nodes: Vec::new(),
            }
        }
        fn ime_output(&self) -> krui_host_api::ImeOutput {
            krui_host_api::ImeOutput::default()
        }
    }

    #[test]
    fn compose_only_frame_skips_commit_and_tracks_active_anims() {
        let mut s = EngineSession::new(
            CountingCommitApp { commits: 0 },
            64,
            64,
            RenderBackendPreference::ForceTinySkia,
        );
        let run = |r: &mut AdaptiveRenderer, c: &FrameCommit, ts: Timestamp| {
            (
                (),
                r.compose_scene_with_anims(&c.scene, &c.layers, &c.anims, ts),
            )
        };
        drop(s.present_frame(Timestamp(0), |r, c, _, _| run(r, c, Timestamp(0))));
        assert_eq!(s.app().commits, 1);
        assert!(s.last_compose.active_anims);
        let mid = Timestamp::from_micros(500_000);
        s.compose_only_frame(mid, run);
        assert_eq!(
            (
                s.app().commits,
                s.last_compose.active_anims,
                s.last_compose.presented_at
            ),
            (1, true, mid)
        );
        s.compose_only_frame(Timestamp::from_micros(1_200_000), run);
        assert_eq!((s.app().commits, s.last_compose.active_anims), (1, false));
    }
}
