//! Shared-GPU multi-window host (`MultiWindowApp`, `WindowSpec`) over isolated [`HostedApp`]s.

use crate::app_icon::AppIcon;
use crate::frame_pacing::{
    ResizeCoalescer, absorb_deferred_redraw, apply_window_cursor, touch_phase_from_winit,
};
use crate::ime_adapter::{WinitImeStateCache, sync_window_ime_cursor_area_cached};
use crate::session::EngineSession;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use krui_host_api::{
    ClipboardRequest, HostInputEvent, HostedApp, InputOutcome, NextFrame, PlatformOutput,
    PollOutcome,
};
#[cfg(feature = "gpu")]
use krui_renderer::GpuContext;
use krui_scene::{RenderBackendPreference, RendererRuntimeConfig};
use krui_style::CursorStyle;
use krui_ui_types::FramePacingMode;
use krui_ui_types::{Mods, Timestamp, TouchPhaseKind, UiWaker};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::event::Touch;
use winit::event_loop::EventLoopProxy;
use winit::window::{Window, WindowId};

/// User event envelope routing per-window async wakes and AccessKit events across multiple windows.
#[derive(Debug)]
pub enum KruiMultiWindowEvent {
    /// Wakes only the window matching `WindowId`.
    WakeWindow(WindowId),
    /// AccessKit accessibility event tagged with its destination `WindowId`.
    AccessKit(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for KruiMultiWindowEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::AccessKit(event)
    }
}

pub(crate) struct WindowUiWaker {
    pub(crate) window_id: WindowId,
    pub(crate) proxy: EventLoopProxy<KruiMultiWindowEvent>,
}

impl UiWaker for WindowUiWaker {
    fn wake(&self) {
        drop(
            self.proxy
                .send_event(KruiMultiWindowEvent::WakeWindow(self.window_id)),
        );
    }
}

/// Declarative launch specification for one native window inside [`MultiWindowApp`].
pub struct WindowSpec {
    /// Window title displayed in the OS title bar.
    pub title: String,
    /// Initial logical width in pixels.
    pub width: u32,
    /// Initial logical height in pixels.
    pub height: u32,
    /// Optional native taskbar/titlebar icon for this window.
    pub icon: Option<AppIcon>,
    /// Frame pacing / swapchain presentation policy (`LowLatency` by default).
    pub pacing_mode: FramePacingMode,
    pub(crate) build: Box<dyn FnOnce() -> Box<dyn HostedApp>>,
}

impl WindowSpec {
    /// Creates a new [`WindowSpec`] whose factory constructs an isolated [`HostedApp`].
    pub fn new(
        title: impl Into<String>,
        width: u32,
        height: u32,
        build: impl FnOnce() -> Box<dyn HostedApp> + 'static,
    ) -> Self {
        Self {
            title: title.into(),
            width: width.max(1),
            height: height.max(1),
            icon: None,
            pacing_mode: FramePacingMode::default(),
            build: Box::new(build),
        }
    }

    /// Attaches a native window/taskbar icon to this [`WindowSpec`].
    pub fn with_icon(mut self, icon: AppIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Sets the frame pacing and swapchain presentation policy ([`FramePacingMode`]).
    pub fn with_pacing_mode(mut self, pacing_mode: FramePacingMode) -> Self {
        self.pacing_mode = pacing_mode;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommitState {
    Clean,
    Dirty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum A11ySyncState {
    Ready,
    Pending,
}

impl A11ySyncState {
    pub(crate) fn mark_if(&mut self, dirty: bool) {
        if dirty {
            *self = Self::Pending;
        }
    }

    pub(crate) const fn is_pending(self) -> bool {
        matches!(self, Self::Pending)
    }
}

pub(crate) struct ManagedWindow {
    pub(crate) window: Arc<Window>,
    pub(crate) session: EngineSession<Box<dyn HostedApp>>,
    pub(crate) presenter: Option<DesktopWindowPresenter>,
    pub(crate) a11y_adapter: accesskit_winit::Adapter,
    pub(crate) cursor_pos: (f32, f32),
    pub(crate) is_left_mouse_down: bool,
    pub(crate) is_window_focused: bool,
    pub(crate) a11y_state: A11ySyncState,
    pub(crate) commit_state: CommitState,
    pub(crate) mods: Mods,
    pub(crate) cursor_style: CursorStyle,
    pub(crate) ime_cache: WinitImeStateCache,
    pub(crate) epoch: Instant,
    pub(crate) last_frame: Instant,
    pub(crate) last_touch_time: Instant,
    pub(crate) last_caret_activity: Instant,
    pub(crate) pacing_mode: FramePacingMode,
    pub(crate) resize_coalescer: ResizeCoalescer,
    pub(crate) deferred_redraw_at: Option<Instant>,
    pub(crate) monitor_interval: std::time::Duration,
    pub(crate) refresh_estimator: crate::frame_pacing::RefreshRateEstimator,
    pub(crate) pending_cursor_pos: Option<(f32, f32)>,
    pub(crate) pending_wheel_delta: Option<(f32, f32)>,
}

impl ManagedWindow {
    pub(crate) fn now_ts(&self) -> Timestamp {
        Timestamp::from_micros(self.epoch.elapsed().as_micros() as u64)
    }

    pub(crate) fn absorb_platform_output(&mut self, platform: PlatformOutput) -> bool {
        let (a11y_dirty, title) = self.session.drain_platform_side_effects(platform);
        let prev = self.a11y_state.is_pending();
        self.a11y_state.mark_if(a11y_dirty);
        if let Some(t) = title {
            self.window.set_title(&t);
        }
        a11y_dirty && !prev
    }

    pub(crate) fn absorb_next_frame(
        &mut self,
        next: NextFrame,
        now_ts: Timestamp,
        now: Instant,
    ) -> bool {
        let deferred_delay = match next {
            NextFrame::WakeAt(ts) => {
                Some(Duration::from_micros(ts.saturating_duration_since(now_ts)))
            }
            NextFrame::Idle | NextFrame::Active => None,
            _ => None,
        };
        let due = absorb_deferred_redraw(&mut self.deferred_redraw_at, deferred_delay, now);
        if matches!(next, NextFrame::Active) || due {
            self.commit_state = CommitState::Dirty;
        }
        due
    }

    pub(crate) fn poll_and_absorb(&mut self, now: Instant) -> PollOutcome {
        let now_ts = self.now_ts();
        let mut poll = self.session.app_mut().poll(now_ts);
        let platform = std::mem::take(&mut poll.platform);
        let newly_a11y = self.absorb_platform_output(platform);
        let deferred_due = self.absorb_next_frame(poll.next_frame, now_ts, now);
        poll.needs_frame |= newly_a11y || deferred_due;
        if poll.needs_frame || matches!(poll.next_frame, NextFrame::Active) {
            self.commit_state = CommitState::Dirty;
        }
        poll
    }

    pub(crate) fn dispatch_input(&mut self, event: HostInputEvent) -> InputOutcome {
        let presented_at = self.session.last_compose.presented_at;
        self.session.app_mut().note_presented(presented_at);
        let mut outcome = self.session.app_mut().input(event);
        let had_clipboard = !matches!(outcome.platform.clipboard, ClipboardRequest::None);
        let platform = std::mem::take(&mut outcome.platform);
        let newly_a11y = self.absorb_platform_output(platform);
        if newly_a11y || had_clipboard {
            outcome.needs_frame = true;
        }
        if outcome.handled || outcome.needs_frame {
            self.commit_state = CommitState::Dirty;
        }
        outcome
    }

    pub(crate) fn sync_cursor_style(&mut self) {
        let next_cursor = self.session.last_platform.cursor;
        if next_cursor != self.cursor_style {
            self.cursor_style = next_cursor;
            apply_window_cursor(&self.window, next_cursor, false);
        }
    }

    pub(crate) fn sync_and_redraw(&mut self) {
        self.sync_cursor_style();
        sync_window_ime_cursor_area_cached(
            &self.window,
            &self.session.last_platform.ime,
            &mut self.ime_cache,
        );
        if self.window.is_minimized() != Some(true)
            && self.window.inner_size().width > 0
            && self.window.inner_size().height > 0
        {
            self.window.request_redraw();
        }
    }

    pub(crate) fn apply_resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.session
            .set_physical_size(width, height, self.session.scale_factor);
        self.commit_state = CommitState::Dirty;
        if let Some(presenter) = &mut self.presenter {
            presenter.resize(width, height);
        }
    }

    pub(crate) fn handle_redraw(&mut self) {
        if self.window.is_minimized() == Some(true)
            || self.window.inner_size().width == 0
            || self.window.inner_size().height == 0
        {
            return;
        }
        let now = Instant::now();
        if let Some((rw, rh)) = self
            .resize_coalescer
            .take_if_due(now, self.monitor_interval)
        {
            self.apply_resize(rw, rh);
        }
        self.last_frame = now;
        let now_ts = self.now_ts();
        let compose_only = self.commit_state == CommitState::Clean
            && (self.session.last_compose.active_anims
                || self.session.last_compose.pending_glyphs
                || self.session.last_compose.needs_retry());
        let presenter = &mut self.presenter;
        let was_active_anims = self.session.last_compose.active_anims;
        if compose_only {
            self.session.compose_only_frame(now_ts, |r, c, ts| {
                ((), compose_managed_frame(presenter, r, c, ts, (&[], &[])))
            });
        } else {
            let (_, next_frame, platform) = self.session.present_frame(now_ts, |r, c, d, s| {
                ((), compose_managed_frame(presenter, r, c, now_ts, (d, s)))
            });
            let _ = self.absorb_platform_output(platform);
            let deferred_due = self.absorb_next_frame(next_frame, now_ts, now);
            if deferred_due {
                self.commit_state = CommitState::Dirty;
                self.window.request_redraw();
            } else if self.session.last_compose.was_presented()
                && !matches!(next_frame, NextFrame::Active)
            {
                self.commit_state = CommitState::Clean;
            }
        }
        if self.session.last_compose.was_presented() {
            self.refresh_estimator.record_present(Instant::now());
            if crate::frame_pacing::reported_monitor_millihertz(Some(&self.window)).is_none()
                && let Some(est) = self.refresh_estimator.estimated_interval()
            {
                self.monitor_interval = est;
            }
        }
        if compose_only {
            if self.session.last_compose.was_presented()
                && (was_active_anims || self.session.last_compose.active_anims)
            {
                self.session.last_platform.ime = self.session.app().ime_output();
                sync_window_ime_cursor_area_cached(
                    &self.window,
                    &self.session.last_platform.ime,
                    &mut self.ime_cache,
                );
                if !self.resize_coalescer.has_pending()
                    && !self.session.last_platform.ime.state.has_preedit()
                {
                    self.a11y_adapter.update_if_active(|| {
                        self.session.app_mut().semantics().into_accesskit_update()
                    });
                }
            }
            return;
        }
        self.sync_cursor_style();
        sync_window_ime_cursor_area_cached(
            &self.window,
            &self.session.last_platform.ime,
            &mut self.ime_cache,
        );
        if self.a11y_state.is_pending()
            && !self.resize_coalescer.has_pending()
            && !self.session.last_platform.ime.state.has_preedit()
        {
            self.a11y_adapter
                .update_if_active(|| self.session.app_mut().semantics().into_accesskit_update());
            self.a11y_state = A11ySyncState::Ready;
        }
    }

    pub(crate) fn handle_touch(&mut self, touch: Touch) {
        if !touch.location.x.is_finite() || !touch.location.y.is_finite() {
            return;
        }
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_touch_time)
            .as_secs_f32()
            .clamp(0.0001, 0.05);
        self.last_touch_time = now;
        let scale = crate::session::sanitize_scale_f64(self.session.scale_factor);
        let x = (touch.location.x / scale) as f32;
        let y = (touch.location.y / scale) as f32;
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        let phase = touch_phase_from_winit(touch.phase);
        if phase == TouchPhaseKind::Started {
            self.last_caret_activity = now;
        }
        drop(self.dispatch_input(crate::input_translate::touch(
            crate::input_translate::TouchInput {
                id: touch.id,
                phase,
                x,
                y,
                dt_secs: dt,
            },
        )));
        self.sync_and_redraw();
    }

    pub(crate) fn flush_pending_cursor_move(&mut self) -> bool {
        let Some((lx, ly)) = self.pending_cursor_pos.take() else {
            return false;
        };
        self.cursor_pos = (lx, ly);
        let is_down = self.is_left_mouse_down;
        if is_down {
            self.last_caret_activity = Instant::now();
        }
        let mods = self.mods;
        let drag = is_down
            && self
                .dispatch_input(crate::input_translate::pointer_drag(
                    crate::input_translate::PointerMoveInput { x: lx, y: ly, mods },
                ))
                .handled;
        let hover = self
            .dispatch_input(crate::input_translate::pointer_move(
                crate::input_translate::PointerMoveInput { x: lx, y: ly, mods },
            ))
            .handled;
        drag || hover
    }

    pub(crate) fn flush_pending_wheel(&mut self) -> bool {
        let Some((dx, dy)) = self.pending_wheel_delta.take() else {
            return false;
        };
        let (cx, cy) = self.cursor_pos;
        self.dispatch_input(crate::input_translate::wheel(
            crate::input_translate::WheelInput {
                x: cx,
                y: cy,
                dx,
                dy,
                mods: self.mods,
            },
        ))
        .handled
    }

    pub(crate) fn flush_pending_pointer_input(&mut self) {
        let move_dirty = self.flush_pending_cursor_move();
        let wheel_dirty = self.flush_pending_wheel();
        if move_dirty || wheel_dirty {
            self.sync_cursor_style();
            self.window.request_redraw();
        }
    }

    pub(crate) fn handle_pointer_move(&mut self, lx: f32, ly: f32) {
        if self.flush_pending_wheel() {
            self.sync_cursor_style();
            self.window.request_redraw();
        }
        self.pending_cursor_pos = Some((lx, ly));
    }
}

fn compose_managed_frame(
    presenter: &mut Option<DesktopWindowPresenter>,
    renderer: &mut krui_renderer::AdaptiveRenderer,
    commit: &krui_host_api::FrameCommit,
    now_ts: Timestamp,
    (dirty, shifts): (&[krui_ui_types::DamageRect], &[krui_scene::ScrollShiftHint]),
) -> krui_renderer::ComposeOutcome {
    let input = krui_renderer::CompositorSceneInput {
        scene: &commit.scene,
        layers: &commit.layers,
        anims: &commit.anims,
        now: now_ts,
    };
    if let Some(p) = presenter {
        if p.needs_prewarm() {
            p.prewarm();
            return krui_renderer::ComposeOutcome {
                presented_at: now_ts,
                readiness: krui_renderer::SurfaceReadiness::NeedsPrewarm,
                status: krui_renderer::PresentStatus::Deferred,
                ..krui_renderer::ComposeOutcome::default()
            };
        }
        p.present_scene_with_anims_damaged(input, dirty, shifts)
    } else {
        renderer.compose_scene_with_anims_damaged(input, dirty, shifts)
    }
}

/// Multi-window desktop application host sharing one `Arc<GpuContext>` across isolated `EngineSession`s.
pub struct MultiWindowApp {
    #[cfg(feature = "gpu")]
    pub(crate) shared_gpu: Option<Arc<GpuContext>>,
    pub(crate) renderer_config: RendererRuntimeConfig,
    pub(crate) pending_specs: Vec<WindowSpec>,
    pub(crate) windows: HashMap<WindowId, ManagedWindow>,
}

impl MultiWindowApp {
    /// Creates a multi-window host probing at most one shared `Arc<GpuContext>`.
    pub fn new(preference: RenderBackendPreference) -> Self {
        Self::with_config(RendererRuntimeConfig {
            backend_preference: preference,
            ..RendererRuntimeConfig::default()
        })
    }

    /// Creates a multi-window host using an explicit injected [`RendererRuntimeConfig`].
    pub fn with_config(renderer_config: RendererRuntimeConfig) -> Self {
        #[cfg(feature = "gpu")]
        let shared_gpu = match renderer_config.backend_preference {
            RenderBackendPreference::ForceTinySkia
            | RenderBackendPreference::CpuFallback
            | RenderBackendPreference::Hybrid => None,
            RenderBackendPreference::ForceWgpu | RenderBackendPreference::Auto => {
                GpuContext::try_new_with_config(renderer_config)
            }
        };
        Self {
            #[cfg(feature = "gpu")]
            shared_gpu,
            renderer_config,
            pending_specs: Vec::new(),
            windows: HashMap::new(),
        }
    }

    /// Returns the shared `Arc<GpuContext>` if GPU initialization succeeded.
    #[cfg(feature = "gpu")]
    pub fn shared_gpu_context(&self) -> Option<Arc<GpuContext>> {
        self.shared_gpu.clone()
    }

    /// Queues a window specification to be spawned when the event loop starts or headlessly built.
    pub fn add_window(&mut self, spec: WindowSpec) {
        self.pending_specs.push(spec);
    }

    /// Instantiates all queued windows into isolated headless [`EngineSession`]s sharing `shared_gpu`.
    pub fn build_headless_sessions(&mut self) -> Vec<EngineSession<Box<dyn HostedApp>>> {
        let specs = std::mem::take(&mut self.pending_specs);
        specs
            .into_iter()
            .map(|spec| {
                let app = (spec.build)();
                #[cfg(feature = "gpu")]
                let session = EngineSession::with_shared_gpu_and_config(
                    app,
                    spec.width,
                    spec.height,
                    self.shared_gpu.clone(),
                    self.renderer_config,
                );
                #[cfg(not(feature = "gpu"))]
                let session =
                    EngineSession::with_config(app, spec.width, spec.height, self.renderer_config);
                session
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_host_api::{FrameCommit, HostEnvPatch, ImeOutput, PlatformOutput};
    use krui_scene::{
        AnimCurve, AnimTarget, CompositorAnimBatch, CompositorAnimSpec, DrawPrimitive, LayerId,
        LayerProps, PaintScene,
    };
    use krui_style::{Affine2, Color, LayoutRect};

    #[test]
    fn compose_managed_frame_skips_commit_while_anim_active() {
        struct AnimApp {
            scene: PaintScene,
            commits: u32,
        }
        impl HostedApp for AnimApp {
            fn set_waker(&mut self, _waker: Arc<dyn UiWaker>) {}
            fn resize(&mut self, _size: krui_ui_types::Size, _scale: f32) {}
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
                self.commits += 1;
                slot.scene.copy_from_reusing_capacity(&self.scene);
                slot.layers.clear();
                slot.layers.upsert(LayerProps::identity(LayerId(1)));
                slot.anims = CompositorAnimBatch::default();
                slot.anims.specs.push(CompositorAnimSpec {
                    layer_id: LayerId(1),
                    target: AnimTarget::TranslateX,
                    start_at: Timestamp::from_micros(0),
                    duration_us: 100_000,
                    from: 0.0,
                    to: 100.0,
                    curve: AnimCurve::Linear,
                });
                slot.damage.full_repaint = true;
                slot.next_frame = NextFrame::Idle;
                slot.platform = PlatformOutput::default();
            }
            fn semantics(&mut self) -> krui_a11y::AccessTree {
                krui_a11y::AccessTree {
                    root_id: 1,
                    focus_id: 1,
                    nodes: Vec::new(),
                }
            }
            fn ime_output(&self) -> ImeOutput {
                ImeOutput::default()
            }
        }
        let mut scene = PaintScene::new(160, 120, Color::BLACK);
        scene.primitives.push(DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 10.0,
                y: 10.0,
                width: 20.0,
                height: 20.0,
            },
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::WHITE,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: None,
        });
        scene.prim_layer_ids.push(Some(LayerId(1)));
        let mut session = EngineSession::new(
            AnimApp { scene, commits: 0 },
            160,
            120,
            RenderBackendPreference::ForceTinySkia,
        );
        let mut presenter = None;
        let mut commit_state = CommitState::Dirty;
        let t1 = Timestamp::from_micros(16_000);
        let (_, next, _) = session.present_frame(t1, |r, c, d, s| {
            ((), compose_managed_frame(&mut presenter, r, c, t1, (d, s)))
        });
        if session.last_compose.was_presented() && !matches!(next, NextFrame::Active) {
            commit_state = CommitState::Clean;
        }
        assert_eq!(commit_state, CommitState::Clean);
        assert!(session.last_compose.active_anims);
        for us in [32_000_u64, 48_000, 64_000] {
            let ts = Timestamp::from_micros(us);
            assert!(commit_state == CommitState::Clean && session.last_compose.active_anims);
            session.compose_only_frame(ts, |r, c, t| {
                (
                    (),
                    compose_managed_frame(&mut presenter, r, c, t, (&[], &[])),
                )
            });
        }
        assert_eq!(session.app().commits, 1);
    }
}
