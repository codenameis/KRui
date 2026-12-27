//! Linear, radial, conic, and background-size interpolation helpers for `transition_lerp`.

use super::{lerp_color, lerp_f32};
use crate::color::Color;
use crate::gradient_radial::RadialGradient;
use crate::gradient_stops::ConicGradient;
use crate::paint_style::{LinearGradient, PaintStyle};

pub fn lerp_opt_linear(
    a: Option<LinearGradient>,
    b: Option<LinearGradient>,
    t: f32,
) -> Option<LinearGradient> {
    match (a, b) {
        (None, None) => None,
        (Some(ga), None) => (t < 0.995).then(|| LinearGradient {
            start_color: lerp_color(ga.start_color, Color::TRANSPARENT, t),
            end_color: lerp_color(ga.end_color, Color::TRANSPARENT, t),
            mid_color: ga.mid_color.map(|m| lerp_color(m, Color::TRANSPARENT, t)),
            ..ga
        }),
        (None, Some(gb)) => (t > 0.005).then(|| LinearGradient {
            start_color: lerp_color(Color::TRANSPARENT, gb.start_color, t),
            end_color: lerp_color(Color::TRANSPARENT, gb.end_color, t),
            mid_color: gb.mid_color.map(|m| lerp_color(Color::TRANSPARENT, m, t)),
            ..gb
        }),
        (Some(ga), Some(gb)) => {
            let mid = match (ga.mid_color, gb.mid_color) {
                (Some(ma), Some(mb)) => Some(lerp_color(ma, mb, t)),
                (Some(ma), None) => Some(lerp_color(
                    ma,
                    lerp_color(gb.start_color, gb.end_color, 0.5),
                    t,
                )),
                (None, Some(mb)) => Some(lerp_color(
                    lerp_color(ga.start_color, ga.end_color, 0.5),
                    mb,
                    t,
                )),
                (None, None) => None,
            };
            Some(LinearGradient {
                angle_deg: lerp_f32(ga.angle_deg, gb.angle_deg, t),
                start_color: lerp_color(ga.start_color, gb.start_color, t),
                end_color: lerp_color(ga.end_color, gb.end_color, t),
                mid_color: mid,
                stop_positions: [
                    lerp_f32(ga.stop_positions[0], gb.stop_positions[0], t).clamp(0.0, 1.0),
                    lerp_f32(ga.stop_positions[1], gb.stop_positions[1], t).clamp(0.0, 1.0),
                    lerp_f32(ga.stop_positions[2], gb.stop_positions[2], t).clamp(0.0, 1.0),
                ],
                extra_stops: if t < 0.5 {
                    ga.extra_stops
                } else {
                    gb.extra_stops
                },
                repeating: if t < 0.5 { ga.repeating } else { gb.repeating },
            })
        }
    }
}

pub fn lerp_opt_radial(
    a: Option<RadialGradient>,
    b: Option<RadialGradient>,
    t: f32,
) -> Option<RadialGradient> {
    match (a, b) {
        (None, None) => None,
        (Some(ra), None) => (t < 0.995).then(|| RadialGradient {
            inner_color: lerp_color(ra.inner_color, Color::TRANSPARENT, t),
            outer_color: lerp_color(ra.outer_color, Color::TRANSPARENT, t),
            ..ra
        }),
        (None, Some(rb)) => (t > 0.005).then(|| RadialGradient {
            inner_color: lerp_color(Color::TRANSPARENT, rb.inner_color, t),
            outer_color: lerp_color(Color::TRANSPARENT, rb.outer_color, t),
            ..rb
        }),
        (Some(ra), Some(rb)) => Some(RadialGradient {
            center_x: if t < 0.5 { ra.center_x } else { rb.center_x },
            center_y: if t < 0.5 { ra.center_y } else { rb.center_y },
            is_circle: if t < 0.5 { ra.is_circle } else { rb.is_circle },
            size_scale_x: lerp_f32(ra.size_scale_x, rb.size_scale_x, t).max(0.0),
            size_scale_y: lerp_f32(ra.size_scale_y, rb.size_scale_y, t).max(0.0),
            inner_color: lerp_color(ra.inner_color, rb.inner_color, t),
            outer_color: lerp_color(ra.outer_color, rb.outer_color, t),
            inner_stop: lerp_f32(ra.inner_stop, rb.inner_stop, t).clamp(0.0, 1.0),
            outer_stop: lerp_f32(ra.outer_stop, rb.outer_stop, t).clamp(0.0, 1.0),
            extra_stops: if t < 0.5 {
                ra.extra_stops
            } else {
                rb.extra_stops
            },
            repeating: if t < 0.5 { ra.repeating } else { rb.repeating },
        }),
    }
}

/// Interpolates optional `conic-gradient(...)` specs (`from_angle_deg` lerps; stops snap at midpoint).
pub fn lerp_opt_conic(
    a: Option<ConicGradient>,
    b: Option<ConicGradient>,
    t: f32,
) -> Option<ConicGradient> {
    match (a, b) {
        (Some(ca), Some(cb)) => Some(ConicGradient {
            from_angle_deg: lerp_f32(ca.from_angle_deg, cb.from_angle_deg, t),
            center_x: if t < 0.5 { ca.center_x } else { cb.center_x },
            center_y: if t < 0.5 { ca.center_y } else { cb.center_y },
            stops: if t < 0.5 { ca.stops } else { cb.stops },
            repeating: if t < 0.5 { ca.repeating } else { cb.repeating },
        }),
        _ if t < 0.5 => a,
        _ => b,
    }
}

fn bg_axis_to_px(val: f32, is_px: bool, extent: f32) -> f32 {
    if is_px {
        val.max(0.0)
    } else {
        (val * extent.max(1.0)).max(0.0)
    }
}

pub(super) fn apply_radial_lerp(
    from: &PaintStyle,
    to: &PaintStyle,
    clamped_t: f32,
    box_size: (f32, f32),
    out: &mut PaintStyle,
) {
    out.radial_gradient = lerp_opt_radial(from.radial_gradient, to.radial_gradient, clamped_t);
    out.conic_gradient = lerp_opt_conic(from.conic_gradient, to.conic_gradient, clamped_t);
    out.background_gradient =
        lerp_opt_linear(from.background_gradient, to.background_gradient, clamped_t);
    out.bg_size_scale = if from.bg_size_scale.is_some() || to.bg_size_scale.is_some() {
        let (sa, ma) = from
            .bg_size_scale
            .map_or(((1.0, 1.0), 0_u8), |s| (s, from.bg_size_px_mask));
        let (sb, mb) = to
            .bg_size_scale
            .map_or(((1.0, 1.0), 0_u8), |s| (s, to.bg_size_px_mask));
        if ma == mb {
            out.bg_size_px_mask = ma;
            Some((
                lerp_f32(sa.0, sb.0, clamped_t).max(0.0),
                lerp_f32(sa.1, sb.1, clamped_t).max(0.0),
            ))
        } else {
            out.bg_size_px_mask = 0b11;
            let (w, h) = (box_size.0.max(1.0), box_size.1.max(1.0));
            let ax = bg_axis_to_px(sa.0, (ma & 1) != 0, w);
            let bx = bg_axis_to_px(sb.0, (mb & 1) != 0, w);
            let ay = bg_axis_to_px(sa.1, (ma & 2) != 0, h);
            let by = bg_axis_to_px(sb.1, (mb & 2) != 0, h);
            Some((
                lerp_f32(ax, bx, clamped_t).max(0.0),
                lerp_f32(ay, by, clamped_t).max(0.0),
            ))
        }
    } else {
        None
    };
    out.bg_position = if clamped_t < 0.5 {
        from.bg_position
    } else {
        to.bg_position
    };
}
