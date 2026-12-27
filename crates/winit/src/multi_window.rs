//! Shared-GPU multi-window host (`MultiWindowApp`, `WindowSpec`) with isolated per-window `ReactiveSession`s.

use crate::app_icon::AppIcon;
use crate::frame_pacing::{apply_window_cursor, touch_phase_from_winit, ResizeCoalescer};
use crate::ime_adapter::{sync_window_ime_cursor_area_cached, WinitImeStateCache};
use crate::session::EngineSession;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use krui_core::{HoveredCursorKind, Mods, RenderBackendPreference};
#[cfg(feature = "gpu")]
use krui_renderer::GpuContext;
use krui_signals::{RuntimeId, UiWaker};
use krui_style::FramePacingMode;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use winit::event::Touch;
use winit::event_loop::EventLoopProxy;
use winit::window::{Window, WindowId};

/// User event envelope routing per-session async wakes and AccessKit events across multiple windows.
#[derive(Debug)]
pub enum KruiMultiWindowEvent {
    /// Wakes only the window owning `RuntimeId`.
    WakeSession(RuntimeId),
    /// AccessKit accessibility event tagged with its destination `WindowId`.
    AccessKit(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for KruiMultiWindowEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::AccessKit(event)
    }
}

pub(crate) struct SessionUiWaker {
    pub(crate) runtime_id: RuntimeId,
    pub(crate) proxy: EventLoopProxy<KruiMultiWindowEvent>,
}

impl UiWaker for SessionUiWaker {
    fn wake(&self) {
        drop(
            self.proxy
                .send_event(KruiMultiWindowEvent::WakeSession(self.runtime_id)),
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
    pub(crate) build: Box<dyn FnOnce(&mut EngineSession)>,
}

impl WindowSpec {
    /// Creates a new [`WindowSpec`] that populates its isolated [`EngineSession`] via `build`.
    pub fn new(
        title: impl Into<String>,
        width: u32,
        height: u32,
        build: impl FnOnce(&mut EngineSession) + 'static,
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
    Pending,
    Ready,
}

pub(crate) struct ManagedWindow {
    pub(crate) window: Arc<Window>,
    pub(crate) session: EngineSession,
    pub(crate) presenter: Option<DesktopWindowPresenter>,
    pub(crate) a11y_adapter: accesskit_winit::Adapter,
    pub(crate) cursor_pos: (f32, f32),
    pub(crate) is_left_mouse_down: bool,
    pub(crate) is_window_focused: bool,
    pub(crate) mods: Mods,
    pub(crate) cursor_kind: HoveredCursorKind,
    pub(crate) ime_cache: WinitImeStateCache,
    pub(crate) epoch: Instant,
    pub(crate) last_frame: Instant,
    pub(crate) last_touch_time: Instant,
    pub(crate) last_caret_activity: Instant,
    pub(crate) pacing_mode: FramePacingMode,
    pub(crate) resize_coalescer: ResizeCoalescer,
    pub(crate) deferred_redraw_at: Option<Instant>,
    pub(crate) monitor_interval: std::time::Duration,
    pub(crate) a11y_state: A11ySyncState,
}

impl ManagedWindow {
    pub(crate) fn sync_cursor_kind(&mut self) {
        let tree = &mut self.session.tree;
        let next_cursor = self.session.reactive_session.enter(|| {
            tree.flush_pending_restyle_if_dirty();
            tree.hovered_cursor_kind()
        });
        if next_cursor != self.cursor_kind {
            self.cursor_kind = next_cursor;
            apply_window_cursor(&self.window, next_cursor, false);
        }
    }

    pub(crate) fn sync_and_redraw(&mut self) {
        self.sync_cursor_kind();
        sync_window_ime_cursor_area_cached(&self.window, &self.session.tree, &mut self.ime_cache);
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
        let logical = winit::dpi::PhysicalSize::new(width, height)
            .to_logical::<u32>(self.session.scale_factor);
        self.session.width = logical.width.max(1);
        self.session.height = logical.height.max(1);
        let (lw, lh) = (self.session.width as f32, self.session.height as f32);
        let tree = &mut self.session.tree;
        self.session
            .reactive_session
            .enter(|| _ = tree.sync_viewport_and_media(lw, lh));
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
        let dt = now
            .duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(1.0 / 2000.0, 0.05);
        self.last_frame = now;
        let is_drag = self.is_left_mouse_down;
        let session = &mut self.session;
        let (w, h) = (session.width, session.height);
        let (did_relayout, damage) = session.reactive_session.enter(|| {
            let _ = krui_signals::poll_async_tasks();
            if session.clock.has_active_animations() {
                let _ = session.clock.tick(dt);
            }
            session.tree.flush_pending_restyle_if_dirty();
            if session.tree.has_active_transitions() {
                let _ = session.tree.tick_transitions(dt);
            }
            if is_drag && session.tree.is_text_drag_selecting() {
                let _ = session.tree.tick_pointer_drag_autoscroll(dt);
            }
            session
                .tree
                .build_paint_scene_with_damage_into(w, h, &mut session.cached_scene)
        });
        session.last_frame_damage = damage;
        let mut full_buf = [krui_style::DamageRect::default(); 1];
        let (dirty, shifts) = crate::session::resolve_damage_slices(
            &session.last_frame_damage,
            w,
            h,
            session.scale_factor,
            &mut full_buf,
        );
        if let Some(presenter) = &mut self.presenter {
            let _ = presenter.present_scene_damaged(&session.cached_scene, dirty, shifts);
        } else {
            let _ = session
                .renderer
                .render_scene_damaged(&session.cached_scene, dirty, shifts);
        }
        sync_window_ime_cursor_area_cached(&self.window, &session.tree, &mut self.ime_cache);
        let a11y_dirty = did_relayout
            || session.last_frame_damage.full_repaint
            || !session.last_frame_damage.rects.is_empty()
            || self.a11y_state == A11ySyncState::Pending;
        if a11y_dirty {
            if !self.resize_coalescer.has_pending() && !session.tree.has_active_ime_preedit() {
                self.a11y_adapter
                    .update_if_active(|| session.tree.build_a11y_tree_update());
                self.a11y_state = A11ySyncState::Ready;
            } else {
                self.a11y_state = A11ySyncState::Pending;
            }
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
        let scale = if self.session.scale_factor.is_finite() && self.session.scale_factor > 0.0 {
            self.session.scale_factor
        } else {
            1.0
        };
        let x = (touch.location.x / scale) as f32;
        let y = (touch.location.y / scale) as f32;
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        let phase = touch_phase_from_winit(touch.phase);
        if phase == krui_core::TouchPhaseKind::Started {
            self.last_caret_activity = now;
        }
        let tree = &mut self.session.tree;
        let clock = &mut self.session.clock;
        self.session.reactive_session.enter(|| {
            let _ = tree.dispatch_touch(clock, touch.id, phase, (x, y), dt);
        });
        self.sync_and_redraw();
    }

    pub(crate) fn handle_pointer_move(&mut self, lx: f32, ly: f32) {
        self.cursor_pos = (lx, ly);
        let is_down = self.is_left_mouse_down;
        if is_down {
            self.last_caret_activity = Instant::now();
        }
        let mods = self.mods;
        let tree = &mut self.session.tree;
        let (drag, hover, next_cursor) = self.session.reactive_session.enter(|| {
            let d = is_down && tree.dispatch_pointer_drag(lx, ly);
            let h = tree.dispatch_pointer_move_with_mods(lx, ly, mods);
            tree.flush_pending_restyle_if_dirty();
            (d, h, tree.hovered_cursor_kind())
        });
        if next_cursor != self.cursor_kind {
            self.cursor_kind = next_cursor;
            apply_window_cursor(&self.window, next_cursor, false);
        }
        if drag || hover {
            self.window.request_redraw();
        }
    }
}

/// Multi-window desktop application host sharing one `Arc<GpuContext>` across isolated `EngineSession`s.
pub struct MultiWindowApp {
    #[cfg(feature = "gpu")]
    pub(crate) shared_gpu: Option<Arc<GpuContext>>,
    pub(crate) preference: RenderBackendPreference,
    pub(crate) pending_specs: Vec<WindowSpec>,
    pub(crate) windows: HashMap<WindowId, ManagedWindow>,
    pub(crate) runtime_to_window: HashMap<RuntimeId, WindowId>,
}

impl MultiWindowApp {
    /// Creates a multi-window host probing at most one shared `Arc<GpuContext>`.
    pub fn new(preference: RenderBackendPreference) -> Self {
        #[cfg(feature = "gpu")]
        let shared_gpu = match preference {
            RenderBackendPreference::ForceTinySkia
            | RenderBackendPreference::CpuFallback
            | RenderBackendPreference::Hybrid => None,
            RenderBackendPreference::ForceWgpu => GpuContext::try_new(),
            RenderBackendPreference::Auto => {
                if krui_renderer::HybridMode::from_env() == krui_renderer::HybridMode::ForceGpu {
                    GpuContext::try_new()
                } else {
                    None
                }
            }
        };
        #[cfg(not(feature = "gpu"))]
        let _ = preference;
        Self {
            #[cfg(feature = "gpu")]
            shared_gpu,
            preference,
            pending_specs: Vec::new(),
            windows: HashMap::new(),
            runtime_to_window: HashMap::new(),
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
    pub fn build_headless_sessions(&mut self) -> Vec<EngineSession> {
        let specs = std::mem::take(&mut self.pending_specs);
        specs
            .into_iter()
            .map(|spec| {
                #[cfg(feature = "gpu")]
                let mut session = EngineSession::new_isolated_with_shared_gpu(
                    spec.width,
                    spec.height,
                    self.shared_gpu.clone(),
                    self.preference,
                );
                #[cfg(not(feature = "gpu"))]
                let mut session =
                    EngineSession::new_isolated(spec.width, spec.height, self.preference);
                let build = spec.build;
                let (lw, lh) = (session.width as f32, session.height as f32);
                session.reactive_session.clone().enter(|| {
                    let _ = session.tree.sync_viewport_and_media(lw, lh);
                    build(&mut session);
                });
                session
            })
            .collect()
    }
}
