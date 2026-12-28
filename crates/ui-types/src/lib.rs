//! # `krui-ui-types`
//!
//! Lightweight, `#![forbid(unsafe_code)]` shared types used by both the native KRui engine
//! (`krui-core`) and the browser native DOM backend (`krui-web`).
//!
//! Contains zero heavy dependencies (`stylo`, `taffy`, `cosmic-text`, `tiny-skia`, `wgpu`).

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

mod asset_loader;
mod bridge;
mod canvas_2d;
mod directive;
mod events;
mod gestures;
mod hangul_automaton;
mod image_source;
mod ime;
mod input_primitives;
mod input_routing;
mod media;
mod svg_codec;
#[cfg(feature = "svg-runtime")]
mod svg_primitives;
#[cfg(feature = "svg-runtime")]
mod svg_runtime_parse;
#[cfg(feature = "svg-runtime")]
mod svg_runtime_path;
#[cfg(feature = "svg-runtime")]
mod svg_runtime_xml;
mod task_spawner;
mod widget_snapshot;

pub use asset_loader::{
    AssetLoader, MAX_SVG_ASSET_BYTES, decode_svg_data_uri, is_data_uri, is_remote_url,
};
pub use bridge::{
    A11Y_ID_OFFSET, A11yId, BridgeNodeId, DispatchedEvent, EventKind, EventModifiers,
    EventTargetId, NodeId, RetainedTreeBridge, UiDomEventKind,
};
pub use canvas_2d::{
    BatchMarker, BatchRect, BatchSegment, CanvasCommand, CanvasContext2D, CanvasDraw,
    CanvasFillRule, CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin,
    CanvasMarkerShape, CanvasRedrawMode, CanvasStrokePaint, CanvasTextAlign, PathSegment, Size,
    apply_color_alpha,
};
pub use directive::{
    BareDirectiveUnitArg, BareDirectiveZeroArg, DirectiveControl, IntoDirectiveControl,
    InvokeBareDirective,
};
pub use events::{
    ButtonKind, InputKind, KeydownOutcome, LongPressHandler, Mods, PinchHandler, PointerButton,
    PointerEvent, PointerHandler, PreventDefaultKeyGuard, PreventDefaultWheelGuard, SwipeHandler,
    WheelEvent, WheelHandler, clear_prevent_default_key, clear_prevent_default_wheel,
    prevent_default_key, prevent_default_wheel, scope_prevent_default_key,
    scope_prevent_default_wheel, take_prevent_default_key, take_prevent_default_wheel,
};
pub use gestures::{
    GestureConfig, GesturePhase, LongPressEvent, MultiTouchRecognizer, PinchEvent,
    RecognizedGesture, SwipeDirection, SwipeEvent,
};
pub use hangul_automaton::{Hangul2BulsikAutomaton, HangulStep};
pub use image_source::{DecodedImage, ExternalTextureId, ImageId, ImageSource};
pub use ime::{
    EditingState, EditorActionKind, ImeEvent, TextInputHost, clamp_to_char_boundary_floor,
    composing_cursor_bytes, compute_utf8_delete_surrounding, resolve_relative_utf16_cursor,
    utf8_to_utf16_offset, utf8_to_utf16_range, utf16_to_utf8_offset, utf16_to_utf8_range,
};
pub use input_routing::{
    CalibrationPair, FocusState, FocusableCandidate, ImeFocusMode, KeyAction, KeyInfo,
    SpatialNavDirection, TouchCalibrationMatrix, TouchPhaseKind, ViewportInsets,
    next_spatial_focus,
};
pub use media::{SvgColor, SvgVectorOp, SvgVectorTemplate, compute_object_fit_placement};
pub use svg_codec::{decode_svg_template_compact, encode_svg_template_compact};
#[cfg(feature = "svg-runtime")]
pub use svg_primitives::{
    SvgPaintState, build_svg_ellipse_segments, parse_svg_fill_rule, parse_svg_length,
    parse_svg_line_cap, parse_svg_line_join, parse_svg_paint, parse_svg_points, parse_svg_view_box,
    push_svg_circle_ops, push_svg_line_ops, push_svg_path_ops, push_svg_rect_ops,
};
#[cfg(feature = "svg-runtime")]
pub use svg_runtime_parse::parse_svg_markup_to_template;
#[cfg(feature = "svg-runtime")]
pub use svg_runtime_path::parse_svg_path_data;
pub use task_spawner::{AbortToken, TaskSpawner, Timestamp, UiWaker};
pub use widget_snapshot::{
    MAX_WIDGET_EDGE_PX, MAX_WIDGET_SCALE, MIN_WIDGET_SCALE, WidgetActionBinding, WidgetHotspot,
    WidgetRenderConfig, WidgetSizeClass, WidgetSnapshot,
};
