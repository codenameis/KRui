//! Compact per-channel transition values eliminating 3x full `PaintStyle` copies per slot.

use super::{RunningPaintSlot, SlotTiming};
use krui_style::{
    lerp_color, lerp_f32, lerp_opt_linear, lerp_opt_radial, lerp_opt_shadow, lerp_transform,
    lerp_transform_list, paint_differs_on_mask, BoxShadow, Color, CornerRadii, LinearGradient,
    PaintStyle, RadialCoord, RadialGradient, ShadowStack, StandaloneTransform, Transform2D,
    TransformListRef, TransitionClause, TransitionMask,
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
    BorderRadius(CornerRadii),
    BorderWidth {
        width: f32,
        bottom_width: f32,
        style_mask: u8,
    },
    Outline {
        outline_color: Color,
        bottom_color: Color,
        outline_width: f32,
        outline_offset: f32,
    },
    Gradients {
        radial: Option<RadialGradient>,
        linear: Option<LinearGradient>,
        bg_size_scale: Option<(f32, f32)>,
        bg_position: Option<(RadialCoord, RadialCoord)>,
    },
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
            TransitionMask::BORDER_RADIUS => Self::BorderRadius(paint.effective_corner_radii()),
            TransitionMask::BORDER_WIDTH => Self::BorderWidth {
                width: paint.border_width,
                bottom_width: paint.border_bottom_width,
                style_mask: paint.border_style_mask,
            },
            TransitionMask::OUTLINE => Self::Outline {
                outline_color: paint.outline_color,
                bottom_color: paint.border_bottom_color,
                outline_width: paint.outline_width,
                outline_offset: paint.outline_offset,
            },
            _ => Self::Gradients {
                radial: paint.radial_gradient,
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
            Self::BorderRadius(cr) => cr != paint.effective_corner_radii(),
            Self::BorderWidth {
                width,
                bottom_width,
                ..
            } => {
                (width - paint.border_width).abs() > 1e-3
                    || (bottom_width - paint.border_bottom_width).abs() > 1e-3
            }
            Self::Outline {
                outline_color,
                bottom_color,
                outline_width,
                outline_offset,
            } => {
                outline_color != paint.outline_color
                    || bottom_color != paint.border_bottom_color
                    || (outline_width - paint.outline_width).abs() > 1e-3
                    || (outline_offset - paint.outline_offset).abs() > 1e-3
            }
            Self::Gradients {
                radial,
                linear,
                bg_size_scale,
                bg_position,
            } => {
                let _ = bit;
                radial != paint.radial_gradient
                    || linear != paint.background_gradient
                    || bg_size_scale != paint.bg_size_scale
                    || bg_position != paint.bg_position
            }
        }
    }

    pub(crate) fn lerp(self, other: Self, eased_t: f32) -> Self {
        let clamped_t = eased_t.clamp(0.0, 1.0);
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
                transform_list: lerp_transform_list(la, lb, 100.0, 100.0, eased_t),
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
            (Self::BorderRadius(a), Self::BorderRadius(b)) => Self::BorderRadius(CornerRadii {
                top_left: lerp_f32(a.top_left, b.top_left, clamped_t).max(0.0),
                top_right: lerp_f32(a.top_right, b.top_right, clamped_t).max(0.0),
                bottom_right: lerp_f32(a.bottom_right, b.bottom_right, clamped_t).max(0.0),
                bottom_left: lerp_f32(a.bottom_left, b.bottom_left, clamped_t).max(0.0),
            }),
            (
                a @ (Self::BorderColor { .. }
                | Self::BoxShadow { .. }
                | Self::BorderWidth { .. }
                | Self::Outline { .. }),
                b,
            ) => lerp_box_decor_channel(a, b, clamped_t),
            (a @ Self::Gradients { .. }, b) => lerp_gradient_channel(a, b, clamped_t),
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
            Self::BorderRadius(cr) => {
                out.corner_radii = cr;
                out.border_radius = cr.max_radius();
            }
            Self::BorderWidth {
                width,
                bottom_width,
                style_mask,
            } => {
                out.border_width = width;
                out.raw_border_width = width;
                if width > 0.0 {
                    out.border_style_mask = style_mask;
                }
                out.border_bottom_width = bottom_width;
            }
            Self::Outline {
                outline_color,
                bottom_color,
                outline_width,
                outline_offset,
            } => {
                out.outline_color = outline_color;
                out.border_bottom_color = bottom_color;
                out.outline_width = outline_width;
                out.outline_offset = outline_offset;
            }
            Self::Gradients {
                radial,
                linear,
                bg_size_scale,
                bg_position,
            } => {
                out.radial_gradient = radial;
                out.background_gradient = linear;
                out.bg_size_scale = bg_size_scale;
                out.bg_position = bg_position;
            }
        }
    }
}

fn lerp_box_decor_channel(
    a: TransitionChannelValue,
    b: TransitionChannelValue,
    clamped_t: f32,
) -> TransitionChannelValue {
    use TransitionChannelValue::{BorderColor, BorderWidth, BoxShadow, Outline};
    match (a, b) {
        (
            BorderColor {
                primary: pa,
                sides: sa,
            },
            BorderColor {
                primary: pb,
                sides: sb,
            },
        ) => BorderColor {
            primary: lerp_color(pa, pb, clamped_t),
            sides: (sa.is_some() || sb.is_some()).then(|| {
                let fa = sa.unwrap_or([pa; 4]);
                let ta = sb.unwrap_or([pb; 4]);
                [0, 1, 2, 3].map(|i| lerp_color(fa[i], ta[i], clamped_t))
            }),
        },
        (
            BoxShadow {
                primary: pa,
                secondary: sa,
                stack: xa,
            },
            BoxShadow {
                primary: pb,
                secondary: sb,
                stack: xb,
            },
        ) => BoxShadow {
            primary: lerp_opt_shadow(pa, pb, clamped_t),
            secondary: lerp_opt_shadow(sa, sb, clamped_t),
            stack: ShadowStack::lerp(xa, xb, clamped_t),
        },
        (
            BorderWidth {
                width: wa,
                bottom_width: ba,
                style_mask: ma,
            },
            BorderWidth {
                width: wb,
                bottom_width: bb,
                style_mask: mb,
            },
        ) => {
            let bw = lerp_f32(wa, wb, clamped_t).max(0.0);
            BorderWidth {
                width: bw,
                bottom_width: lerp_f32(ba, bb, clamped_t).max(0.0),
                style_mask: if bw > 0.0 { ma | mb } else { 0 },
            }
        }
        (
            Outline {
                outline_color: oa,
                bottom_color: ba,
                outline_width: wa,
                outline_offset: fa,
            },
            Outline {
                outline_color: ob,
                bottom_color: bb,
                outline_width: wb,
                outline_offset: fb,
            },
        ) => Outline {
            outline_color: lerp_color(oa, ob, clamped_t),
            bottom_color: lerp_color(ba, bb, clamped_t),
            outline_width: lerp_f32(wa, wb, clamped_t).max(0.0),
            outline_offset: lerp_f32(fa, fb, clamped_t),
        },
        (_, target) => target,
    }
}

fn lerp_gradient_channel(
    a: TransitionChannelValue,
    b: TransitionChannelValue,
    clamped_t: f32,
) -> TransitionChannelValue {
    let (
        TransitionChannelValue::Gradients {
            radial: ra,
            linear: la,
            bg_size_scale: sa,
            bg_position: pa,
        },
        TransitionChannelValue::Gradients {
            radial: rb,
            linear: lb,
            bg_size_scale: sb,
            bg_position: pb,
        },
    ) = (a, b)
    else {
        return b;
    };
    let bg_size_scale = match (sa, sb) {
        (Some(x), Some(y)) => Some((
            lerp_f32(x.0, y.0, clamped_t).max(0.0),
            lerp_f32(x.1, y.1, clamped_t).max(0.0),
        )),
        (Some(x), None) => Some((
            lerp_f32(x.0, 1.0, clamped_t).max(0.0),
            lerp_f32(x.1, 1.0, clamped_t).max(0.0),
        )),
        (None, Some(y)) => Some((
            lerp_f32(1.0, y.0, clamped_t).max(0.0),
            lerp_f32(1.0, y.1, clamped_t).max(0.0),
        )),
        (None, None) => None,
    };
    TransitionChannelValue::Gradients {
        radial: lerp_opt_radial(ra, rb, clamped_t),
        linear: lerp_opt_linear(la, lb, clamped_t),
        bg_size_scale,
        bg_position: if clamped_t < 0.5 { pa } else { pb },
    }
}

pub(super) fn sync_paint_slot(
    slots: &mut Vec<RunningPaintSlot>,
    bit: u16,
    prev_target: &PaintStyle,
    new_target: &PaintStyle,
    cl: Option<TransitionClause>,
) {
    let existing_idx = slots.iter().position(|s| s.bit == bit);
    let Some(cl) = cl.filter(|c| c.duration_ms > 0 || c.delay_ms > 0) else {
        if let Some(i) = existing_idx {
            slots.remove(i);
        }
        return;
    };
    if let Some(idx) = existing_idx {
        let old = slots[idx];
        if !old.to.differs_from_paint(bit, new_target) {
            return;
        }
        let (_, eased) = old.timing.raw_and_eased();
        let cur = old.from.lerp(old.to, eased);
        let reversing = !old
            .reversing_adjusted_start
            .differs_from_paint(bit, new_target);
        let (reversing_adjusted_start, timing) = if reversing {
            (
                old.to,
                old.timing.reversed(cl.duration_ms, cl.delay_ms, cl.curve),
            )
        } else {
            (
                TransitionChannelValue::extract(prev_target, bit),
                SlotTiming::new(cl.duration_ms, cl.delay_ms, cl.curve),
            )
        };
        slots[idx] = RunningPaintSlot {
            bit,
            from: cur,
            to: TransitionChannelValue::extract(new_target, bit),
            reversing_adjusted_start,
            timing,
        };
        return;
    }
    if paint_differs_on_mask(prev_target, new_target, TransitionMask(bit)) {
        slots.push(RunningPaintSlot::from_paint(
            bit,
            prev_target,
            new_target,
            prev_target,
            SlotTiming::new(cl.duration_ms, cl.delay_ms, cl.curve),
        ));
    }
}
