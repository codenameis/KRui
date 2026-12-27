//! `StyledBox`, gradient LUT, and outer/inset `BoxShadow` SDF instance builders.

use super::{
    prepare_box_common, BoxInstanceSpec, ProjectedBoxCommon, SdfQuadInstance,
    SurfaceFrameTransform, KIND_INSET_SHADOW, KIND_OUTER_SHADOW, KIND_STYLED_BOX,
};
use crate::radii::{clamp01_finite, finite_or_zero};
use krui_core::{ResolvedConicGradient, ResolvedRadialGradient};
use krui_style::{BoxShadow, GradientStopsRef, LinearGradient};

fn stops_max_span(stops: GradientStopsRef, repeating: bool) -> f32 {
    if !repeating {
        return 1.0;
    }
    stops.with_stops(|s| {
        let pos = s.last().map_or(1.0, |st| st.position);
        if pos.is_finite() {
            pos.clamp(1e-4, 1.0)
        } else {
            1.0
        }
    })
}

pub(crate) fn box_gradient_lut(spec: &BoxInstanceSpec) -> Option<(GradientStopsRef, f32)> {
    if spec.background_gradient.is_none() && spec.radial_gradient.is_none() {
        if let Some(cg) = spec.conic_gradient {
            if !cg.stops.is_empty() {
                return Some((cg.stops, stops_max_span(cg.stops, cg.repeating)));
            }
        }
    }
    if spec.background_gradient.is_none() {
        if let Some(rg) = spec.radial_gradient {
            if !rg.extra_stops.is_empty() {
                return Some((rg.extra_stops, stops_max_span(rg.extra_stops, rg.repeating)));
            }
        }
    }
    if let Some(lg) = spec.background_gradient {
        if !lg.extra_stops.is_empty() {
            return Some((lg.extra_stops, stops_max_span(lg.extra_stops, lg.repeating)));
        }
    }
    None
}

type LinearGradientUniform = (u32, u32, [f32; 4], [f32; 4], f32, [f32; 4], [f32; 4]);

fn encode_linear_gradient(grad: Option<LinearGradient>) -> LinearGradientUniform {
    let Some(g) = grad else {
        return (
            0,
            0,
            [0.0; 4],
            [0.0; 4],
            0.0,
            [0.0; 4],
            [0.0, 0.5, 1.0, 0.0],
        );
    };
    if !g.extra_stops.is_empty() {
        let span = stops_max_span(g.extra_stops, g.repeating);
        return (
            4,
            u32::from(g.repeating),
            g.start_color.to_f32_array(),
            g.end_color.to_f32_array(),
            finite_or_zero(g.angle_deg).to_radians(),
            [0.0; 4],
            [span, 0.0, 0.0, 0.0],
        );
    }
    let (cnt, mc) = match g.mid_color {
        Some(col) => (2_u32, col.to_f32_array()),
        None => (1_u32, [0.0; 4]),
    };
    let [p0, p1, p2] = g.stop_positions;
    (
        cnt,
        0,
        g.start_color.to_f32_array(),
        g.end_color.to_f32_array(),
        finite_or_zero(g.angle_deg).to_radians(),
        mc,
        [
            clamp01_finite(p0),
            clamp01_finite(p1),
            clamp01_finite(p2),
            0.0,
        ],
    )
}

fn build_conic_box(
    spec: &BoxInstanceSpec,
    cg: ResolvedConicGradient,
    c: &ProjectedBoxCommon,
    scale: f32,
) -> SdfQuadInstance {
    let span = stops_max_span(cg.stops, cg.repeating);
    SdfQuadInstance {
        screen_bounds: c.bounds,
        center_and_vp: c.center_and_vp,
        inv_linear: c.inv_linear,
        box_geom: c.box_geom,
        clip_geom: c.clip_geom,
        color_a: spec.background_color.to_f32_array(),
        color_b: spec.border_color.to_f32_array(),
        grad_start: [0.0; 4],
        grad_end: [0.0; 4],
        uv_rect: [
            finite_or_zero(cg.center_dx) * scale,
            finite_or_zero(cg.center_dy) * scale,
            span,
            0.0,
        ],
        shadow_params: [0.0; 4],
        extra_params: [
            clamp01_finite(spec.opacity),
            c.clip_r_phys,
            finite_or_zero(cg.from_angle_deg).to_radians(),
            0.0,
        ],
        flags: [KIND_STYLED_BOX, 0, 6, u32::from(cg.repeating)],
        corner_radii: c.corner_radii,
        clip_radii: c.clip_radii,
    }
}

fn build_radial_box(
    spec: &BoxInstanceSpec,
    rg: ResolvedRadialGradient,
    c: &ProjectedBoxCommon,
    s: f32,
) -> SdfQuadInstance {
    let (mode, rep_flag, inner_or_span, outer_or_zero) = if !rg.extra_stops.is_empty() {
        (
            5,
            u32::from(rg.repeating),
            stops_max_span(rg.extra_stops, rg.repeating),
            0.0,
        )
    } else {
        (3, 0, rg.inner_stop, rg.outer_stop)
    };
    SdfQuadInstance {
        screen_bounds: c.bounds,
        center_and_vp: c.center_and_vp,
        inv_linear: c.inv_linear,
        box_geom: c.box_geom,
        clip_geom: c.clip_geom,
        color_a: spec.background_color.to_f32_array(),
        color_b: spec.border_color.to_f32_array(),
        grad_start: rg.inner_color.to_f32_array(),
        grad_end: rg.outer_color.to_f32_array(),
        uv_rect: [
            finite_or_zero(rg.center_dx) * s,
            finite_or_zero(rg.center_dy) * s,
            if rg.radius_x.is_finite() {
                (rg.radius_x * s).max(1e-3)
            } else {
                1e-3
            },
            if rg.radius_y.is_finite() {
                (rg.radius_y * s).max(1e-3)
            } else {
                1e-3
            },
        ],
        shadow_params: [0.0; 4],
        extra_params: [
            clamp01_finite(spec.opacity),
            c.clip_r_phys,
            clamp01_finite(inner_or_span),
            clamp01_finite(outer_or_zero),
        ],
        flags: [KIND_STYLED_BOX, 0, mode, rep_flag],
        corner_radii: c.corner_radii,
        clip_radii: c.clip_radii,
    }
}

impl SdfQuadInstance {
    pub(crate) fn styled_box(spec: &BoxInstanceSpec, sf: SurfaceFrameTransform) -> Option<Self> {
        let has_fill = spec.background_color.a > 0
            || spec.background_gradient.is_some()
            || spec.radial_gradient.is_some()
            || spec.conic_gradient.is_some();
        let has_border = spec.border_width > 0.0 && spec.border_color.a > 0;
        if !has_fill && !has_border {
            return None;
        }
        let c = prepare_box_common(spec, sf, (0.0, 0.0), (2.0, 2.0))?;
        if spec.background_gradient.is_none() && spec.radial_gradient.is_none() {
            if let Some(cg) = spec.conic_gradient {
                return Some(build_conic_box(spec, cg, &c, sf.surface_scale));
            }
        }
        if spec.background_gradient.is_none() {
            if let Some(rg) = spec.radial_gradient {
                return Some(build_radial_box(spec, rg, &c, sf.surface_scale));
            }
        }
        let (has_grad, rep_flag, grad_s, grad_e, angle_rad, mid_col, stop_uv) =
            encode_linear_gradient(spec.background_gradient);
        Some(Self {
            screen_bounds: c.bounds,
            center_and_vp: c.center_and_vp,
            inv_linear: c.inv_linear,
            box_geom: c.box_geom,
            clip_geom: c.clip_geom,
            color_a: spec.background_color.to_f32_array(),
            color_b: spec.border_color.to_f32_array(),
            grad_start: grad_s,
            grad_end: grad_e,
            uv_rect: stop_uv,
            shadow_params: mid_col,
            extra_params: [clamp01_finite(spec.opacity), c.clip_r_phys, angle_rad, 0.0],
            flags: [KIND_STYLED_BOX, 0, has_grad, rep_flag],
            corner_radii: c.corner_radii,
            clip_radii: c.clip_radii,
        })
    }

    pub(crate) fn box_shadow(
        spec: &BoxInstanceSpec,
        shadow: BoxShadow,
        sf: SurfaceFrameTransform,
    ) -> Option<Self> {
        if shadow.color.a == 0 {
            return None;
        }
        let s = sf.surface_scale;
        if !(s.is_finite()
            && s > 0.0
            && shadow.offset_x.is_finite()
            && shadow.offset_y.is_finite()
            && shadow.blur_radius.is_finite()
            && shadow.spread_radius.is_finite())
        {
            return None;
        }
        let (ox, oy) = (shadow.offset_x * s, shadow.offset_y * s);
        let blur = (shadow.blur_radius * s).max(0.0);
        let spread = shadow.spread_radius * s;
        let (kind, offset, pad) = if shadow.inset {
            (KIND_INSET_SHADOW, (0.0, 0.0), (1.5, 1.5))
        } else {
            let p = spread.max(0.0) + blur * 2.2 + 2.5;
            (KIND_OUTER_SHADOW, (ox, oy), (p, p))
        };
        let c = prepare_box_common(spec, sf, offset, pad)?;
        Some(Self {
            screen_bounds: c.bounds,
            center_and_vp: c.center_and_vp,
            inv_linear: c.inv_linear,
            box_geom: c.box_geom,
            clip_geom: c.clip_geom,
            color_a: shadow.color.to_f32_array(),
            color_b: [0.0; 4],
            grad_start: [0.0; 4],
            grad_end: [0.0; 4],
            uv_rect: [0.0; 4],
            shadow_params: [ox, oy, blur, spread],
            extra_params: [clamp01_finite(spec.opacity), c.clip_r_phys, 0.0, 0.0],
            flags: [kind, 0, 0, 0],
            corner_radii: c.corner_radii,
            clip_radii: c.clip_radii,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_layout::LayoutRect;
    use krui_style::{Affine2, Color};

    #[test]
    fn nan_opacity_and_gradient_params_produce_finite_sdf_instances() {
        let spec = BoxInstanceSpec {
            rect: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 50.0,
            },
            clip: None,
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            transform: Affine2::IDENTITY,
            opacity: f32::NAN,
            background_color: Color::WHITE,
            background_gradient: Some(LinearGradient {
                angle_deg: f32::NAN,
                start_color: Color::WHITE,
                mid_color: None,
                end_color: Color::BLACK,
                stop_positions: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
                repeating: false,
                extra_stops: krui_style::GradientStopsRef::Empty,
            }),
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            border_radius: 0.0,
            corner_radii: [0.0; 4],
        };
        let sf = SurfaceFrameTransform {
            surface_scale: 1.0,
            glyph_raster_scale: 1.0,
            phys_w: 200.0,
            phys_h: 200.0,
        };
        assert!(SdfQuadInstance::styled_box(&spec, sf).is_none());
        let mut finite_opacity_spec = spec;
        finite_opacity_spec.opacity = 1.0;
        let inst = SdfQuadInstance::styled_box(&finite_opacity_spec, sf).expect("styled box");
        assert!(inst.uv_rect.iter().all(|v| v.is_finite()));
        assert!(inst.extra_params.iter().all(|v| v.is_finite()));
        assert_eq!(inst.extra_params[0], 1.0);
        assert_eq!(inst.extra_params[2], 0.0);
    }
}
