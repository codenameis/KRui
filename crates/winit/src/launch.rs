//! Interactive desktop window entrypoints (`run_app_window*`).

use crate::app_icon::WindowOptions;
use crate::frame_pacing::{
    KruiWinitEvent, NoopWindowHooks, ResizeCoalescer, WindowEventHooks, WinitProxyUiWaker,
    WinitWakeHandle,
};
use crate::ime_adapter::WinitImeStateCache;
use crate::session::EngineSession;
use crate::tray_host::install_tray_event_forwarders;
use crate::window_loop::host::{
    PointerLockState, RepaintMode, StandardWindowHost, WindowVisibility,
};
use krui_host_api::{HostedApp, NextFrame};
use krui_style::CursorStyle;
use krui_ui_types::{Mods, Timestamp};
use std::sync::Arc;
use std::time::Instant;
use winit::event_loop::EventLoop;

/// Launches an interactive native desktop window for `session`.
pub fn run_app_window<A: HostedApp>(title: &str, session: EngineSession<A>) {
    run_app_window_with_hooks(title, session, NoopWindowHooks);
}

/// Launches an interactive native desktop window with custom [`WindowEventHooks`].
pub fn run_app_window_with_hooks<A: HostedApp, H: WindowEventHooks<A>>(
    title: &str,
    session: EngineSession<A>,
    hooks: H,
) {
    run_app_window_with_options(title, session, hooks, WindowOptions::default());
}

/// Runs an explicit headless session for `frames` frames without spawning an OS window.
pub fn run_headless_session<A: HostedApp, H: WindowEventHooks<A>>(
    session: &mut EngineSession<A>,
    hooks: &mut H,
    frames: usize,
) {
    let total = frames.max(1);
    let mut elapsed_us = 0_u64;
    for _ in 0..total {
        let poll = session.app_mut().poll(Timestamp::from_micros(elapsed_us));
        session.absorb_standalone_platform(poll.platform);
        let _ = hooks.on_turn_flush(session);
        let _ = session.step_frame(1.0 / 120.0);
        elapsed_us = elapsed_us.saturating_add(8_333);
    }
}

/// Launches an interactive native desktop window with [`WindowEventHooks`] and [`WindowOptions`].
pub fn run_app_window_with_options<A: HostedApp, H: WindowEventHooks<A>>(
    title: &str,
    mut session: EngineSession<A>,
    mut hooks: H,
    options: WindowOptions,
) {
    let Ok(event_loop) = EventLoop::<KruiWinitEvent>::with_user_event().build() else {
        eprintln!("krui-winit: failed to build event loop; running headless fallback");
        let _ = hooks.on_turn_flush(&mut session);
        let _ = session.step_frame(1.0 / 120.0);
        return;
    };
    let proxy = event_loop.create_proxy();
    hooks.on_wake_handle_ready(WinitWakeHandle::new(proxy.clone()));
    if options.tray.is_some() {
        install_tray_event_forwarders(&proxy);
    }
    session
        .app_mut()
        .set_waker(Arc::new(WinitProxyUiWaker::new(proxy.clone())));
    let _ = hooks.on_turn_flush(&mut session);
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
        a11y_dirty: false,
        last_next_frame: NextFrame::Idle,
        hook_pointer_buttons: 0,
        visibility: if start_hidden {
            WindowVisibility::Hidden
        } else {
            WindowVisibility::Focused
        },
        mods: Mods::default(),
        current_cursor_style: CursorStyle::Default,
        pointer_lock: PointerLockState::Inactive,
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
        repaint_mode: RepaintMode::Normal,
        #[cfg(feature = "gpu")]
        wgpu_upgrade_state: crate::window_loop::host::WgpuUpgradeState::Idle,
    };
    drop(host.poll_and_absorb(now));
    if let Err(err) = event_loop.run_app(&mut host) {
        eprintln!("krui-winit: window event loop exited with error: {err}");
    }
    host.tray_host = None;
}
