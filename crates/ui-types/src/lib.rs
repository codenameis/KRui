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

pub mod asset_loader;
pub mod binding_field;
pub mod canvas_2d;
pub mod control_flow;
pub mod directive;
pub mod events;
pub mod fast_path_anim;
pub mod for_key;
pub mod for_reconcile;
pub mod gestures;
pub mod hangul_automaton;
pub mod media;
pub mod svg_codec;
#[cfg(feature = "svg-runtime")]
pub mod svg_primitives;
#[cfg(feature = "svg-runtime")]
pub mod svg_runtime_parse;
#[cfg(feature = "svg-runtime")]
mod svg_runtime_path;
#[cfg(feature = "svg-runtime")]
mod svg_runtime_xml;
pub mod template_scalar;

pub use asset_loader::{
    decode_svg_data_uri, is_data_uri, is_remote_url, AssetLoader, MAX_SVG_ASSET_BYTES,
};
pub use binding_field::{KruiBindingField, PreviewDefault};
pub use canvas_2d::{
    apply_color_alpha, BatchMarker, BatchRect, BatchSegment, CanvasCommand, CanvasContext2D,
    CanvasDraw, CanvasFillRule, CanvasGradient, CanvasGradientStop, CanvasLineCap, CanvasLineJoin,
    CanvasMarkerShape, CanvasRedrawMode, CanvasStrokePaint, CanvasTextAlign, PathSegment, Size,
};
pub use directive::{
    BareDirectiveUnitArg, BareDirectiveZeroArg, DirectiveControl, IntoDirectiveControl,
    InvokeBareDirective,
};
pub use events::{
    clear_prevent_default_key, clear_prevent_default_wheel, prevent_default_key,
    prevent_default_wheel, scope_prevent_default_key, scope_prevent_default_wheel,
    take_prevent_default_key, take_prevent_default_wheel, ButtonKind, ClickBinding, ClickTarget,
    InputKind, InputTarget, KeydownOutcome, LongPressHandler, LongPressTarget, Mods, PinchHandler,
    PinchTarget, PointerButton, PointerEvent, PointerHandler, PointerTarget,
    PreventDefaultKeyGuard, PreventDefaultWheelGuard, SwipeHandler, SwipeTarget, WheelEvent,
    WheelHandler, WheelTarget,
};
pub use fast_path_anim::FrameClockTransformExt;
pub use for_key::{KruiEqProbe, KruiFallbackEq, KruiFallbackForKey, KruiForKey, KruiForKeyProbe};
pub use gestures::{
    GestureConfig, GesturePhase, LongPressEvent, MultiTouchRecognizer, PinchEvent,
    RecognizedGesture, SwipeDirection, SwipeEvent,
};
pub use hangul_automaton::{Hangul2BulsikAutomaton, HangulStep};
pub use krui_signals::{
    AsyncCommand, AsyncQuery, AsyncStatus, AsyncSubscription, AsyncWatch, ReadSignal,
};
pub use krui_style::{FastPathTransform, LayoutRect};
pub use media::{
    compute_object_fit_placement, DecodedImage, ExternalTextureId, ImageId, ImageSource, SvgColor,
    SvgVectorOp, SvgVectorTemplate,
};
pub use svg_codec::{decode_svg_template_compact, encode_svg_template_compact};
#[cfg(feature = "svg-runtime")]
pub use svg_primitives::{
    build_svg_ellipse_segments, parse_svg_fill_rule, parse_svg_length, parse_svg_line_cap,
    parse_svg_line_join, parse_svg_paint, parse_svg_points, parse_svg_view_box,
    push_svg_circle_ops, push_svg_line_ops, push_svg_path_ops, push_svg_rect_ops, SvgPaintState,
};
#[cfg(feature = "svg-runtime")]
pub use svg_runtime_parse::parse_svg_markup_to_template;
#[cfg(feature = "svg-runtime")]
pub use svg_runtime_path::parse_svg_path_data;
pub use template_scalar::{
    with_krui_for_source, IntoKruiTemplateScalar, KruiBoolCondition, KruiIterableSource,
    KruiLoopItem, KruiTemplateScalar,
};
