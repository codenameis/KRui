//! # `krui-style`
//!
//! Pure CSS value representation types shared across `krui-stylo-bridge`, `krui-layout`,
//! `krui-text`, `krui-core`, and `krui-renderer` (`LayoutStyle`, `TextStyle`, `PaintStyle`,
//! `KeyframesDef`, `FontFaceRule`, `HtmlTag`), plus BiDi text sanitization.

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

pub mod affine;
pub mod animation_spec;
pub mod box_edges;
pub mod box_layout;
pub mod box_shadow;
pub mod calc_len;
pub mod class_patch;
pub mod clip_path;
pub mod color;
pub mod cursor;
pub mod easing;
pub mod fast_path_transform;
pub mod filter;
pub mod font;
pub mod font_face;
pub mod gradient_radial;
pub mod gradient_stops;
pub mod grid;
pub mod homography3d;
pub mod html_tag;
pub mod keyframes;
pub mod layout_rect;
pub mod origin_axis;
pub mod paint_style;
pub mod profile;
pub mod rich_span;
pub mod shadow_stack;
pub mod standalone_transform;
pub mod transform3d;
pub mod transition;
pub mod transition_layout;
pub mod transition_lerp;
pub mod typography;

pub use affine::{Affine2, Transform2D};
pub use animation_spec::{
    AnimationDirection, AnimationFillMode, AnimationListRef, AnimationSpec, StaticAnimationSpec,
};
pub use box_edges::{
    BoxSide, ScrollbarWidth, UA_AUTO_ACCENT_COLOR, UA_IME_TARGET_BG_COLOR, UA_POPUP_BG_COLOR,
    UA_POPUP_BORDER_COLOR, UA_PRIMARY_TEXT_COLOR, UA_SCROLLBAR_THUMB_COLOR,
    UA_SECONDARY_TEXT_COLOR, UA_SELECTION_BG_COLOR, UA_SELECTION_BORDER_COLOR,
    UA_SLIDER_TRACK_COLOR, UA_TOOLTIP_BG_COLOR, UA_TOOLTIP_FG_COLOR,
};
pub use box_layout::{
    AlignItems, BoxSizing, ContainIntrinsicAxis, ContainIntrinsicSize, ContentVisibility,
    CornerRadii, Dimension, DisplayMode, Edges, FlexDirection, InsetEdges, JustifyContent,
    LayoutStyle, OverflowMode, PositionMode,
};
pub use calc_len::{CalcLenOp, CalcLenRef};
pub use class_patch::{LayoutPatchOp, PaintPatchOp, TextPatchOp};
pub use clip_path::{
    ClipCoord, ClipFillRule, ClipPathCmd, ClipPathCmdsRef, ClipPolygonRef, ClipRadius, ClipShape,
};
pub use color::Color;
pub use cursor::CursorStyle;
pub use easing::{
    lerp_f32, solve_cubic_bezier, LinearCurveRef, LinearStop, StepPosition, TransitionCurve,
};
pub use fast_path_transform::FastPathTransform;
pub use filter::CssFilterEffect;
pub use font::FontFamilyStack;
pub use font_face::{
    FontContainerFormat, FontFaceMetricsOverride, FontFaceRule, FontFaceSource, FontStyleSlope,
    UnicodeRange,
};
pub use gradient_radial::{resolve_radial_geometry, PointerCoordPair, RadialCoord, RadialGradient};
pub use gradient_stops::{
    rasterize_lut_rgba8, sample_premul_rgba, ConicGradient, GradientStop, GradientStopsRef,
};
pub use grid::{
    AutoRepeatMode, GridAutoFlow, GridLinePair, GridMaxTrack, GridMinTrack, GridPlacementAtom,
    GridTrack, GridTrackList, MAX_GRID_TRACKS,
};
pub use homography3d::{
    compute_projective_quad, inverse_project_point, mat4_has_perspective, mat4_perspective_origin,
    ProjectiveQuad,
};
pub use html_tag::HtmlTag;
pub use keyframes::{
    sample_keyframes, sample_keyframes_with_timing, sample_keyframes_with_timing_and_size,
    KeyframeStop, KeyframesDef,
};
pub use layout_rect::LayoutRect;
pub use paint_style::{BoxShadow, LinearGradient, ObjectFit, PaintStyle, UserSelect};
pub use profile::{
    ColorDepthBits, DamageRect, DamageTrackingMode, DisplayShape, DynamicSlotId, FramePacingMode,
    RootProfileAttrs, TierProfile,
};
pub use rich_span::{PseudoElementSpec, StyledTextSpan};
pub use shadow_stack::{ShadowStack, MAX_BOX_SHADOW_LAYERS};
pub use standalone_transform::{OriginAxis, StandaloneTransform, TranslateAxis};
pub use transform3d::{lerp_transform_list, Mat4, TransformLength, TransformListRef, TransformOp};
pub use transition::{
    paint_property_bit, parse_transition_delay_ms, parse_transition_property_list,
    parse_transition_time_ms, TransitionClause, TransitionExtraClauses, TransitionMask,
    TransitionSpec,
};
pub use transition_layout::{
    apply_layout_masked_lerp, layout_differs_on_mask, layout_property_bit, LayoutLerpEndpoint,
    LayoutTransitionMask,
};
pub use transition_lerp::{
    apply_masked_lerp, apply_masked_lerp_with_size, interpolate_paint, interpolate_paint_with_size,
    lerp_color, lerp_opt_conic, lerp_opt_linear, lerp_opt_radial, lerp_opt_shadow, lerp_transform,
    paint_differs_on_mask, sample_paint_clauses, sample_paint_clauses_with_size,
};
pub use typography::{
    parse_css_font_weight, parse_text_box_shorthand, FontVariation, FontVariationList, LineHeight,
    OverflowWrapMode, TextBoxEdge, TextBoxTrim, TextOverEdge, TextUnderEdge, WhiteSpaceMode,
    WordBreakMode, MAX_FONT_VARIATIONS,
};

/// Default body font size in logical pixels.
pub const DEFAULT_FONT_SIZE_PX: f32 = 16.0;

/// Normal CSS font weight (`400`).
pub const DEFAULT_FONT_WEIGHT: u16 = 400;

/// Default unitless line-height multiplier (`1.4`).
pub const DEFAULT_LINE_HEIGHT: f32 = 1.4;

/// Active light or dark media preference (`@media (prefers-color-scheme)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ColorScheme {
    /// Light mode (`prefers-color-scheme: light`).
    #[default]
    Light,
    /// Dark mode (`prefers-color-scheme: dark`).
    Dark,
}

/// Host/user color-scheme override policy (`System` follows OS theme, or force `Light` / `Dark`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ColorSchemePreference {
    /// Follow the operating system theme (or default light when headless).
    #[default]
    System,
    /// Always evaluate `@media (prefers-color-scheme: light)`.
    Light,
    /// Always evaluate `@media (prefers-color-scheme: dark)`.
    Dark,
}

/// Host/user reduced-motion override policy (`@media (prefers-reduced-motion)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ReducedMotionPreference {
    /// Follow the operating system setting (or `false` when headless).
    #[default]
    System,
    /// Force reduced motion (`prefers-reduced-motion: reduce`).
    Reduce,
    /// Allow full motion (`prefers-reduced-motion: no-preference`).
    NoPreference,
}

/// Horizontal text alignment inside an element box (`text-align: left | center | right`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum TextAlign {
    /// Left / start alignment.
    #[default]
    Left,
    /// Horizontal center alignment.
    Center,
    /// Right / end alignment.
    Right,
}

/// Source of [`TextStyle::text_align`], distinguishing authored/inherited alignment from defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum TextAlignOrigin {
    /// Implicit default alignment subject to flex-container fallback rules.
    #[default]
    Default,
    /// Explicitly authored via CSS, class patch, or inherited CSS rule.
    Explicit,
}

/// Base paragraph direction for BiDi shaping and alignment (`dir="auto|ltr|rtl"` / `direction: ltr | rtl`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum TextDirection {
    /// First-strong character BiDi detection.
    #[default]
    Auto,
    /// Left-to-right base direction.
    Ltr,
    /// Right-to-left base direction.
    Rtl,
}

mod compiled_style;
pub use compiled_style::{CompiledStyle, InheritedTextProps, TextStyle};

/// Returns `true` if `ch` is a Unicode BiDi directional override or isolate control character.
pub const fn is_bidi_control_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{061C}'
    )
}

/// Sanitizes dynamically interpolated or untrusted text before rendering.
pub fn sanitize_untrusted_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if is_bidi_control_char(ch) {
            continue;
        }
        if ch == '\0' || (ch.is_control() && ch != '\n' && ch != '\t') {
            continue;
        }
        out.push(ch);
    }
    out
}
