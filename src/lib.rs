//! # KRui
//!
//! A free (MIT/Apache-2.0), performance-first, cross-platform Rust GUI engine.
//!
//! Front-end `.htmlx` + `#[derive(Widget)]`/`#[derive(View)]` authoring lives in the `ui` crate.
//! This root crate re-exports the retained-mode engine core (`krui-core`, `krui-style`,
//! `krui-layout`, `krui-text`, `krui-a11y`, `krui-renderer`, `krui-winit`, `krui-signals`).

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
#[cfg(feature = "native")]
pub use krui_host_api::{
    ClipboardRequest, EngineHudExt, Frame, HostEnvPatch, HostImeCommand, HostInputEvent, HostedApp,
    ImeOutput, ImeSessionState, InputOutcome, NextFrame, PlatformOutput, PointerInteractionState,
    PollOutcome, WidgetSnapshotApp,
};
#[cfg(feature = "native")]
pub use krui_native::{self as native, NativeApp, NativeAppBuilder, ViewTreeBridge};
/// Browser native DOM backend module (`krui-web`), always exposed when `web-dom` is enabled.
#[cfg(feature = "web-dom")]
pub use krui_web as web;
#[cfg(all(
    any(feature = "desktop", feature = "desktop-lite"),
    not(target_arch = "wasm32")
))]
mod desktop;
#[cfg(all(
    any(feature = "desktop", feature = "desktop-lite"),
    not(target_arch = "wasm32")
))]
pub use desktop::{launch, launch_with_title, run_headless, try_launch_with_title};

#[cfg(all(feature = "http-assets", not(target_arch = "wasm32")))]
pub use krui_assets::HttpAssetLoader;
#[cfg(all(
    any(feature = "native-engine", feature = "http-assets"),
    not(target_arch = "wasm32")
))]
pub use krui_assets::{validate_external_file_path, CompositeAssetLoader, FsAssetLoader};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
mod tokio_spawner;
pub use krui_ui_types::{decode_svg_data_uri, is_data_uri, is_remote_url, AssetLoader};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub use tokio_spawner::TokioTaskSpawner;

#[cfg(feature = "charts")]
pub use krui_charts as charts;
pub use krui_ui_types::{
    apply_color_alpha, nudge_transform, prevent_default_key, prevent_default_wheel,
    shake_transform, A11yId, AbortToken, BareDirectiveUnitArg, BareDirectiveZeroArg, BatchMarker,
    BatchRect, BatchSegment, BridgeNodeId, ButtonKind, CanvasCommand, CanvasContext2D, CanvasDraw,
    CanvasFillRule, CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin,
    CanvasMarkerShape, CanvasRedrawMode, CanvasStrokePaint, CanvasTextAlign, ClickBinding,
    ClickTarget, DecodedImage, DirectiveControl, DispatchedEvent, EventKind, EventModifiers,
    EventTargetId, ExternalTextureId, GestureConfig, GesturePhase, ImageId, ImageSource, InputKind,
    InputTarget, IntoDirectiveControl, InvokeBareDirective, KeydownOutcome, LayoutRect,
    LongPressEvent, LongPressHandler, LongPressTarget, Mods, MultiTouchRecognizer, NodeId,
    PathSegment, PinchEvent, PinchHandler, PinchTarget, PointerButton, PointerEvent,
    PointerHandler, PointerTarget, RecognizedGesture, RetainedTreeBridge, Size, SvgColor,
    SvgVectorOp, SvgVectorTemplate, SwipeDirection, SwipeEvent, SwipeHandler, SwipeTarget,
    TaskSpawner, Timestamp, UiDomEventKind, WheelEvent, WheelHandler, WheelTarget, A11Y_ID_OFFSET,
};

#[cfg(feature = "native-engine")]
pub use krui_a11y::{
    A11yAction, A11yActionData, A11yActionRequest, A11yNodeDescriptor, AccessNode, AccessTree,
    AccessibilityEngine, SemanticRole,
};
#[cfg(feature = "native-engine")]
pub use krui_core::{
    caret_rect, collect_widget_hotspots, create_router, key_name_for_keydown, next_spatial_focus,
    route_key, route_key_with_repeat, use_navigator, utf16_to_utf8_offset, utf16_to_utf8_range,
    utf8_to_utf16_offset, utf8_to_utf16_range, ActiveBackendKind, BranchMountFn, CalibrationPair,
    CoreApp, CoreWidgetApp, DirectiveContext, DrawPrimitive, DynamicSlotBuffer,
    DynamicSlotOverride, EditingState, EditorActionKind, ElementAttrs, ElementHandle,
    ElementRoleFlags, ExtensibleEvent, FocusOrigin, FocusState, FocusableCandidate,
    FrameDamageOutput, FrameRenderStats, GpuResourceLimits, Hangul2BulsikAutomaton, HangulStep,
    HoveredCursorKind, ImeEvent, ImeState, KeyAction, KeyInfo, Navigator, PaintScene,
    PaintScenePool, RenderBackendPreference, RouteEntryMeta, Router, RouterOutlet,
    SceneBuildPerfStats, SceneBuildPhaseTimings, ScrollShiftHint, SpatialNavDirection,
    TextEditSnapshot, TextInputHost, TouchCalibrationMatrix, TouchPhaseKind, ViewFragment,
    ViewTree, ViewportInsets, WidgetActionBinding, WidgetHotspot, WidgetRenderConfig,
    WidgetSizeClass, WidgetSnapshot, MAX_WIDGET_EDGE_PX, MAX_WIDGET_SCALE, MIN_WIDGET_SCALE,
    TOUCH_SLOP_PX,
};
#[cfg(feature = "native-engine")]
pub use krui_layout::{LayoutEngine, TextContext};
#[cfg(feature = "native-engine")]
pub use krui_renderer::convert_rgba8_to_rgb565_le_dithered;
#[cfg(all(feature = "native-engine", feature = "desktop"))]
pub use krui_renderer::{
    AdaptiveRenderer, DualGlyphAtlas, GpuContext, RendererBackend, TinySkiaRenderer, WgpuRenderer,
    WindowSurfacePresenter,
};
#[cfg(all(feature = "native-engine", not(feature = "desktop")))]
pub use krui_renderer::{AdaptiveRenderer, RendererBackend, TinySkiaRenderer};
#[cfg(feature = "native-engine")]
pub use krui_scene::{DeferredGlyphSource, InlineGlyphSource, PositionedGlyph};
pub use krui_signals::{
    batch, computed, current_runtime_id, current_wake_handle, debug_stats, effect, is_scope_paused,
    on_frame, poll_async_tasks, provide_service, provide_shared, register_async_poller,
    register_local_future_spawner, reset_reactive_runtime, resource, set_ui_waker, signal,
    step_analytical_spring, total_subscriber_executions, try_use_service, try_use_shared,
    untracked, use_service, use_service_or_default, use_shared, wake_ui_loop, with_service,
    AsyncCommand, AsyncQuery, AsyncStatus, AsyncSubscription, AsyncWatch, Callback, CallbackId,
    CommandPolicy, Computed, ComputedId, Effect, EffectId, FrameClock, FrameTick,
    LocalFutureSpawner, ReactiveSession, ReadSignal, Resource, RuntimeId, RuntimeStats, Scope,
    ScopeId, SessionWakeHandle, Signal, SignalId, SubscriberId, UiWaker,
};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub use krui_signals::{
    init_async_runtime_mode, spawn_tokio_interval, spawn_tokio_stream, spawn_tokio_task,
    spawn_tokio_task_with_status, try_tokio_handle, try_tokio_runtime, AsyncRuntimeMode,
    AsyncTaskHandle, StreamSink,
};
pub use krui_style::{
    is_bidi_control_char, sanitize_untrusted_text, Affine2, AlignItems, AnimationDirection,
    AnimationFillMode, AnimationSpec, BoxShadow, Color, ColorDepthBits, ColorScheme,
    ColorSchemePreference, CompiledStyle, CornerRadii, CssFilterEffect, CursorStyle, DamageRect,
    DamageTrackingMode, Dimension, DisplayMode, DisplayShape, DynamicSlotId, Edges,
    FastPathTransform, FlexDirection, FontFamilyStack, FramePacingMode, GridTrack, GridTrackList,
    InheritedTextProps, InsetEdges, JustifyContent, KeyframeStop, KeyframesDef, LayoutPatchOp,
    LayoutStyle, LinearGradient, ObjectFit, OverflowMode, PaintPatchOp, PaintStyle, PositionMode,
    ReducedMotionPreference, RootProfileAttrs, TextAlign, TextAlignOrigin, TextDirection,
    TextPatchOp, TextStyle, TierProfile, Transform2D, TransitionCurve, TransitionMask,
    TransitionSpec, UserSelect, MAX_GRID_TRACKS,
};
#[cfg(feature = "native-engine")]
pub use krui_text::{
    compute_ime_visuals, init_shared_font_policy, load_shared_font_bytes, DecodedGlyphBitmap,
    ImeUnderlineSegment, ImeVisualGeometry, RasterizedGlyph, RichTextSpan, ShapedTextLayout,
    SystemFontPolicy, TextEditBuffer, TextEngine, TextLineMetrics,
};
#[cfg(all(feature = "web-dom", test))]
pub use krui_web::MockDomBackend;
#[cfg(feature = "web-dom")]
pub use krui_web::{
    DomBackend, DomMutation, DomNodeId, WebBranchMountFn, WebDomTree, WebDomTreeBridge, WebMount,
    WebViewFragment,
};
#[cfg(any(feature = "desktop", feature = "desktop-lite"))]
pub use krui_winit::{
    compute_idle_control_flow, compute_paced_idle_control_flow,
    compute_tray_aware_idle_control_flow, compute_window_idle_control_flow, get_clipboard_text,
    ime_event_from_winit, key_info_from_logical_key, key_info_from_winit, monitor_refresh_interval,
    pack_premultiplied_rgba_to_softbuffer_u32, resolve_close_request_command, run_app_window,
    run_app_window_with_hooks, run_app_window_with_options, set_clipboard_text,
    sync_ime_output_to_host, sync_window_ime_cursor_area, touch_phase_from_winit,
    AnimationActivity, AppIcon, AppIconError, CaretBlinkState, CloseBehavior, EngineSession,
    FrameTelemetry, IdlePacingInput, KruiMultiWindowEvent, KruiWinitEvent, MultiWindowApp,
    SoftbufferPresenter, TrayClickButton, TrayConfig, TrayEvent, TrayIdleState, TrayMenuItem,
    WindowCommand, WindowEventHooks, WindowOptions, WindowSpec, WinitTextInputHost,
    WinitWakeHandle, CARET_BLINK_IDLE_TIMEOUT, FRAME_PACE_120HZ,
};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub use tokio;
