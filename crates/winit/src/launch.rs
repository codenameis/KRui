//! Interactive desktop window entrypoints (`run_app_window*`).

use crate::app_icon::WindowOptions;
use crate::frame_pacing::{
    KruiWinitEvent, NoopWindowHooks, ResizeCoalescer, WindowEventHooks, WinitProxyUiWaker,
    WinitWakeHandle,
};
use crate::ime_adapter::WinitImeStateCache;
use crate::session::EngineSession;
use crate::tray_host::install_tray_event_forwarders;
use crate::window_loop::host::{StandardWindowHost, WindowVisibility};
use krui_core::{HoveredCursorKind, Mods};
use std::sync::Arc;
use std::time::Instant;
use winit::event_loop::EventLoop;

/// Launches an interactive native desktop window for `session`.
pub fn run_app_window(title: &str, session: EngineSession) {
    run_app_window_with_hooks(title, session, NoopWindowHooks);
}

/// Launches an interactive native desktop window with custom [`WindowEventHooks`].
pub fn run_app_window_with_hooks<H: WindowEventHooks>(
    title: &str,
    session: EngineSession,
    hooks: H,
) {
    run_app_window_with_options(title, session, hooks, WindowOptions::default());
}

/// Runs an explicit headless session for `frames` frames without spawning an OS window.
pub fn run_headless_session<H: WindowEventHooks>(
    session: &mut EngineSession,
    hooks: &mut H,
    frames: usize,
) {
    let total = frames.max(1);
    for _ in 0..total {
        let rs = session.reactive_session.clone();
        let _ = rs.enter(|| {
            let _polled = krui_signals::poll_async_tasks();
            hooks.on_turn_flush(session)
        });
        let _ = session.step_frame(1.0 / 120.0);
    }
}

/// Launches an interactive native desktop window with [`WindowEventHooks`] and [`WindowOptions`].
pub fn run_app_window_with_options<H: WindowEventHooks>(
    title: &str,
    mut session: EngineSession,
    mut hooks: H,
    options: WindowOptions,
) {
    let Ok(event_loop) = EventLoop::<KruiWinitEvent>::with_user_event().build() else {
        eprintln!("krui-winit: failed to build event loop; running headless fallback");
        let rs = session.reactive_session.clone();
        let _ = rs.enter(|| hooks.on_turn_flush(&mut session));
        let _ = session.step_frame(1.0 / 120.0);
        return;
    };
    let proxy = event_loop.create_proxy();
    hooks.on_wake_handle_ready(WinitWakeHandle::new(proxy.clone()));
    if options.tray.is_some() {
        install_tray_event_forwarders(&proxy);
    }
    session.reactive_session.enter(|| {
        krui_signals::set_ui_waker(Some(Arc::new(WinitProxyUiWaker::new(proxy.clone()))));
    });
    let rs = session.reactive_session.clone();
    let _ = rs.enter(|| {
        let _polled = krui_signals::poll_async_tasks();
        hooks.on_turn_flush(&mut session)
    });
    let now = Instant::now();
    let start_hidden = options.start_hidden;
    let mut host = StandardWindowHost {
        base_title: title.to_string(),
        last_window_title: title.to_string(),
        session,
        hooks,
        options,
        window: None,
        presenter: None,
        a11y_adapter: None,
        tray_host: None,
        proxy,
        cursor_pos: (0.0, 0.0),
        is_left_mouse_down: false,
        hook_pointer_buttons: 0,
        visibility: if start_hidden {
            WindowVisibility::Hidden
        } else {
            WindowVisibility::Focused
        },
        mods: Mods::default(),
        current_cursor_kind: HoveredCursorKind::Default,
        pointer_lock: crate::window_loop::host::PointerLockState::Inactive,
        ime_cache: WinitImeStateCache::default(),
        epoch: now,
        last_frame: now,
        last_touch_time: now,
        last_caret_activity: now,
        resize_coalescer: ResizeCoalescer::new(now),
        cached_monitor_interval: std::time::Duration::from_micros(16_667),
        last_resize_event: None,
        last_present_activity: Some(now),
        deferred_redraw_at: None,
        pending_cursor_pos: None,
        pending_wheel_delta: None,
        repaint_mode: crate::window_loop::host::RepaintMode::Normal,
        #[cfg(feature = "gpu")]
        wgpu_upgrade_state: crate::window_loop::host::WgpuUpgradeState::Idle,
    };
    if let Err(err) = event_loop.run_app(&mut host) {
        eprintln!("krui-winit: window event loop exited with error: {err}");
    }
    host.tray_host = None;
    host.session
        .reactive_session
        .enter(|| krui_signals::set_ui_waker(None));
}
