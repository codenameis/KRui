//! Interactive desktop window entrypoints (`run_app_window*`).

use crate::frame_pacing::{
    KruiWinitEvent, NoopWindowHooks, WindowEventHooks, WinitProxyUiWaker, WinitWakeHandle,
};
use crate::session::EngineSession;
use crate::tray::WindowOptions;
use crate::tray_host::install_tray_event_forwarders;
use crate::window_loop::host::StandardWindowHost;
use krui_host_api::HostedApp;
use krui_ui_types::Timestamp;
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
    let mut host = StandardWindowHost::new(title, session, hooks, options, proxy, now);
    drop(host.poll_and_absorb(now));
    if let Err(err) = event_loop.run_app(&mut host) {
        eprintln!("krui-winit: window event loop exited with error: {err}");
    }
    host.platform.shutdown_tray();
}
