//! Event-loop runner and per-window dispatch helpers for [`MultiWindowApp`].

mod event_dispatch;
use event_dispatch::{
    dispatch_managed_window_event, handle_accesskit_event, step_managed_window_wait,
};

use crate::frame_pacing::ResizeCoalescer;
use crate::ime_adapter::{WinitImeStateCache, sync_window_ime_cursor_area_cached};
use crate::multi_window::{
    A11ySyncState, CommitState, KruiMultiWindowEvent, ManagedWindow, MultiWindowApp, WindowUiWaker,
};
use crate::session::EngineSession;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use krui_host_api::{HostEnvPatch, HostedApp};
use krui_scene::GpuResourceLimits;
use krui_style::CursorStyle;
use krui_ui_types::FramePacingMode;
use krui_ui_types::{Mods, UiWaker};
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

pub(crate) struct MultiWindowRunner {
    pub(crate) app: MultiWindowApp,
    pub(crate) proxy: EventLoopProxy<KruiMultiWindowEvent>,
}

impl MultiWindowApp {
    /// Runs the native multi-window event loop until all windows are closed.
    pub fn run(mut self) {
        let Ok(event_loop) = EventLoop::<KruiMultiWindowEvent>::with_user_event().build() else {
            eprintln!(
                "krui-winit: failed to build multi-window event loop; running headless fallback"
            );
            drop(self.build_headless_sessions());
            return;
        };
        let proxy = event_loop.create_proxy();
        let mut runner = MultiWindowRunner { app: self, proxy };
        if let Err(err) = event_loop.run_app(&mut runner) {
            eprintln!("krui-winit: multi-window event loop exited with error: {err}");
        }
    }
}

impl MultiWindowRunner {
    fn spawn_pending_windows(&mut self, event_loop: &ActiveEventLoop) {
        let specs = std::mem::take(&mut self.app.pending_specs);
        for spec in specs {
            let attrs = Window::default_attributes()
                .with_title(&spec.title)
                .with_visible(false)
                .with_inner_size(LogicalSize::new(spec.width, spec.height));
            let attrs = crate::app_icon::apply_window_icon(attrs, spec.icon.as_ref());
            let win = match event_loop.create_window(attrs) {
                Ok(w) => w,
                Err(err) => {
                    eprintln!(
                        "krui-winit: failed to create window `{}`: {err}",
                        spec.title
                    );
                    continue;
                }
            };
            let win_id = win.id();
            let mut app = (spec.build)();
            let waker: Arc<dyn UiWaker> = Arc::new(WindowUiWaker {
                window_id: win_id,
                proxy: self.proxy.clone(),
            });
            app.set_waker(waker);
            #[cfg(feature = "gpu")]
            let session = EngineSession::with_shared_gpu_and_config(
                app,
                spec.width,
                spec.height,
                self.app.shared_gpu.clone(),
                self.app.renderer_config,
            );
            #[cfg(not(feature = "gpu"))]
            let session =
                EngineSession::with_config(app, spec.width, spec.height, self.app.renderer_config);
            self.finish_window_mount(win, session, spec.pacing_mode);
        }
    }

    fn finish_window_mount(
        &mut self,
        win: Window,
        mut session: EngineSession<Box<dyn HostedApp>>,
        pacing_mode: FramePacingMode,
    ) {
        let scale = win.scale_factor();
        let phys = win.inner_size();
        session.set_physical_size(phys.width, phys.height, scale);
        if let Some(scheme) = win.theme().map(crate::frame_pacing::map_winit_theme) {
            session.app_mut().configure(HostEnvPatch {
                color_scheme: Some(scheme),
                ..HostEnvPatch::default()
            });
        }
        let arc_win = Arc::new(win);
        let win_id = arc_win.id();
        let monitor_interval = crate::frame_pacing::active_monitor_interval(Some(&arc_win));
        let a11y_adapter =
            accesskit_winit::Adapter::with_event_loop_proxy(&arc_win, self.proxy.clone());
        arc_win.set_visible(true);
        let presenter = DesktopWindowPresenter::try_create_with_pacing(
            arc_win.clone(),
            &session.renderer,
            phys.width.max(1),
            phys.height.max(1),
            GpuResourceLimits::default(),
            pacing_mode,
        );
        let now = Instant::now();
        let mut mw = ManagedWindow {
            window: arc_win,
            session,
            presenter,
            a11y_adapter,
            cursor_pos: (0.0, 0.0),
            is_left_mouse_down: false,
            is_window_focused: true,
            a11y_state: A11ySyncState::Ready,
            commit_state: CommitState::Dirty,
            mods: Mods::default(),
            cursor_style: CursorStyle::Default,
            ime_cache: WinitImeStateCache::default(),
            epoch: now,
            last_frame: now,
            last_touch_time: now,
            last_caret_activity: now,
            pacing_mode,
            resize_coalescer: ResizeCoalescer::new(now),
            deferred_redraw_at: None,
            monitor_interval,
            refresh_estimator: crate::frame_pacing::RefreshRateEstimator::new(),
            pending_cursor_pos: None,
            pending_wheel_delta: None,
        };
        drop(mw.poll_and_absorb(now));
        sync_window_ime_cursor_area_cached(
            &mw.window,
            &mw.session.last_platform.ime,
            &mut mw.ime_cache,
        );
        mw.window.request_redraw();
        self.app.windows.insert(win_id, mw);
    }

    fn close_window(&mut self, event_loop: &ActiveEventLoop, window_id: WindowId) {
        drop(self.app.windows.remove(&window_id));
        if self.app.windows.is_empty() {
            event_loop.exit();
        }
    }
}

impl ApplicationHandler<KruiMultiWindowEvent> for MultiWindowRunner {
    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        for mw in self.app.windows.values_mut() {
            mw.presenter = None;
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        for mw in self.app.windows.values_mut() {
            if mw.presenter.is_none() {
                let phys = mw.window.inner_size();
                mw.presenter = DesktopWindowPresenter::try_create_with_pacing(
                    mw.window.clone(),
                    &mw.session.renderer,
                    phys.width.max(1),
                    phys.height.max(1),
                    GpuResourceLimits::default(),
                    mw.pacing_mode,
                );
                mw.commit_state = CommitState::Dirty;
                mw.window.request_redraw();
            }
        }
        self.spawn_pending_windows(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let mut any_poll = false;
        let mut earliest_until: Option<Instant> = None;
        for mw in self.app.windows.values_mut() {
            match step_managed_window_wait(mw, now) {
                ControlFlow::Poll => any_poll = true,
                ControlFlow::WaitUntil(t) => {
                    earliest_until = Some(earliest_until.map_or(t, |cur| cur.min(t)));
                }
                ControlFlow::Wait => {}
            }
        }
        let next_flow = if any_poll {
            ControlFlow::Poll
        } else {
            earliest_until.map_or(ControlFlow::Wait, ControlFlow::WaitUntil)
        };
        event_loop.set_control_flow(next_flow);
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: KruiMultiWindowEvent) {
        match event {
            KruiMultiWindowEvent::WakeWindow(wid) => {
                if let Some(mw) = self.app.windows.get_mut(&wid) {
                    mw.commit_state = CommitState::Dirty;
                    drop(mw.poll_and_absorb(Instant::now()));
                    mw.sync_and_redraw();
                }
            }
            KruiMultiWindowEvent::AccessKit(ak) => handle_accesskit_event(self, ak),
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if matches!(event, WindowEvent::CloseRequested) {
            self.close_window(event_loop, window_id);
            return;
        }
        let Some(mw) = self.app.windows.get_mut(&window_id) else {
            return;
        };
        mw.a11y_adapter.process_event(&mw.window, &event);
        dispatch_managed_window_event(mw, event);
    }
}
