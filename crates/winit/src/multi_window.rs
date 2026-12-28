//! Shared-GPU multi-window host (`MultiWindowApp`, `WindowSpec`) over isolated [`HostedApp`]s.

use crate::app_icon::AppIcon;
use crate::frame_pacing::{
    absorb_deferred_redraw, apply_window_cursor, touch_phase_from_winit, ResizeCoalescer,
};
use crate::ime_adapter::{sync_window_ime_cursor_area_cached, WinitImeStateCache};
use crate::session::EngineSession;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use krui_host_api::{
    ClipboardRequest, HostInputEvent, HostedApp, InputOutcome, NextFrame, PlatformOutput,
    PollOutcome,
};
#[cfg(feature = "gpu")]
use krui_renderer::GpuContext;
use krui_scene::{RenderBackendPreference, RendererRuntimeConfig};
use krui_style::{CursorStyle, FramePacingMode};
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
            NextFrame::Idle | NextFrame::Immediate => None,
            _ => None,
        };
        absorb_deferred_redraw(&mut self.deferred_redraw_at, deferred_delay, now)
    }

    pub(crate) fn poll_and_absorb(&mut self, now: Instant) -> PollOutcome {
        let now_ts = self.now_ts();
        let mut poll = self.session.app_mut().poll(now_ts);
        let platform = std::mem::take(&mut poll.platform);
        let newly_a11y = self.absorb_platform_output(platform);
        let deferred_due = self.absorb_next_frame(poll.next_frame, now_ts, now);
        poll.needs_frame |= newly_a11y || deferred_due;
        poll
    }

    pub(crate) fn dispatch_input(&mut self, event: HostInputEvent) -> InputOutcome {
        let mut outcome = self.session.app_mut().input(event);
        let had_clipboard = !matches!(outcome.platform.clipboard, ClipboardRequest::None);
        let platform = std::mem::take(&mut outcome.platform);
        let newly_a11y = self.absorb_platform_output(platform);
        if newly_a11y || had_clipboard {
            outcome.needs_frame = true;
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
            self.apply_resize(rw, height_or_one(rh));
        }
        self.last_frame = now;
        let now_ts = self.now_ts();
        let presenter = &mut self.presenter;
        let (_, next_frame, platform) =
            self.session
                .present_frame(now_ts, |renderer, scene, dirty, shifts| {
                    if let Some(p) = presenter {
                        let _ = p.present_scene_damaged(scene, dirty, shifts);
                    } else {
                        let _ = renderer.render_scene_damaged(scene, dirty, shifts);
                    }
                });
        let _ = self.absorb_platform_output(platform);
        let _ = self.absorb_next_frame(next_frame, now_ts, now);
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

    pub(crate) fn handle_pointer_move(&mut self, lx: f32, ly: f32) {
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
        self.sync_cursor_style();
        if drag || hover {
            self.window.request_redraw();
        }
    }
}

const fn height_or_one(h: u32) -> u32 {
    if h == 0 {
        1
    } else {
        h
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
