//! # `krui-winit`
//!
//! Desktop `winit` window host, `softbuffer` CPU window blitter, `EventLoopProxy` `UiWaker`,
//! `accesskit_winit::Adapter`, `arboard` OS clipboard, and `EngineSession`.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

pub mod app_icon;
pub mod clipboard;
mod cursor_routing;
mod frame_pacing;
pub mod ime_adapter;
mod input_translate;
pub mod launch;
pub mod multi_window;
mod multi_window_runner;
pub mod session;
pub mod softbuffer_presenter;
pub mod tray;
pub mod tray_host;
pub mod window_loop;

pub use app_icon::{AppIcon, AppIconError, CloseBehavior, MAX_ICON_DIMENSION};
pub use clipboard::{get_clipboard_text, set_clipboard_text};
pub use frame_pacing::{
    compute_idle_control_flow, compute_idle_control_flow_with_interval,
    compute_paced_idle_control_flow, compute_tray_aware_idle_control_flow,
    compute_tray_aware_idle_control_flow_with_interval, compute_window_idle_control_flow,
    compute_window_idle_control_flow_with_interval, key_info_from_logical_key, key_info_from_winit,
    monitor_refresh_interval, touch_phase_from_winit, AnimationActivity, CaretBlinkState,
    IdleControlInput, IdlePacingInput, InputFocusState, KruiWinitEvent, ResizeCoalescer,
    TrayIdleState, TrayWindowVisibility, WindowEventHooks, WindowFocusState, WindowIdleInput,
    WinitWakeHandle, CARET_BLINK_IDLE_TIMEOUT, FRAME_PACE_120HZ,
};
pub use ime_adapter::{
    ime_event_from_winit, sync_ime_host_with_sink, sync_ime_output_to_host,
    sync_window_ime_cursor_area, sync_window_ime_cursor_area_cached, ImePlatformSink,
    RecordedImeOp, RecordedImeSink, WinitImeStateCache, WinitTextInputHost,
};
pub use krui_style::FramePacingMode;
pub use launch::{
    run_app_window, run_app_window_with_hooks, run_app_window_with_options, run_headless_session,
};
pub use multi_window::{KruiMultiWindowEvent, MultiWindowApp, WindowSpec};
pub use session::{EngineSession, FrameTelemetry};
pub use softbuffer_presenter::{pack_premultiplied_rgba_to_softbuffer_u32, SoftbufferPresenter};
pub use tray::{
    resolve_close_request_command, TrayClickButton, TrayConfig, TrayEvent, TrayMenuItem,
    WindowCommand, WindowOptions,
};
#[cfg(feature = "tray")]
pub use tray_host::build_native_menu;
