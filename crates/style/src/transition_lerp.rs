//! Non-layout [`PaintStyle`] diffing and channel-wise compositor transition interpolation.

mod gradient;
mod radii;
use self::gradient::apply_radial_lerp;
pub use self::gradient::{lerp_opt_conic, lerp_opt_linear, lerp_opt_radial};
use self::radii::lerp_corner_radii_with_size;

use crate::affine::Transform2D;
use crate::color::Color;
use crate::paint_style::PaintStyle;
use crate::shadow_stack::ShadowStack;
use crate::standalone_transform::StandaloneTransform;
use crate::transform3d::lerp_transform_list;
use crate::transition::{TransitionClause, TransitionMask, TransitionSpec};

use crate::easing::lerp_f32;

/// Linearly interpolates RGBA color channels using premultiplied alpha and
/// preserving visible RGB endpoints across transparent transitions.
#[inline]
pub fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let clamp_u8 = |x: f32| x.round().clamp(0.0, 255.0) as u8;
    if a.a == 0 && b.a == 0 {
        return Color::TRANSPARENT;
    }
    if a.a == 0 {
        return Color::rgba(b.r, b.g, b.b, clamp_u8((b.a as f32) * t));
    }
    if b.a == 0 {
        return Color::rgba(a.r, a.g, a.b, clamp_u8((a.a as f32) * (1.0 - t)));
    }
    let alpha_a = a.a as f32 / 255.0;
    let alpha_b = b.a as f32 / 255.0;
    let out_alpha = lerp_f32(alpha_a, alpha_b, t).clamp(0.0, 1.0);
    if out_alpha <= 1e-6 {
        return Color::TRANSPARENT;
    }
    Color::rgba(
        clamp_u8(lerp_f32(a.r as f32 * alpha_a, b.r as f32 * alpha_b, t) / out_alpha),
        clamp_u8(lerp_f32(a.g as f32 * alpha_a, b.g as f32 * alpha_b, t) / out_alpha),
        clamp_u8(lerp_f32(a.b as f32 * alpha_a, b.b as f32 * alpha_b, t) / out_alpha),
        clamp_u8(out_alpha * 255.0),
    )
}

/// Linearly interpolates a 2D transform (`translate`, `scale`, `rotate_deg`, `skew`).
#[inline]
pub fn lerp_transform(a: Transform2D, b: Transform2D, t: f32) -> Transform2D {
    let matrix_override = match (a.matrix_override, b.matrix_override) {
        (Some(ma), Some(mb)) => Some([
            lerp_f32(ma[0], mb[0], t),
            lerp_f32(ma[1], mb[1], t),
            lerp_f32(ma[2], mb[2], t),
            lerp_f32(ma[3], mb[3], t),
            lerp_f32(ma[4], mb[4], t),
            lerp_f32(ma[5], mb[5], t),
        ]),
        (Some(ma), None) if t < 0.5 => Some(ma),
        (None, Some(mb)) if t >= 0.5 => Some(mb),
        _ => None,
    };
    Transform2D {
        translate_x: lerp_f32(a.translate_x, b.translate_x, t),
        translate_y: lerp_f32(a.translate_y, b.translate_y, t),
        translate_z: lerp_f32(a.translate_z, b.translate_z, t),
        scale_x: lerp_f32(a.scale_x, b.scale_x, t),
        scale_y: lerp_f32(a.scale_y, b.scale_y, t),
        rotate_deg: lerp_f32(a.rotate_deg, b.rotate_deg, t),
        skew_x_deg: lerp_f32(a.skew_x_deg, b.skew_x_deg, t),
        skew_y_deg: lerp_f32(a.skew_y_deg, b.skew_y_deg, t),
        matrix_override,
    }
}

pub use crate::shadow_stack::lerp_opt_shadow;

/// Returns `true` if `from` and `to` differ on any property included in `mask`.
pub fn paint_differs_on_mask(from: &PaintStyle, to: &PaintStyle, mask: TransitionMask) -> bool {
    (mask.contains(TransitionMask::TRANSFORM)
        && (from.transform != to.transform
            || from.transform_list != to.transform_list
            || from.standalone_transform != to.standalone_transform))
        || (mask.contains(TransitionMask::OPACITY) && (from.opacity - to.opacity).abs() > 1e-4)
        || (mask.contains(TransitionMask::BG_COLOR) && from.background_color != to.background_color)
        || (mask.contains(TransitionMask::TEXT_COLOR) && from.text_color != to.text_color)
        || (mask.contains(TransitionMask::BORDER_COLOR)
            && (from.border_color != to.border_color
                || from.border_side_colors != to.border_side_colors))
        || (mask.contains(TransitionMask::BOX_SHADOW)
            && (from.box_shadow != to.box_shadow
                || from.secondary_shadow != to.secondary_shadow
                || from.shadow_stack != to.shadow_stack))
        || (mask.contains(TransitionMask::BACKDROP_FILTER)
            && (from.backdrop_blur_px - to.backdrop_blur_px).abs() > 1e-3)
        || (mask.contains(TransitionMask::BORDER_RADIUS)
            && ((from.border_radius - to.border_radius).abs() > 1e-3
                || from.effective_corner_radii() != to.effective_corner_radii()
                || from.corner_radii_pct_mask != to.corner_radii_pct_mask))
        || (mask.contains(TransitionMask::BORDER_WIDTH)
            && ((from.border_width - to.border_width).abs() > 1e-3
                || from.border_bottom_override != to.border_bottom_override))
        || (mask.contains(TransitionMask::OUTLINE)
            && (from.outline_color != to.outline_color
                || (from.outline_width - to.outline_width).abs() > 1e-3
                || (from.outline_offset - to.outline_offset).abs() > 1e-3))
        || (mask.contains(TransitionMask::RADIAL_GRADIENT)
            && (from.radial_gradient != to.radial_gradient
                || from.conic_gradient != to.conic_gradient
                || from.background_gradient != to.background_gradient
                || from.bg_size_scale != to.bg_size_scale
                || from.bg_size_px_mask != to.bg_size_px_mask
                || from.bg_position != to.bg_position))
        || (mask.contains(TransitionMask::FILTER) && from.filter != to.filter)
}

/// Samples a bit-masked linear interpolation between `from` and `to` directly into `out`.
pub fn apply_masked_lerp(
    from: &PaintStyle,
    to: &PaintStyle,
    mask: TransitionMask,
    eased_t: f32,
    out: &mut PaintStyle,
) {
    apply_masked_lerp_with_size(from, to, mask, eased_t, (100.0, 100.0), out);
}

/// Samples a bit-masked linear interpolation using real element `(box_w, box_h)` for percentage transforms.
pub fn apply_masked_lerp_with_size(
    from: &PaintStyle,
    to: &PaintStyle,
    mask: TransitionMask,
    eased_t: f32,
    (box_w, box_h): (f32, f32),
    out: &mut PaintStyle,
) {
    let eased_t = if eased_t.is_finite() { eased_t } else { 0.0 };
    let clamped_t = eased_t.clamp(0.0, 1.0);
    if mask.contains(TransitionMask::TRANSFORM) {
        out.transform = lerp_transform(from.transform, to.transform, eased_t);
        out.transform_list = lerp_transform_list(
            from.transform_list,
            to.transform_list,
            box_w,
            box_h,
            eased_t,
        );
        out.standalone_transform =
            StandaloneTransform::lerp(from.standalone_transform, to.standalone_transform, eased_t);
    }
    if mask.contains(TransitionMask::OPACITY) {
        out.opacity = lerp_f32(from.opacity, to.opacity, clamped_t).clamp(0.0, 1.0);
    }
    if mask.contains(TransitionMask::BG_COLOR) {
        out.background_color = lerp_color(from.background_color, to.background_color, clamped_t);
    }
    if mask.contains(TransitionMask::TEXT_COLOR) {
        out.text_color = lerp_color(from.text_color, to.text_color, clamped_t);
    }
    if mask.contains(TransitionMask::BORDER_COLOR) {
        out.border_color = lerp_color(from.border_color, to.border_color, clamped_t);
        if from.border_side_colors.is_some() || to.border_side_colors.is_some() {
            let fa = from.border_side_colors.unwrap_or([from.border_color; 4]);
            let ta = to.border_side_colors.unwrap_or([to.border_color; 4]);
            out.border_side_colors = Some([
                lerp_color(fa[0], ta[0], clamped_t),
                lerp_color(fa[1], ta[1], clamped_t),
                lerp_color(fa[2], ta[2], clamped_t),
                lerp_color(fa[3], ta[3], clamped_t),
            ]);
        }
    }
    apply_border_and_effects_lerp(from, to, mask, clamped_t, (box_w, box_h), out);
}

fn apply_border_and_effects_lerp(
    from: &PaintStyle,
    to: &PaintStyle,
    mask: TransitionMask,
    clamped_t: f32,
    box_size: (f32, f32),
    out: &mut PaintStyle,
) {
    if mask.contains(TransitionMask::BOX_SHADOW) {
        out.box_shadow = lerp_opt_shadow(from.box_shadow, to.box_shadow, clamped_t);
        out.secondary_shadow =
            lerp_opt_shadow(from.secondary_shadow, to.secondary_shadow, clamped_t);
        out.shadow_stack = ShadowStack::lerp(from.shadow_stack, to.shadow_stack, clamped_t);
    }
    if mask.contains(TransitionMask::BACKDROP_FILTER) {
        out.backdrop_blur_px =
            lerp_f32(from.backdrop_blur_px, to.backdrop_blur_px, clamped_t).max(0.0);
    }
    if mask.contains(TransitionMask::BORDER_RADIUS) {
        let (cr, pct_mask) = lerp_corner_radii_with_size(from, to, clamped_t, box_size);
        out.corner_radii = cr;
        out.corner_radii_pct_mask = pct_mask;
        out.border_radius = cr.max_radius();
    }
    if mask.contains(TransitionMask::BORDER_WIDTH) {
        let bw = lerp_f32(from.border_width, to.border_width, clamped_t).max(0.0);
        out.border_width = bw;
        out.raw_border_width = bw;
        out.border_bottom_override = match (from.border_bottom_override, to.border_bottom_override)
        {
            (Some(a), Some(b)) => Some(lerp_f32(a, b, clamped_t).max(0.0)),
            (Some(a), None) => Some(lerp_f32(a, to.border_width, clamped_t).max(0.0)),
            (None, Some(b)) => Some(lerp_f32(from.border_width, b, clamped_t).max(0.0)),
            (None, None) => None,
        };
        if bw > 0.0 || out.border_bottom_override.is_some_and(|b| b > 0.0) {
            out.border_style_mask = from.border_style_mask | to.border_style_mask;
        }
    }
    if mask.contains(TransitionMask::OUTLINE) {
        out.outline_color = lerp_color(from.outline_color, to.outline_color, clamped_t);
        out.outline_width = lerp_f32(from.outline_width, to.outline_width, clamped_t).max(0.0);
        out.outline_offset = lerp_f32(from.outline_offset, to.outline_offset, clamped_t);
    }
    if mask.contains(TransitionMask::RADIAL_GRADIENT) {
        apply_radial_lerp(from, to, clamped_t, box_size, out);
    }
    if mask.contains(TransitionMask::FILTER) {
        out.filter = from.filter.lerp(to.filter, clamped_t);
    }
}

/// Samples a multi-clause [`TransitionSpec`] at `elapsed_ms`, applying each clause's own delay and curve.
pub fn sample_paint_clauses(
    from: &PaintStyle,
    to: &PaintStyle,
    spec: TransitionSpec,
    elapsed_ms: f32,
) -> PaintStyle {
    sample_paint_clauses_with_size(from, to, spec, elapsed_ms, (0.0, 0.0))
}

/// Samples a multi-clause [`TransitionSpec`] at `elapsed_ms` using real element `(box_w, box_h)`.
pub fn sample_paint_clauses_with_size(
    from: &PaintStyle,
    to: &PaintStyle,
    spec: TransitionSpec,
    elapsed_ms: f32,
    box_size: (f32, f32),
) -> PaintStyle {
    let mut out = *to;
    for cl in spec.collect_clauses() {
        sample_one_clause(from, to, cl, elapsed_ms, box_size, &mut out);
    }
    out
}

fn sample_one_clause(
    from: &PaintStyle,
    to: &PaintStyle,
    cl: TransitionClause,
    elapsed_ms: f32,
    box_size: (f32, f32),
    out: &mut PaintStyle,
) {
    let delay = cl.delay_ms as f32;
    let dur = cl.effective_duration_ms();
    if dur <= 0.0 {
        apply_masked_lerp_with_size(from, to, cl.mask, 1.0, box_size, out);
        return;
    }
    if elapsed_ms <= delay {
        apply_masked_lerp_with_size(from, to, cl.mask, 0.0, box_size, out);
        return;
    }
    let raw_t = ((elapsed_ms - delay) / dur).clamp(0.0, 1.0);
    let eased = if raw_t >= 1.0 {
        1.0
    } else {
        cl.curve.sample(raw_t)
    };
    apply_masked_lerp_with_size(from, to, cl.mask, eased, box_size, out);
}

/// Produces an interpolated `PaintStyle` between `from` and `to` for masked properties.
pub fn interpolate_paint(
    from: &PaintStyle,
    to: &PaintStyle,
    mask: TransitionMask,
    eased_t: f32,
) -> PaintStyle {
    interpolate_paint_with_size(from, to, mask, eased_t, (0.0, 0.0))
}

/// Produces an interpolated `PaintStyle` using real element `(box_w, box_h)`.
pub fn interpolate_paint_with_size(
    from: &PaintStyle,
    to: &PaintStyle,
    mask: TransitionMask,
    eased_t: f32,
    box_size: (f32, f32),
) -> PaintStyle {
    let mut out = *to;
    apply_masked_lerp_with_size(from, to, mask, eased_t, box_size, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lerp_color_transparent_preserves_visible_rgb_midpoint() {
        let m3_hover = Color::rgb(232, 222, 248);
        let mid_in = lerp_color(Color::TRANSPARENT, m3_hover, 0.5);
        assert_eq!((mid_in.r, mid_in.g, mid_in.b), (232, 222, 248));
        assert!((mid_in.a as i32 - 128).abs() <= 1);

        let mid_out = lerp_color(m3_hover, Color::TRANSPARENT, 0.5);
        assert_eq!((mid_out.r, mid_out.g, mid_out.b), (232, 222, 248));
        assert!((mid_out.a as i32 - 128).abs() <= 1);
    }

    #[test]
    fn interpolate_paint_clamps_color_overshoot_while_keeping_transform_overshoot() {
        let from = PaintStyle {
            background_color: Color::rgb(100, 100, 100),
            ..Default::default()
        };
        let to = PaintStyle {
            background_color: Color::rgb(200, 200, 200),
            transform: Transform2D {
                translate_x: 100.0,
                ..Transform2D::default()
            },
            ..Default::default()
        };
        let out = interpolate_paint(
            &from,
            &to,
            TransitionMask(TransitionMask::TRANSFORM | TransitionMask::BG_COLOR),
            1.15,
        );
        assert_eq!(out.background_color, Color::rgb(200, 200, 200));
        assert!((out.transform.translate_x - 115.0).abs() < 1e-3);
    }

    #[test]
    fn border_bottom_override_and_mixed_bg_size_scale_transition_cleanly() {
        let mut from = PaintStyle::default();
        let _ = from.set_border_style_mask(0x04);
        from.border_bottom_override = Some(2.0);
        let to = PaintStyle {
            border_bottom_override: None,
            ..Default::default()
        };
        let bw_mask = TransitionMask(TransitionMask::BORDER_WIDTH);
        assert!(paint_differs_on_mask(&from, &to, bw_mask));
        let mid_b = interpolate_paint(&from, &to, bw_mask, 0.01);
        assert!(mid_b.border_bottom_override.is_some_and(|b| b > 1.9));
        assert_eq!(mid_b.border_style_mask, 0x04);

        let from_bg = PaintStyle {
            bg_size_scale: Some((200.0, 100.0)),
            bg_size_px_mask: 0b11,
            ..Default::default()
        };
        let to_bg = PaintStyle::default();
        let rg_mask = TransitionMask(TransitionMask::RADIAL_GRADIENT);
        assert!(paint_differs_on_mask(&from_bg, &to_bg, rg_mask));
        let mid_bg = interpolate_paint_with_size(&from_bg, &to_bg, rg_mask, 0.5, (400.0, 200.0));
        assert_eq!(mid_bg.bg_size_px_mask, 0b11);
        assert_eq!(mid_bg.bg_size_scale, Some((300.0, 150.0)));
    }
}
