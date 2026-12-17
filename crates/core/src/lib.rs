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
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod app_widget;
pub mod canvas_2d;
pub mod canvas_2d_draw;
pub mod canvas_2d_extras;
pub mod media;
#[cfg(any(feature = "preview", feature = "studio-host"))]
pub use krui_ui_types::registry;
pub mod scene;
pub mod scene_snapshot;
pub use crate::view_tree::static_ir;
pub mod view_tree;

pub use app_widget::{
    collect_widget_hotspots, WidgetActionBinding, WidgetHotspot, WidgetRenderConfig,
    WidgetSizeClass, WidgetSnapshot, MAX_WIDGET_EDGE_PX, MAX_WIDGET_SCALE, MIN_WIDGET_SCALE,
};
pub use krui_a11y::accesskit;
pub use krui_layout::LayoutRect;
pub use krui_ui_types::{decode_svg_data_uri, is_remote_url, AssetLoader};
pub use media::{
    compute_object_fit_placement, DecodedImage, ExternalTextureId, ImageId, ImageSource, SvgColor,
    SvgVectorOp, SvgVectorTemplate,
};
#[cfg(any(feature = "preview", feature = "studio-host"))]
pub use registry::{
    CallError, DynCommand, DynInputHandler, DynSignal, IntoRegistryValue, Registry,
    RegistryFieldExt, RegistryFieldFallback, RegistryMethodDispatchFallback, RegistryRef,
    ScopeFieldProbe, ScopeRegistry, TryFromRegistryValue, Value,
};
pub use scene::{
    validate_external_file_path, ActiveBackendKind, BatchMarker, BatchRect, BatchSegment,
    CanvasCommand, CanvasContext2D, CanvasDraw, CanvasFillRule, CanvasGradient, CanvasGradientStop,
    CanvasLineCap, CanvasLineJoin, CanvasMarkerShape, CanvasRedrawMode, CanvasStrokePaint,
    CanvasTextAlign, DrawPrimitive, ExtensibleEvent, FrameDamageOutput, FrameRenderStats,
    GpuResourceLimits, MemoryBudgetProfile, PaintScene, PathSegment, RenderBackendPreference,
    ResolvedClipPath, ResolvedConicGradient, ResolvedMemoryBudget, ResolvedRadialGradient,
    SceneBuildPerfStats, SceneBuildPhaseTimings, ScrollShiftHint, Size,
};
pub use scene_snapshot::{DynamicSlotBuffer, DynamicSlotOverride, PaintScenePool};
pub use view_tree::{
    caret_rect, create_router, key_name_for_keydown, next_spatial_focus, prevent_default_key,
    prevent_default_wheel, route_key, route_key_with_repeat, utf16_to_utf8_offset,
    utf16_to_utf8_range, utf8_to_utf16_offset, utf8_to_utf16_range, A11yId, BranchMountFn,
    ButtonKind, CalibrationPair, ClickBinding, ClickTarget, DirectiveArgProbe, DirectiveContext,
    EditingState, EditorActionKind, ElementHandle, FallbackDirectiveArg, FocusOrigin, FocusState,
    FocusableCandidate, GestureConfig, GesturePhase, Hangul2BulsikAutomaton, HangulStep,
    HoveredCursorKind, ImeEvent, ImeState, InputKind, InputTarget, KeyAction, KeyInfo,
    KeydownOutcome, LongPressEvent, LongPressHandler, LongPressTarget, Mods, NodeId, PinchEvent,
    PinchHandler, PinchTarget, PointerButton, PointerEvent, PointerHandler, PointerTarget, Router,
    RouterOutlet, SpatialNavDirection, SwipeDirection, SwipeEvent, SwipeHandler, SwipeTarget,
    TextEditSnapshot, TextInputHost, TouchCalibrationMatrix, TouchPhaseKind, ViewFragment,
    ViewTree, ViewportInsets, WheelEvent, WheelHandler, WheelTarget, A11Y_ID_OFFSET,
    CARET_RIGHT_MARGIN, TOUCH_SLOP_PX,
};
#[cfg(any(feature = "preview", feature = "studio-host"))]
pub use view_tree::{
    normalize_preview_path_key, InspectedNodeInfo, PreviewSavedNodes, SavedPreviewNode,
};
