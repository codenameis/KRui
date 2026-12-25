//! Compositor paint patch operations (`PaintPatchOp`) for `@keyframes` and style transitions.

use crate::affine::Transform2D;
use crate::animation_spec::AnimationListRef;
use crate::box_layout::CornerRadii;
use crate::color::Color;
use crate::gradient_radial::{RadialCoord, RadialGradient};
use crate::paint_style::{BoxShadow, LinearGradient, ObjectFit, PaintStyle, UserSelect};
use crate::shadow_stack::ShadowStack;
use crate::standalone_transform::{OriginAxis, TranslateAxis};
use crate::transform3d::TransformListRef;
use crate::transition::TransitionSpec;

/// Paint/compositing field mutation used by `@keyframes` and style transitions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PaintPatchOp {
    /// Sets `paint.background_color`.
    BackgroundColor(Color),
    /// Sets `paint.background_gradient`.
    BackgroundGradient(Option<LinearGradient>),
    /// Sets `paint.text_color`, clears `inherits_text_color`, and marks `provides_inherited_text_color`.
    TextColor(Color),
    /// Sets `paint.border_color` and clears per-side `paint.border_side_colors`.
    BorderColor(Color),
    /// Sets authored `paint.raw_border_width` and syncs computed `paint.border_width`.
    BorderWidth(f32),
    /// Sets `paint.border_style_mask` and syncs computed `paint.border_width`.
    BorderStyleMask(u8),
    /// Sets `paint.border_radius`.
    BorderRadius(f32),
    /// Sets `paint.corner_radii` and syncs `paint.border_radius`.
    CornerRadii(CornerRadii),
    /// Sets one corner radius (`0=tl, 1=tr, 2=br, 3=bl`) and syncs `paint.border_radius`.
    CornerRadiusSide(u8, f32),
    /// Sets `paint.border_bottom_width`.
    BorderBottomWidth(f32),
    /// Sets `paint.border_bottom_color`.
    BorderBottomColor(Color),
    /// Sets `paint.border_side_colors`.
    BorderSideColors(Option<[Color; 4]>),
    /// Sets one border side color (`0=top, 1=right, 2=bottom, 3=left`) in `paint.border_side_colors`.
    BorderSideColor(u8, Color),
    /// Sets `paint.outline_width`.
    OutlineWidth(f32),
    /// Sets `paint.outline_offset`.
    OutlineOffset(f32),
    /// Sets `paint.outline_color`.
    OutlineColor(Color),
    /// Sets `paint.opacity`.
    Opacity(f32),
    /// Sets `paint.transform`.
    Transform(Transform2D),
    /// Sets `paint.box_shadow`.
    BoxShadow(Option<BoxShadow>),
    /// Sets `paint.secondary_shadow`.
    SecondaryShadow(Option<BoxShadow>),
    /// Sets `paint.backdrop_blur_px`.
    BackdropBlurPx(f32),
    /// Sets `paint.user_select`.
    UserSelect(UserSelect),
    /// Sets `paint.object_fit`.
    ObjectFit(ObjectFit),
    /// Sets `paint.transition`.
    Transition(TransitionSpec),
    /// Sets `(paint.caret_color, paint.caret_uses_current_color)`.
    CaretColor(Option<Color>, bool),
    /// Sets `paint.selection_background`.
    SelectionBackground(Option<Color>),
    /// Sets `paint.selection_color`.
    SelectionColor(Option<Color>),
    /// Sets `paint.placeholder_color`.
    PlaceholderColor(Option<Color>),
    /// Sets `paint.placeholder_opacity`.
    PlaceholderOpacity(f32),
    /// Sets `(paint.accent_color, paint.author_accent_color)`.
    AccentColor(Option<Color>, bool),
    /// Sets `paint.scrollbar_color`.
    ScrollbarColor(Option<(Color, Color)>),
    /// Sets `paint.radial_gradient`.
    RadialGradient(Option<RadialGradient>),
    /// Sets `paint.bg_size_scale`.
    BgSizeScale(Option<(f32, f32)>),
    /// Sets `paint.bg_position`.
    BgPosition(Option<(RadialCoord, RadialCoord)>),
    /// Sets `paint.appearance_none`.
    AppearanceNone(bool),
    /// Sets `paint.shadow_stack` and syncs `box_shadow`/`secondary_shadow`.
    ShadowStack(ShadowStack),
    /// Sets `paint.standalone_transform.translate_x` and `translate_y`.
    Translate(TranslateAxis, TranslateAxis),
    /// Sets `paint.standalone_transform.rotate_deg`.
    RotateDeg(f32),
    /// Sets `paint.standalone_transform.scale_x` and `scale_y`.
    Scale(f32, f32),
    /// Sets `paint.standalone_transform.origin_x` and `origin_y`.
    TransformOrigin(OriginAxis, OriginAxis),
    /// Sets `paint.transform_list`.
    TransformList(TransformListRef),
    /// Sets `paint.animations`.
    Animations(AnimationListRef),
}

impl PaintPatchOp {
    /// Applies this paint mutation to `paint`.
    pub fn apply_to(self, paint: &mut PaintStyle) {
        match self {
            Self::BackgroundColor(v) => paint.background_color = v,
            Self::BackgroundGradient(v) => paint.background_gradient = v,
            Self::TextColor(v) => apply_text_color_patch(paint, v),
            Self::BorderColor(v) => (paint.border_color, paint.border_side_colors) = (v, None),
            Self::BorderWidth(v) => {
                let _ = paint.set_raw_border_width(v);
            }
            Self::BorderStyleMask(m) => {
                let _ = paint.set_border_style_mask(m);
            }
            Self::BorderRadius(v) => {
                (paint.border_radius, paint.corner_radii) = (v, CornerRadii::all(v));
                paint.corner_radii_pct_mask = 0;
            }
            Self::CornerRadii(v) => {
                (paint.corner_radii, paint.border_radius) = (v, v.max_radius());
                paint.corner_radii_pct_mask = 0;
            }
            Self::CornerRadiusSide(idx, v) => apply_corner_radius_side(paint, idx, v),
            Self::BorderBottomWidth(v) => paint.border_bottom_width = v,
            Self::BorderBottomColor(v) => paint.border_bottom_color = v,
            Self::BorderSideColors(v) => paint.border_side_colors = v,
            Self::BorderSideColor(side, c) => apply_border_side_color(paint, side, c),
            Self::OutlineWidth(v) => paint.outline_width = v,
            Self::OutlineOffset(v) => paint.outline_offset = v,
            Self::OutlineColor(v) => paint.outline_color = v,
            Self::Opacity(v) => paint.opacity = v,
            Self::Transform(v) => paint.transform = v,
            Self::BoxShadow(v) => sync_shadow_pair(paint, v, paint.secondary_shadow),
            Self::SecondaryShadow(v) => sync_shadow_pair(paint, paint.box_shadow, v),
            Self::BackdropBlurPx(v) => paint.backdrop_blur_px = v,
            Self::UserSelect(v) => paint.user_select = v,
            Self::ObjectFit(v) => paint.object_fit = v,
            Self::Transition(v) => paint.transition = v,
            Self::CaretColor(c, cur) => {
                paint.caret_color = c;
                paint.flags.set_caret_uses_current_color(cur);
            }
            Self::SelectionBackground(v) => paint.selection_background = v,
            Self::SelectionColor(v) => paint.selection_color = v,
            Self::PlaceholderColor(v) => paint.placeholder_color = v,
            Self::PlaceholderOpacity(v) => paint.placeholder_opacity = v,
            Self::AccentColor(c, auth) => {
                paint.accent_color = c;
                paint.flags.set_author_accent_color(auth);
            }
            Self::ScrollbarColor(v) => paint.scrollbar_color = v,
            Self::RadialGradient(v) => paint.radial_gradient = v,
            Self::BgSizeScale(v) => paint.bg_size_scale = v,
            Self::BgPosition(v) => paint.bg_position = v,
            Self::AppearanceNone(v) => paint.flags.set_appearance_none(v),
            Self::ShadowStack(v) => apply_shadow_stack(paint, v),
            Self::Translate(tx, ty) => {
                (
                    paint.standalone_transform.translate_x,
                    paint.standalone_transform.translate_y,
                ) = (tx, ty);
            }
            Self::RotateDeg(deg) => paint.standalone_transform.rotate_deg = deg,
            Self::Scale(sx, sy) => {
                (
                    paint.standalone_transform.scale_x,
                    paint.standalone_transform.scale_y,
                ) = (sx, sy);
            }
            Self::TransformOrigin(ox, oy) => {
                (
                    paint.standalone_transform.origin_x,
                    paint.standalone_transform.origin_y,
                ) = (ox, oy);
            }
            Self::TransformList(tl) => paint.transform_list = tl,
            Self::Animations(anims) => paint.animations = anims,
        }
    }
}

fn apply_text_color_patch(paint: &mut PaintStyle, color: Color) {
    paint.text_color = color;
    paint.flags.set_inherits_text_color(false);
    paint.flags.set_provides_inherited_text_color(true);
}

fn apply_corner_radius_side(paint: &mut PaintStyle, idx: u8, value: f32) {
    let mut cr = paint.effective_corner_radii();
    let bit = idx & 3;
    match bit {
        0 => cr.top_left = value,
        1 => cr.top_right = value,
        2 => cr.bottom_right = value,
        _ => cr.bottom_left = value,
    }
    paint.corner_radii_pct_mask &= !(1_u8 << bit);
    (paint.corner_radii, paint.border_radius) = (cr, cr.max_radius());
}

fn apply_border_side_color(paint: &mut PaintStyle, side: u8, color: Color) {
    let mut s = paint.border_side_colors.unwrap_or([paint.border_color; 4]);
    s[(side as usize) & 3] = color;
    paint.border_side_colors = Some(s);
}

fn apply_shadow_stack(paint: &mut PaintStyle, stack: ShadowStack) {
    paint.shadow_stack = stack;
    paint.box_shadow = stack.first();
    paint.secondary_shadow = stack.second();
}

fn sync_shadow_pair(
    paint: &mut PaintStyle,
    primary: Option<BoxShadow>,
    secondary: Option<BoxShadow>,
) {
    let mut layers = [BoxShadow::default(); 2];
    let mut len = 0_usize;
    if let Some(p) = primary {
        layers[len] = p;
        len += 1;
    }
    if let Some(s) = secondary {
        layers[len] = s;
        len += 1;
    }
    apply_shadow_stack(paint, ShadowStack::from_layers(&layers[..len]));
}
