//! # KRui
//!
//! A free (MIT/Apache-2.0), performance-first, cross-platform Rust GUI engine.
//!
//! Front-end `.htmlx` + `#[derive(Widget)]`/`#[derive(View)]` authoring lives in the `ui` crate.
//! This slim umbrella crate re-exports `ui`, `krui-native`, `krui-host-api`, `krui-scene`,
//! `krui-winit`, `krui-assets`, `krui-web`, `krui-charts`, `krui-ui-types`, `krui-signals`,
//! and `krui-style`.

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

/// Declarative `.htmlx` + `Widget`/`View` frontend crate.
pub use ::ui;
pub use ::ui::{DefaultStylesheet, NoDefaultStylesheet, NodeRef, StylesheetSlot};
#[cfg(feature = "native")]
pub use krui_host_api::{
    ClipboardRequest, ColdBudget, ColdOutcome, EngineHudExt, FrameCommit, HostEnvPatch,
    HostImeCommand, HostInputEvent, HostedApp, ImeOutput, ImeSessionState, InputOutcome, NextFrame,
    PlatformOutput, PointerInteractionState, PollOutcome, WidgetSnapshotApp,
};
#[cfg(feature = "native")]
pub use krui_native::{self as native, NativeApp, NativeAppBuilder, ViewTreeBridge};
/// Browser native DOM backend module (`krui-web`), always exposed when `web-dom` is enabled.
#[cfg(feature = "web-dom")]
pub use krui_web as web;
#[cfg(all(
    any(feature = "desktop", feature = "desktop-gpu", feature = "desktop-lite"),
    not(target_arch = "wasm32")
))]
mod desktop;
#[cfg(all(
    any(feature = "desktop", feature = "desktop-gpu", feature = "desktop-lite"),
    not(target_arch = "wasm32")
))]
pub use desktop::{
    HeadlessSession, launch, launch_with_title, launch_with_title_and_hooks,
    renderer_config_from_env, run_headless, try_launch_with_title, try_launch_with_title_and_hooks,
};
#[cfg(all(feature = "web-dom", target_arch = "wasm32"))]
mod web_launch;
#[cfg(all(feature = "web-dom", target_arch = "wasm32"))]
pub use web_launch::{launch, launch_with_title};

#[cfg(all(feature = "http-assets", not(target_arch = "wasm32")))]
pub use krui_assets::HttpAssetLoader;
#[cfg(all(
    any(
        feature = "desktop",
        feature = "desktop-gpu",
        feature = "desktop-lite",
        feature = "http-assets"
    ),
    not(target_arch = "wasm32")
))]
pub use krui_assets::{CompositeAssetLoader, FsAssetLoader, validate_external_file_path};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
mod tokio_spawner;
pub use krui_ui_types::{AssetLoader, decode_svg_data_uri, is_data_uri, is_remote_url};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub use tokio_spawner::TokioTaskSpawner;

#[cfg(feature = "charts")]
pub use krui_charts as charts;
#[cfg(feature = "controls")]
pub use krui_controls as controls;
pub use krui_style::LayoutRect;
#[cfg(feature = "native")]
pub use krui_ui_reactive::{
    ClickBinding, ClickTarget, InputTarget, LongPressTarget, PinchTarget, PointerTarget,
    SwipeTarget, WheelTarget, set_session_ui_waker, set_ui_waker, shake_transform,
};
pub use krui_ui_types::{
    A11Y_ID_OFFSET, A11yId, AbortToken, BatchMarker, BatchRect, BatchSegment, BridgeNodeId,
    ButtonKind, CanvasCommand, CanvasContext2D, CanvasDraw, CanvasFillRule, CanvasGradient,
    CanvasGradientStop, CanvasLineCap, CanvasLineJoin, CanvasMarkerShape, CanvasRedrawMode,
    CanvasStrokePaint, CanvasTextAlign, ColorDepthBits, DamageRect, DamageTrackingMode,
    DecodedImage, DispatchedEvent, DisplayShape, DynamicSlotId, EventKind, EventModifiers,
    EventTargetId, ExternalTextureId, FramePacingMode, GestureConfig, GesturePhase, ImageId,
    ImageSource, InputKind, KeyEvent, KeyInfo, KeydownOutcome, LongPressEvent, LongPressHandler,
    Mods, MultiTouchRecognizer, NodeCommand, NodeId, PathSegment, PinchEvent, PinchHandler,
    PointerButton, PointerEvent, PointerHandler, RecognizedGesture, RedrawToken,
    RetainedTreeBridge, RootProfileAttrs, Size, SvgColor, SvgVectorOp, SvgVectorTemplate,
    SwipeDirection, SwipeEvent, SwipeHandler, TaskSpawner, TierProfile, Timestamp, UiDomEventKind,
    UiWaker, WheelEvent, WheelHandler, apply_color_alpha, prevent_default_key,
    prevent_default_wheel,
};

#[cfg(feature = "native")]
pub use krui_scene::{
    ActiveBackendKind, DeferredGlyphSource, DrawPrimitive, DynamicSlotBuffer, DynamicSlotOverride,
    FrameDamageOutput, FrameRenderStats, GpuApiBackend, GpuPowerPreference, GpuResourceLimits,
    InlineGlyphSource, MemoryBudgetProfile, PaintScene, PaintScenePool, PositionedGlyph,
    RenderBackendPreference, RendererRuntimeConfig, SceneBuildPerfStats, SceneBuildPhaseTimings,
    ScrollShiftHint,
};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub use krui_signals::{
    AsyncRuntimeError, AsyncRuntimeMode, init_async_runtime_mode, try_tokio_handle,
    try_tokio_runtime,
};
#[cfg(any(feature = "native", feature = "charts", feature = "tokio"))]
pub use krui_signals::{
    Callback, CallbackId, Computed, ComputedId, Effect, EffectId, FrameClock, FrameTick,
    ReactiveSession, ReadSignal, RuntimeId, RuntimeStats, Scope, ScopeId, SessionWakeHandle,
    Signal, SignalId, SubscriberId, WakeCallback, batch, current_runtime_id, current_wake_handle,
    debug_stats, is_scope_paused, poll_async_tasks, register_async_poller, reset_reactive_runtime,
    set_wake_callback, step_analytical_spring, total_subscriber_executions, untracked,
    wake_ui_loop,
};
pub use krui_style::{
    Affine2, AlignItems, AnimationDirection, AnimationFillMode, AnimationSpec, BoxShadow, Color,
    ColorScheme, ColorSchemePreference, CompiledStyle, CornerRadii, CssFilterEffect, CursorStyle,
    Dimension, DisplayMode, Edges, FastPathTransform, FlexDirection, FontFamilyStack, GridTrack,
    GridTrackList, InheritedTextProps, InsetEdges, JustifyContent, KeyframeStop, KeyframesDef,
    LayoutPatchOp, LayoutStyle, LinearGradient, MAX_GRID_TRACKS, ObjectFit, OverflowMode,
    PaintPatchOp, PaintStyle, PositionMode, ReducedMotionPreference, TextAlign, TextAlignOrigin,
    TextDirection, TextPatchOp, TextStyle, Transform2D, TransitionCurve, TransitionMask,
    TransitionSpec, UserSelect, is_bidi_control_char, sanitize_untrusted_text,
};
#[cfg(all(feature = "web-dom", test))]
pub use krui_web::MockDomBackend;
#[cfg(feature = "web-dom")]
pub use krui_web::{DomBackend, DomMutation, DomNodeId, WebDomTree, WebDomTreeBridge};
#[cfg(any(feature = "desktop", feature = "desktop-gpu", feature = "desktop-lite"))]
pub use krui_winit::{
    AnimationActivity, AppIcon, AppIconError, CARET_BLINK_IDLE_TIMEOUT, CaretBlinkState,
    CloseBehavior, EngineSession, FrameTelemetry, HeadlessStepConfig, IdlePacingInput,
    KruiMultiWindowEvent, KruiWinitEvent, MultiWindowApp, TrayClickButton, TrayConfig, TrayEvent,
    TrayIdleState, TrayMenuItem, WindowCommand, WindowEventHooks, WindowOptions, WindowSpec,
    WinitTextInputHost, WinitWakeHandle, compute_paced_idle_control_flow, get_clipboard_text,
    ime_event_from_winit, key_info_from_logical_key, key_info_from_winit, monitor_refresh_interval,
    resolve_close_request_command, run_app_window, run_app_window_with_hooks,
    run_app_window_with_options, set_clipboard_text, sync_ime_output_to_host,
    sync_window_ime_cursor_area, touch_phase_from_winit,
};
#[cfg(any(feature = "desktop", feature = "desktop-gpu"))]
pub use krui_winit::{GpuMesh3dConfig, GpuMesh3dFrame, GpuMesh3dViewport, GpuMeshBufferSlice};
#[cfg(any(feature = "desktop", feature = "desktop-lite"))]
pub use krui_winit::{SoftbufferPresenter, pack_premultiplied_rgba_to_softbuffer_u32};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub use tokio;
