//! Compact per-channel transition values eliminating 3x full `PaintStyle` copies per slot.

mod interpolate;
pub(in crate::view_tree::style_bridge::transitions) use self::interpolate::sync_paint_slot;
use self::interpolate::{lerp_box_decor_channel, lerp_gradient_channel};
use krui_style::{
    lerp_color, lerp_f32, lerp_transform, lerp_transform_list, BoxShadow, Color, ConicGradient,
    CornerRadii, CssFilterEffect, LinearGradient, PaintStyle, RadialCoord, RadialGradient,
    ShadowStack, StandaloneTransform, Transform2D, TransformListRef, TransitionMask,
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum TransitionChannelValue {
    Transform {
        transform: Transform2D,
        transform_list: TransformListRef,
        standalone: StandaloneTransform,
    },
    Opacity(f32),
    BgColor(Color),
    TextColor(Color),
    BorderColor {
        primary: Color,
        sides: Option<[Color; 4]>,
    },
    BoxShadow {
        primary: Option<BoxShadow>,
        secondary: Option<BoxShadow>,
        stack: ShadowStack,
    },
    BackdropFilter(f32),
    BorderRadius {
        radii: CornerRadii,
        pct_mask: u8,
    },
    BorderWidth {
        width: f32,
        style_mask: u8,
    },
    Outline {
        outline_color: Color,
        outline_width: f32,
        outline_offset: f32,
    },
    Gradients {
        radial: Option<RadialGradient>,
        conic: Option<ConicGradient>,
        linear: Option<LinearGradient>,
        bg_size_scale: Option<(f32, f32)>,
        bg_position: Option<(RadialCoord, RadialCoord)>,
    },
    Filter(CssFilterEffect),
}

impl TransitionChannelValue {
    pub(crate) fn extract(paint: &PaintStyle, bit: u16) -> Self {
        match bit {
            TransitionMask::TRANSFORM => Self::Transform {
                transform: paint.transform,
                transform_list: paint.transform_list,
                standalone: paint.standalone_transform,
            },
            TransitionMask::OPACITY => Self::Opacity(paint.opacity),
            TransitionMask::BG_COLOR => Self::BgColor(paint.background_color),
            TransitionMask::TEXT_COLOR => Self::TextColor(paint.text_color),
            TransitionMask::BORDER_COLOR => Self::BorderColor {
                primary: paint.border_color,
                sides: paint.border_side_colors,
            },
            TransitionMask::BOX_SHADOW => Self::BoxShadow {
                primary: paint.box_shadow,
                secondary: paint.secondary_shadow,
                stack: paint.shadow_stack,
            },
            TransitionMask::BACKDROP_FILTER => Self::BackdropFilter(paint.backdrop_blur_px),
            TransitionMask::BORDER_RADIUS => Self::BorderRadius {
                radii: paint.effective_corner_radii(),
                pct_mask: paint.corner_radii_pct_mask,
            },
            TransitionMask::BORDER_WIDTH => Self::BorderWidth {
                width: paint.border_width,
                style_mask: paint.border_style_mask,
            },
            TransitionMask::OUTLINE => Self::Outline {
                outline_color: paint.outline_color,
                outline_width: paint.outline_width,
                outline_offset: paint.outline_offset,
            },
            TransitionMask::FILTER => Self::Filter(paint.filter),
            _ => Self::Gradients {
                radial: paint.radial_gradient,
                conic: paint.conic_gradient,
                linear: paint.background_gradient,
                bg_size_scale: paint.bg_size_scale,
                bg_position: paint.bg_position,
            },
        }
    }

    pub(crate) fn differs_from_paint(self, bit: u16, paint: &PaintStyle) -> bool {
        match self {
            Self::Transform {
                transform,
                transform_list,
                standalone,
            } => {
                transform != paint.transform
                    || transform_list != paint.transform_list
                    || standalone != paint.standalone_transform
            }
            Self::Opacity(op) => (op - paint.opacity).abs() > 1e-4,
            Self::BgColor(c) => c != paint.background_color,
            Self::TextColor(c) => c != paint.text_color,
            Self::BorderColor { primary, sides } => {
                primary != paint.border_color || sides != paint.border_side_colors
            }
            Self::BoxShadow {
                primary,
                secondary,
                stack,
            } => {
                primary != paint.box_shadow
                    || secondary != paint.secondary_shadow
                    || stack != paint.shadow_stack
            }
            Self::BackdropFilter(b) => (b - paint.backdrop_blur_px).abs() > 1e-3,
            Self::BorderRadius { radii, pct_mask } => {
                radii != paint.effective_corner_radii() || pct_mask != paint.corner_radii_pct_mask
            }
            Self::BorderWidth { width, .. } => (width - paint.border_width).abs() > 1e-3,
            Self::Outline {
                outline_color,
                outline_width,
                outline_offset,
            } => {
                outline_color != paint.outline_color
                    || (outline_width - paint.outline_width).abs() > 1e-3
                    || (outline_offset - paint.outline_offset).abs() > 1e-3
            }
            Self::Gradients {
                radial,
                conic,
                linear,
                bg_size_scale,
                bg_position,
            } => {
                let _ = bit;
                radial != paint.radial_gradient
                    || conic != paint.conic_gradient
                    || linear != paint.background_gradient
                    || bg_size_scale != paint.bg_size_scale
                    || bg_position != paint.bg_position
            }
            Self::Filter(f) => f != paint.filter,
        }
    }

    pub(crate) fn lerp(self, other: Self, box_size: (f32, f32), eased_t: f32) -> Self {
        let clamped_t = eased_t.clamp(0.0, 1.0);
        let box_w = if box_size.0.is_finite() && box_size.0 > 0.0 {
            box_size.0
        } else {
            1.0
        };
        let box_h = if box_size.1.is_finite() && box_size.1 > 0.0 {
            box_size.1
        } else {
            1.0
        };
        match (self, other) {
            (
                Self::Transform {
                    transform: fa,
                    transform_list: la,
                    standalone: sa,
                },
                Self::Transform {
                    transform: fb,
                    transform_list: lb,
                    standalone: sb,
                },
            ) => Self::Transform {
                transform: lerp_transform(fa, fb, eased_t),
                transform_list: lerp_transform_list(la, lb, box_w, box_h, eased_t),
                standalone: StandaloneTransform::lerp(sa, sb, eased_t),
            },
            (Self::Opacity(a), Self::Opacity(b)) => {
                Self::Opacity(lerp_f32(a, b, clamped_t).clamp(0.0, 1.0))
            }
            (Self::BgColor(a), Self::BgColor(b)) => Self::BgColor(lerp_color(a, b, clamped_t)),
            (Self::TextColor(a), Self::TextColor(b)) => {
                Self::TextColor(lerp_color(a, b, clamped_t))
            }
            (Self::BackdropFilter(a), Self::BackdropFilter(b)) => {
                Self::BackdropFilter(lerp_f32(a, b, clamped_t).max(0.0))
            }
            (
                Self::BorderRadius {
                    radii: a,
                    pct_mask: ma,
                },
                Self::BorderRadius {
                    radii: b,
                    pct_mask: mb,
                },
            ) => lerp_border_radius_channel((a, ma), (b, mb), (box_w, box_h), clamped_t),
            (
                a @ (Self::BorderColor { .. }
                | Self::BoxShadow { .. }
                | Self::BorderWidth { .. }
                | Self::Outline { .. }),
                b,
            ) => lerp_box_decor_channel(a, b, clamped_t),
            (a @ Self::Gradients { .. }, b) => lerp_gradient_channel(a, b, clamped_t),
            (Self::Filter(a), Self::Filter(b)) => Self::Filter(a.lerp(b, clamped_t)),
            (_, target) => target,
        }
    }

    pub(crate) fn apply_to(self, out: &mut PaintStyle) {
        match self {
            Self::Transform {
                transform,
                transform_list,
                standalone,
            } => {
                out.transform = transform;
                out.transform_list = transform_list;
                out.standalone_transform = standalone;
            }
            Self::Opacity(op) => out.opacity = op,
            Self::BgColor(c) => out.background_color = c,
            Self::TextColor(c) => out.text_color = c,
            Self::BorderColor { primary, sides } => {
                out.border_color = primary;
                out.border_side_colors = sides;
            }
            Self::BoxShadow {
                primary,
                secondary,
                stack,
            } => {
                out.box_shadow = primary;
                out.secondary_shadow = secondary;
                out.shadow_stack = stack;
            }
            Self::BackdropFilter(b) => out.backdrop_blur_px = b,
            Self::BorderRadius { radii, pct_mask } => {
                out.corner_radii = radii;
                out.corner_radii_pct_mask = pct_mask;
                out.border_radius = radii.max_radius();
            }
            Self::BorderWidth { width, style_mask } => {
                out.border_width = width;
                out.raw_border_width = width;
                if width > 0.0 {
                    out.border_style_mask = style_mask;
                }
            }
            Self::Outline {
                outline_color,
                outline_width,
                outline_offset,
            } => {
                out.outline_color = outline_color;
                out.outline_width = outline_width;
                out.outline_offset = outline_offset;
            }
            Self::Gradients {
                radial,
                conic,
                linear,
                bg_size_scale,
                bg_position,
            } => {
                out.radial_gradient = radial;
                out.conic_gradient = conic;
                out.background_gradient = linear;
                out.bg_size_scale = bg_size_scale;
                out.bg_position = bg_position;
            }
            Self::Filter(f) => out.filter = f,
        }
    }
}

fn lerp_border_radius_channel(
    (a, ma): (CornerRadii, u8),
    (b, mb): (CornerRadii, u8),
    (box_w, box_h): (f32, f32),
    t: f32,
) -> TransitionChannelValue {
    if ma == mb {
        return TransitionChannelValue::BorderRadius {
            radii: CornerRadii {
                top_left: lerp_f32(a.top_left, b.top_left, t).max(0.0),
                top_right: lerp_f32(a.top_right, b.top_right, t).max(0.0),
                bottom_right: lerp_f32(a.bottom_right, b.bottom_right, t).max(0.0),
                bottom_left: lerp_f32(a.bottom_left, b.bottom_left, t).max(0.0),
            },
            pct_mask: ma,
        };
    }
    let ref_span = box_w.min(box_h);
    let res = |v: f32, mask: u8, bit: u8| {
        let s = if v.is_finite() { v.max(0.0) } else { 0.0 };
        if (mask & (1_u8 << bit)) != 0 {
            s * 0.01 * ref_span
        } else {
            s
        }
    };
    TransitionChannelValue::BorderRadius {
        radii: CornerRadii {
            top_left: lerp_f32(res(a.top_left, ma, 0), res(b.top_left, mb, 0), t).max(0.0),
            top_right: lerp_f32(res(a.top_right, ma, 1), res(b.top_right, mb, 1), t).max(0.0),
            bottom_right: lerp_f32(res(a.bottom_right, ma, 2), res(b.bottom_right, mb, 2), t)
                .max(0.0),
            bottom_left: lerp_f32(res(a.bottom_left, ma, 3), res(b.bottom_left, mb, 3), t).max(0.0),
        },
        pct_mask: 0,
    }
}
