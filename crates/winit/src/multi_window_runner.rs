//! Event-loop runner and per-window dispatch helpers for [`MultiWindowApp`].

mod event_dispatch;
use event_dispatch::{
    dispatch_managed_window_event, handle_accesskit_event, step_managed_window_wait,
};

use crate::frame_pacing::ResizeCoalescer;
use crate::ime_adapter::{sync_window_ime_cursor_area_cached, WinitImeStateCache};
use crate::multi_window::{KruiMultiWindowEvent, ManagedWindow, MultiWindowApp, SessionUiWaker};
use crate::session::EngineSession;
use crate::softbuffer_presenter::DesktopWindowPresenter;
use krui_core::{GpuResourceLimits, HoveredCursorKind, Mods};
use krui_signals::{RuntimeId, UiWaker};
use krui_style::FramePacingMode;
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
            #[cfg(feature = "gpu")]
            let mut session = EngineSession::new_isolated_with_shared_gpu(
                spec.width,
                spec.height,
                self.app.shared_gpu.clone(),
                self.app.preference,
            );
            #[cfg(not(feature = "gpu"))]
            let mut session =
                EngineSession::new_isolated(spec.width, spec.height, self.app.preference);
            let runtime_id = session.reactive_session.id();
            let waker: Arc<dyn UiWaker> = Arc::new(SessionUiWaker {
                runtime_id,
                proxy: self.proxy.clone(),
            });
            let build = spec.build;
            let pacing_mode = spec.pacing_mode;
            session.reactive_session.clone().enter(|| {
                krui_signals::set_ui_waker(Some(waker));
                build(&mut session);
            });
            self.finish_window_mount(win, session, runtime_id, pacing_mode);
        }
    }

    fn finish_window_mount(
        &mut self,
        win: Window,
        mut session: EngineSession,
        runtime_id: RuntimeId,
        pacing_mode: FramePacingMode,
    ) {
        let scale = win.scale_factor();
        session.set_scale_factor(scale);
        let phys = win.inner_size();
        let logical = phys.to_logical::<u32>(scale);
        session.width = logical.width.max(1);
        session.height = logical.height.max(1);
        let theme_scheme = win.theme().map(crate::frame_pacing::map_winit_theme);
        let (lw, lh) = (session.width as f32, session.height as f32);
        let tree = &mut session.tree;
        session.reactive_session.enter(|| {
            if let Some(scheme) = theme_scheme {
                tree.set_system_color_scheme(scheme);
            }
            let _ = tree.sync_viewport_and_media(lw, lh);
        });
        let arc_win = Arc::new(win);
        let win_id = arc_win.id();
        let monitor_interval = crate::frame_pacing::active_monitor_interval(Some(&arc_win));
        let a11y_adapter =
            accesskit_winit::Adapter::with_event_loop_proxy(&arc_win, self.proxy.clone());
        arc_win.set_visible(true);
        let presenter = DesktopWindowPresenter::try_create_with_pacing(
            arc_win.clone(),
            &session,
            phys.width.max(1),
            phys.height.max(1),
            GpuResourceLimits::default(),
            pacing_mode,
        );
        let mut ime_cache = WinitImeStateCache::default();
        sync_window_ime_cursor_area_cached(&arc_win, &session.tree, &mut ime_cache);
        arc_win.request_redraw();
        let now = Instant::now();
        self.app.runtime_to_window.insert(runtime_id, win_id);
        self.app.windows.insert(
            win_id,
            ManagedWindow {
                window: arc_win,
                session,
                presenter,
                a11y_adapter,
                cursor_pos: (0.0, 0.0),
                is_left_mouse_down: false,
                is_window_focused: true,
                mods: Mods::default(),
                cursor_kind: HoveredCursorKind::Default,
                ime_cache,
                epoch: now,
                last_frame: now,
                last_touch_time: now,
                last_caret_activity: now,
                pacing_mode,
                resize_coalescer: ResizeCoalescer::new(now),
                deferred_redraw_at: None,
                monitor_interval,
                a11y_state: crate::multi_window::A11ySyncState::Pending,
            },
        );
    }

    fn close_window(&mut self, event_loop: &ActiveEventLoop, window_id: WindowId) {
        if let Some(mw) = self.app.windows.remove(&window_id) {
            let rid = mw.session.reactive_session.id();
            self.app.runtime_to_window.remove(&rid);
            let isolated_session = mw.session.reactive_session.clone();
            isolated_session.enter(|| krui_signals::set_ui_waker(None));
            drop(mw);
            isolated_session.reset();
        }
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
                    &mw.session,
                    phys.width.max(1),
                    phys.height.max(1),
                    GpuResourceLimits::default(),
                    mw.pacing_mode,
                );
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
            KruiMultiWindowEvent::WakeSession(rid) => {
                if let Some(&wid) = self.app.runtime_to_window.get(&rid) {
                    if let Some(mw) = self.app.windows.get_mut(&wid) {
                        mw.session
                            .reactive_session
                            .enter(|| _ = krui_signals::poll_async_tasks());
                        mw.sync_and_redraw();
                    }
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
