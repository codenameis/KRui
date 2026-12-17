//! # KRui
//!
//! A free (MIT/Apache-2.0), performance-first, cross-platform Rust GUI framework.
//!
//! ## Architectural Pillars
//! 1. **Compile-time HTML + Reactive Templates (`krui!`, `include_krui!`)**: HTML markup and
//!    type-safe template expressions compile at build time into direct `ViewTree` node builders and
//!    signal bindings, keeping `krui-compiler` out of release binaries while Stylo 0.22 evaluates
//!    pure W3C CSS cascade, selectors, `@media`/`@layer`/`@scope`, and custom properties.
//! 2. **Fine-grained Glitch-free Signals**: Contiguous arena signals with batched propagation (`batch`)
//!    and a first-class renderer-tied `FrameClock` (`shake`, `nudge`, `spring_to`).
//! 3. **Compositor Fast-Path & Taffy 0.15**: `transform` and `opacity` `PaintSlot` updates bypass
//!    Taffy relayout and Stylo restyling completely (`0` relayouts).
//! 4. **Dual Backend (`wgpu` + `tiny-skia`)**: Auto-detects GPU support and falls back to `tiny-skia`
//!    with pure CSS styling (`krui://preset/unstyled` + custom stylesheets).

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

#[cfg(not(any(feature = "native-engine", feature = "web-dom")))]
compile_error!("Enable either `native-engine` (default) or `web-dom`.");

extern crate self as krui;

/// Browser native DOM backend module (`krui-web`), always exposed when `web-dom` is enabled.
#[cfg(feature = "web-dom")]
pub use krui_web as web;

#[cfg(all(feature = "http-assets", not(target_arch = "wasm32")))]
mod http_asset_loader;

#[cfg(all(feature = "http-assets", not(target_arch = "wasm32")))]
pub use http_asset_loader::HttpAssetLoader;
pub use krui_ui_types::{decode_svg_data_uri, is_data_uri, is_remote_url, AssetLoader};

pub use krui_charts as charts;
pub use krui_ui_types::{
    apply_color_alpha, assert_allow_from_app_state, assert_allow_on_frame,
    assert_view_tree_backend, prevent_default_key, prevent_default_wheel, AllowFromAppState,
    AllowOnFrame, BackendBranchMountFn, BareDirectiveUnitArg, BareDirectiveZeroArg, BatchMarker,
    BatchRect, BatchSegment, ButtonKind, CanvasCommand, CanvasContext2D, CanvasDraw,
    CanvasFillRule, CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin,
    CanvasMarkerShape, CanvasRedrawMode, CanvasStrokePaint, CanvasTextAlign, ClickBinding,
    ClickTarget, DecodedImage, DirectiveControl, ExternalTextureId, GestureConfig, GesturePhase,
    ImageId, ImageSource, InputKind, InputTarget, IntoDirectiveControl, InvokeBareDirective,
    KeydownOutcome, KruiComponent, LayoutRect, LongPressEvent, LongPressHandler, LongPressTarget,
    Mods, MultiTouchRecognizer, PathSegment, PinchEvent, PinchHandler, PinchTarget, PointerButton,
    PointerEvent, PointerHandler, PointerTarget, RecognizedGesture, Size, SvgColor, SvgVectorOp,
    SvgVectorTemplate, SwipeDirection, SwipeEvent, SwipeHandler, SwipeTarget, ViewTreeBackend,
    WheelEvent, WheelHandler, WheelTarget,
};
#[cfg(feature = "preview")]
pub use krui_ui_types::{ActionMeta, FieldMeta, FieldRole, FieldValueKind};

#[cfg(feature = "native-engine")]
pub use krui_a11y::{A11yNodeDescriptor, AccessibilityEngine, SemanticRole};
#[cfg(feature = "native-engine")]
pub use krui_core::{
    caret_rect, collect_widget_hotspots, create_router, key_name_for_keydown, next_spatial_focus,
    route_key, route_key_with_repeat, utf16_to_utf8_offset, utf16_to_utf8_range,
    utf8_to_utf16_offset, utf8_to_utf16_range, validate_external_file_path, A11yId,
    ActiveBackendKind, CalibrationPair, DirectiveContext, DrawPrimitive, DynamicSlotBuffer,
    DynamicSlotOverride, EditingState, EditorActionKind, ElementHandle, ExtensibleEvent,
    FocusOrigin, FocusState, FocusableCandidate, FrameDamageOutput, FrameRenderStats,
    GpuResourceLimits, Hangul2BulsikAutomaton, HangulStep, HoveredCursorKind, ImeEvent, ImeState,
    KeyAction, KeyInfo, PaintScene, PaintScenePool, RenderBackendPreference, Router, RouterOutlet,
    SceneBuildPerfStats, SceneBuildPhaseTimings, ScrollShiftHint, SpatialNavDirection,
    TextEditSnapshot, TextInputHost, TouchCalibrationMatrix, TouchPhaseKind, ViewportInsets,
    WidgetActionBinding, WidgetHotspot, WidgetRenderConfig, WidgetSizeClass, WidgetSnapshot,
    A11Y_ID_OFFSET, MAX_WIDGET_EDGE_PX, MAX_WIDGET_SCALE, MIN_WIDGET_SCALE, TOUCH_SLOP_PX,
};
#[cfg(all(feature = "native-engine", feature = "preview"))]
pub use krui_core::{
    normalize_preview_path_key, CallError, DynCommand, DynInputHandler, DynSignal,
    InspectedNodeInfo, IntoRegistryValue, PreviewSavedNodes, Registry, RegistryFieldExt,
    RegistryFieldFallback, RegistryMethodDispatchFallback, RegistryRef, SavedPreviewNode,
    ScopeFieldProbe, ScopeRegistry, TryFromRegistryValue, Value,
};
#[cfg(any(
    all(not(target_arch = "wasm32"), feature = "native-engine"),
    all(
        target_arch = "wasm32",
        feature = "native-engine",
        not(feature = "web-dom")
    )
))]
pub use krui_core::{BranchMountFn, NodeId, ViewFragment, ViewTree};
#[cfg(feature = "native-engine")]
pub use krui_layout::{LayoutEngine, TextContext};
pub use krui_macros::{component, include_krui, krui, krui_fn, on_frame, state_holder, KruiValue};
pub use krui_patterns::{AppStateExt, ClickActionResult, FromAppState};
#[cfg(feature = "native-engine")]
pub use krui_renderer::convert_rgba8_to_rgb565_le_dithered;
#[cfg(all(feature = "native-engine", feature = "desktop"))]
pub use krui_renderer::{
    AdaptiveRenderer, DualGlyphAtlas, GpuContext, RendererBackend, TinySkiaRenderer, WgpuRenderer,
    WindowSurfacePresenter,
};
#[cfg(all(feature = "native-engine", not(feature = "desktop")))]
pub use krui_renderer::{AdaptiveRenderer, RendererBackend, TinySkiaRenderer};
pub use krui_signals::{
    batch, computed, current_runtime_id, current_wake_handle, debug_stats, effect, is_scope_paused,
    on_frame, poll_async_tasks, provide_service, provide_shared, register_async_poller,
    register_local_future_spawner, reset_reactive_runtime, resource, set_ui_waker, signal,
    step_analytical_spring, total_subscriber_executions, try_use_service, try_use_shared,
    untracked, use_navigator, use_service, use_service_or_default, use_shared, wake_ui_loop,
    with_krui_for_source, with_service, AsyncCommand, AsyncQuery, AsyncStatus, AsyncSubscription,
    AsyncWatch, Callback, CallbackId, CommandPolicy, Computed, ComputedId, Effect, EffectId,
    FastPathTransform, FrameClock, FrameTick, IntoKruiTemplateScalar, KruiBindingField,
    KruiBoolCondition, KruiEqProbe, KruiFallbackEq, KruiFallbackForKey, KruiForKey,
    KruiForKeyProbe, KruiIterableSource, KruiLoopItem, KruiTemplateScalar, LocalFutureSpawner,
    Navigator, PreviewDefault, ReactiveSession, ReadSignal, Resource, RouteEntryMeta, RuntimeId,
    RuntimeStats, Scope, ScopeId, SessionWakeHandle, Signal, SignalId, SubscriberId, UiWaker,
};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub use krui_signals::{
    init_async_runtime_mode, spawn_tokio_interval, spawn_tokio_stream, spawn_tokio_task,
    spawn_tokio_task_with_status, tokio_handle, tokio_runtime, AsyncRuntimeMode, AsyncTaskHandle,
    StreamSink,
};
pub use krui_style::{
    is_bidi_control_char, sanitize_untrusted_text, Affine2, AlignItems, AnimationDirection,
    AnimationFillMode, AnimationSpec, BoxShadow, Color, ColorDepthBits, ColorScheme,
    ColorSchemePreference, CompiledStyle, CornerRadii, CssFilterEffect, CursorStyle, DamageRect,
    DamageTrackingMode, Dimension, DisplayMode, DisplayShape, DynamicSlotId, Edges, FlexDirection,
    FontFamilyStack, FramePacingMode, GridTrack, GridTrackList, InheritedTextProps, InsetEdges,
    JustifyContent, KeyframeStop, KeyframesDef, LayoutPatchOp, LayoutStyle, LinearGradient,
    ObjectFit, OverflowMode, PaintPatchOp, PaintStyle, PositionMode, ReducedMotionPreference,
    RootProfileAttrs, TextAlign, TextAlignOrigin, TextDirection, TextPatchOp, TextStyle,
    TierProfile, Transform2D, TransitionCurve, TransitionMask, TransitionSpec, UserSelect,
    MAX_GRID_TRACKS,
};
#[cfg(feature = "native-engine")]
pub use krui_text::{
    compute_ime_visuals, DecodedGlyphBitmap, ImeUnderlineSegment, ImeVisualGeometry,
    RasterizedGlyph, RichTextSpan, ShapedTextLayout, TextEditBuffer, TextEngine, TextLineMetrics,
};
#[cfg(feature = "web-dom")]
pub use krui_web::{DomBackend, DomMutation, MockDomBackend, WebMount};
#[cfg(any(
    all(target_arch = "wasm32", feature = "web-dom"),
    all(
        not(target_arch = "wasm32"),
        feature = "web-dom",
        not(feature = "native-engine")
    )
))]
pub use krui_web::{
    DomNodeId as NodeId, WebBranchMountFn as BranchMountFn, WebDomTree as ViewTree,
    WebViewFragment as ViewFragment,
};

/// Mounted UI fragment returned by KRui `#[component]` / `krui! { ... }` components.
pub type Element = ViewFragment;
#[cfg(feature = "preview")]
pub use krui_winit::preview;
#[cfg(feature = "preview")]
pub use krui_winit::preview as dev_hot_reload;
#[cfg(any(feature = "desktop", feature = "desktop-lite"))]
pub use krui_winit::{
    apply_key_action, compute_idle_control_flow, compute_paced_idle_control_flow,
    compute_tray_aware_idle_control_flow, compute_window_idle_control_flow, get_clipboard_text,
    ime_event_from_winit, is_dev_hot_reload_enabled, key_info_from_logical_key,
    key_info_from_winit, monitor_refresh_interval, pack_premultiplied_rgba_to_softbuffer_u32,
    resolve_close_request_command, run_app_window, run_app_window_with_hooks,
    run_app_window_with_options, set_clipboard_text, sync_window_ime_cursor_area,
    touch_phase_from_winit, AppIcon, AppIconError, CloseBehavior, EngineSession, FrameTelemetry,
    KruiMultiWindowEvent, KruiWinitEvent, MultiWindowApp, SoftbufferPresenter, TrayClickButton,
    TrayConfig, TrayEvent, TrayIdleState, TrayMenuItem, WindowCommand, WindowEventHooks,
    WindowOptions, WindowSpec, WinitTextInputHost, CARET_BLINK_IDLE_TIMEOUT, FRAME_PACE_120HZ,
};
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub use tokio;

/// Two-way `bind:value` conversion helper supporting `Signal<String>` as well as numeric/bool `Signal<T>`.
pub trait KruiBindableSignal {
    /// Parses `raw` and updates the underlying signal if parsing succeeds.
    fn set_from_krui_input(&self, raw: String);
}

impl KruiBindableSignal for Signal<String> {
    fn set_from_krui_input(&self, raw: String) {
        self.set(raw);
    }
}

impl KruiBindableSignal for Signal<f32> {
    fn set_from_krui_input(&self, raw: String) {
        if let Ok(v) = raw.trim().parse::<f32>() {
            if v.is_finite() {
                self.set(v);
            }
        }
    }
}

impl KruiBindableSignal for Signal<f64> {
    fn set_from_krui_input(&self, raw: String) {
        if let Ok(v) = raw.trim().parse::<f64>() {
            if v.is_finite() {
                self.set(v);
            }
        }
    }
}

impl KruiBindableSignal for Signal<i32> {
    fn set_from_krui_input(&self, raw: String) {
        if let Ok(v) = raw.trim().parse::<i32>() {
            self.set(v);
        }
    }
}

impl KruiBindableSignal for Signal<i64> {
    fn set_from_krui_input(&self, raw: String) {
        if let Ok(v) = raw.trim().parse::<i64>() {
            self.set(v);
        }
    }
}

impl KruiBindableSignal for Signal<u32> {
    fn set_from_krui_input(&self, raw: String) {
        if let Ok(v) = raw.trim().parse::<u32>() {
            self.set(v);
        }
    }
}

impl KruiBindableSignal for Signal<usize> {
    fn set_from_krui_input(&self, raw: String) {
        if let Ok(v) = raw.trim().parse::<usize>() {
            self.set(v);
        }
    }
}

impl KruiBindableSignal for Signal<bool> {
    fn set_from_krui_input(&self, raw: String) {
        if let Ok(v) = raw.trim().parse::<bool>() {
            self.set(v);
        }
    }
}

/// Internal crate namespace reserved for procedural macro code generation (`krui-macros`).
///
/// Application code must not depend on `__private` directly; prefer top-level `krui::*` types.
#[doc(hidden)]
pub mod __private {
    #[cfg(feature = "native-engine")]
    pub use krui_a11y as a11y;
    #[cfg(any(
        all(not(target_arch = "wasm32"), feature = "native-engine"),
        all(
            target_arch = "wasm32",
            feature = "native-engine",
            not(feature = "web-dom")
        )
    ))]
    pub use krui_core as core;
    #[cfg(feature = "native-engine")]
    pub use krui_layout as layout;
    pub use krui_patterns as patterns;
    #[cfg(feature = "native-engine")]
    pub use krui_renderer as renderer;
    pub use krui_signals as signals;
    pub use krui_style as style;
    #[cfg(feature = "native-engine")]
    pub use krui_text as text;
    pub use krui_ui_types as ui_types;
    #[cfg(any(
        all(target_arch = "wasm32", feature = "web-dom"),
        all(
            not(target_arch = "wasm32"),
            feature = "web-dom",
            not(feature = "native-engine")
        )
    ))]
    pub use krui_web as core;
    #[cfg(any(feature = "desktop", feature = "desktop-lite"))]
    pub use krui_winit as winit;
    #[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
    pub use tokio;
}

// Compile-time guard: guarantees the active `ViewTree` backend satisfies `ViewTreeBackend`.
const _: () = assert_view_tree_backend::<ViewTree>();

#[doc(hidden)]
pub mod __wave2_compile_fail_guards {
    /// Rejects `#[on_frame]` inside `#[state_holder] impl`.
    ///
    /// ```compile_fail
    /// use krui::*;
    /// #[state_holder]
    /// struct BadHolder { pub val: Signal<f32> }
    /// #[state_holder]
    /// impl BadHolder {
    ///     #[on_frame]
    ///     fn tick(&self, dt: f32) { self.val.update(|v| *v += dt); }
    /// }
    /// ```
    pub fn state_holder_impl_on_frame() {}

    /// Rejects `#[on_frame]` in a plain `impl` block of a `#[state_holder]` via `AllowOnFrame` (`E0277`).
    ///
    /// ```compile_fail,E0277
    /// use krui::*;
    /// #[state_holder]
    /// struct BadHolder { pub val: Signal<f32> }
    /// impl BadHolder {
    ///     #[on_frame]
    ///     fn tick(&self, dt: f32) { self.val.update(|v| *v += dt); }
    /// }
    /// ```
    pub fn state_holder_plain_impl_on_frame() {}

    /// Rejects `#[inject]` service fields inside a `#[component]`.
    ///
    /// ```compile_fail
    /// use krui::*;
    /// #[derive(Clone)]
    /// struct AppState;
    /// #[component]
    /// struct InjectedComp {
    ///     #[inject]
    ///     app: AppState,
    /// }
    /// ```
    pub fn component_inject_forbidden() {}

    /// Rejects `impl FromAppState<...>` inside `#[component]`.
    ///
    /// ```compile_fail
    /// use krui::*;
    /// #[derive(Clone)]
    /// struct AppState;
    /// #[component]
    /// struct PlainComp { #[prop] title: String }
    /// #[component]
    /// impl FromAppState<AppState> for PlainComp {
    ///     fn from_app_state(_: &AppState) -> Self { Self { title: String::new() } }
    /// }
    /// ```
    pub fn component_from_app_state_forbidden() {}

    /// Rejects passing an undeclared prop to a `#[component]` (`E0599`).
    ///
    /// ```compile_fail,E0599
    /// use krui::*;
    /// #[component(template_inline = r#"<div class="badge">{title}</div>"#)]
    /// pub struct Badge { #[prop] pub title: String }
    /// fn main() {
    ///     let _el = krui! { <div><Badge title="ok" non_prop={123} /></div> };
    /// }
    /// ```
    pub fn unknown_component_prop() {}

    /// Rejects deprecated `<template name="...">` in favor of `<component name="...">`.
    ///
    /// ```compile_fail
    /// use krui::*;
    /// fn main() {
    ///     let _el = krui!(r#"<template name="OldCard"><div><slot/></div></template><OldCard />"#);
    /// }
    /// ```
    pub fn deprecated_template_tag() {}

    /// Rejects deprecated `bind_value` and `on:click` attributes.
    ///
    /// ```compile_fail
    /// use krui::*;
    /// fn main() {
    ///     let text = Signal::new(String::new());
    ///     let _a = krui!(r#"<input bind_value={text} />"#);
    /// }
    /// ```
    ///
    /// ```compile_fail
    /// use krui::*;
    /// fn main() {
    ///     let cb = Callback::noop();
    ///     let _b = krui!(r#"<button on:click={cb}>Tap</button>"#);
    /// }
    /// ```
    pub fn deprecated_bind_and_on_colon() {}

    /// Rejects mixed quoted single-hole bindings (`disabled="{flag}"`, `bind:value="{text}"`).
    ///
    /// ```compile_fail
    /// use krui::*;
    /// fn main() {
    ///     let flag = Signal::new(false);
    ///     let _a = krui!(r#"<button disabled="{flag}">A</button>"#);
    /// }
    /// ```
    ///
    /// ```compile_fail
    /// use krui::*;
    /// fn main() {
    ///     let text = Signal::new(String::new());
    ///     let _b = krui!(r#"<input bind:value="{text}" />"#);
    /// }
    /// ```
    pub fn mixed_quoted_bindings() {}
}

#[doc(hidden)]
pub mod __step3_compile_fail_guards;

#[doc(hidden)]
pub mod __wave3_compile_fail_guards {
    /// Rejects quoted `use:*` directive bindings (`use:foo="{bar}"`).
    ///
    /// ```compile_fail
    /// use krui::*;
    /// fn foo(_ctx: DirectiveContext, _val: i32) {}
    /// fn main() {
    ///     let bar = Signal::new(1_i32);
    ///     let _a = krui!(r#"<div use:foo="{bar}" />"#);
    /// }
    /// ```
    pub fn quoted_use_directive_forbidden() {}

    /// Rejects `animate:flip` outside a keyed `<for>` item (`<div><span animate:flip /></div>`).
    ///
    /// ```compile_fail
    /// use krui::*;
    /// fn main() {
    ///     let _a = krui!(r#"<div><span animate:flip /></div>"#);
    /// }
    /// ```
    pub fn animate_flip_outside_for_forbidden() {}

    /// Rejects `animate:flip` inside a keyless `<for each={items}>` loop.
    ///
    /// ```compile_fail
    /// use krui::*;
    /// fn main() {
    ///     let items = Signal::new(vec![1_i32, 2]);
    ///     let _a = krui!(r#"<ul><for each={item in items}><li animate:flip>{item}</li></for></ul>"#);
    /// }
    /// ```
    pub fn animate_flip_keyless_for_forbidden() {}
}
