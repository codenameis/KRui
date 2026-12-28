//! # `krui-core`
//!
//! Platform-agnostic core of KRui (`ViewTree`, layout integration, pointer/keyboard/IME event
//! dispatch, accessibility tree updates, and `PaintScene` assembly).
//!
//! Has **zero dependencies on `winit` or `wgpu`** so game engines, VR hosts, and mobile shells
//! can embed KRui directly by feeding input events and consuming `PaintScene`.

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

mod app_widget;
mod core_app;
mod core_widget_app;
mod view_tree;

pub use app_widget::{
    collect_widget_hotspots, WidgetActionBinding, WidgetHotspot, WidgetRenderConfig,
    WidgetSizeClass, WidgetSnapshot, MAX_WIDGET_EDGE_PX, MAX_WIDGET_SCALE, MIN_WIDGET_SCALE,
};
pub use core_app::CoreApp;
pub use core_widget_app::{CoreWidgetApp, WIDGET_ACTION_INCREMENT, WIDGET_ACTION_RESET};
#[cfg(feature = "accesskit")]
pub use krui_a11y::accesskit;
pub use krui_a11y::{A11yAction, A11yActionData, A11yActionRequest, AccessNode, AccessTree};
pub use krui_scene::{
    ActiveBackendKind, BatchMarker, BatchRect, BatchSegment, CanvasCommand, CanvasContext2D,
    CanvasDraw, CanvasFillRule, CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin,
    CanvasMarkerShape, CanvasRedrawMode, CanvasStrokePaint, CanvasTextAlign, DecodedGlyphBitmap,
    DeferredGlyphSource, DrawPrimitive, DynamicSlotBuffer, DynamicSlotOverride, ExtensibleEvent,
    FrameDamageOutput, FrameRenderStats, GpuResourceLimits, InlineGlyphSource, MemoryBudgetProfile,
    PaintScene, PaintScenePool, PathSegment, PositionedGlyph, RenderBackendPreference,
    ResolvedClipPath, ResolvedConicGradient, ResolvedMemoryBudget, ResolvedRadialGradient,
    SceneBuildPerfStats, SceneBuildPhaseTimings, ScrollShiftHint, Size,
};
pub use krui_style::LayoutRect;
pub use krui_ui_types::{
    compute_object_fit_placement, decode_svg_data_uri, is_remote_url, AbortToken, AssetLoader,
    DecodedImage, ExternalTextureId, ImageId, ImageSource, SvgColor, SvgVectorOp,
    SvgVectorTemplate, TaskSpawner, Timestamp,
};
pub use view_tree::{
    caret_rect, create_router, key_name_for_keydown, next_spatial_focus, prevent_default_key,
    prevent_default_wheel, route_key, route_key_with_repeat, use_navigator, utf16_to_utf8_offset,
    utf16_to_utf8_range, utf8_to_utf16_offset, utf8_to_utf16_range, A11yId, BranchMountFn,
    ButtonKind, CalibrationPair, ClickBinding, ClickTarget, DirectiveContext, EditingState,
    EditorActionKind, ElementAttrs, ElementHandle, ElementRoleFlags, FocusOrigin, FocusState,
    FocusableCandidate, GestureConfig, GesturePhase, Hangul2BulsikAutomaton, HangulStep,
    HoveredCursorKind, ImeEvent, ImeFocusMode, ImeState, InputKind, InputTarget, KeyAction,
    KeyInfo, KeydownOutcome, LongPressEvent, LongPressHandler, LongPressTarget, Mods, Navigator,
    NodeId, PinchEvent, PinchHandler, PinchTarget, PointerButton, PointerEvent, PointerHandler,
    PointerTarget, RouteEntryMeta, Router, RouterOutlet, SpatialNavDirection, SwipeDirection,
    SwipeEvent, SwipeHandler, SwipeTarget, TextEditSnapshot, TextInputHost, TouchCalibrationMatrix,
    TouchPhaseKind, ViewFragment, ViewTree, ViewportInsets, WheelEvent, WheelHandler, WheelTarget,
    A11Y_ID_OFFSET, CARET_RIGHT_MARGIN, TOUCH_SLOP_PX,
};
