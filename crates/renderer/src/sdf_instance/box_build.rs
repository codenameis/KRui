//! `StyledBox`, gradient LUT, and outer/inset `BoxShadow` SDF instance builders.

use super::{
    prepare_box_common, BoxInstanceSpec, ProjectedBoxCommon, SdfQuadInstance,
    SurfaceFrameTransform, KIND_INSET_SHADOW, KIND_OUTER_SHADOW, KIND_STYLED_BOX,
};
use krui_core::{ResolvedConicGradient, ResolvedRadialGradient};
use krui_style::{BoxShadow, GradientStopsRef, LinearGradient};

fn stops_max_span(stops: GradientStopsRef, repeating: bool) -> f32 {
    if !repeating {
        return 1.0;
    }
    stops.with_stops(|s| s.last().map_or(1.0, |st| st.position).clamp(1e-4, 1.0))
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
            g.angle_deg.to_radians(),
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
        g.angle_deg.to_radians(),
        mc,
        [
            p0.clamp(0.0, 1.0),
            p1.clamp(0.0, 1.0),
            p2.clamp(0.0, 1.0),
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
        uv_rect: [cg.center_dx * scale, cg.center_dy * scale, span, 0.0],
        shadow_params: [0.0; 4],
        extra_params: [
            spec.opacity.clamp(0.0, 1.0),
            c.clip_r_phys,
            cg.from_angle_deg.to_radians(),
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
            rg.center_dx * s,
            rg.center_dy * s,
            (rg.radius_x * s).max(1e-3),
            (rg.radius_y * s).max(1e-3),
        ],
        shadow_params: [0.0; 4],
        extra_params: [
            spec.opacity.clamp(0.0, 1.0),
            c.clip_r_phys,
            inner_or_span,
            outer_or_zero,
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
            extra_params: [spec.opacity.clamp(0.0, 1.0), c.clip_r_phys, angle_rad, 0.0],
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
            extra_params: [spec.opacity.clamp(0.0, 1.0), c.clip_r_phys, 0.0, 0.0],
            flags: [kind, 0, 0, 0],
            corner_radii: c.corner_radii,
            clip_radii: c.clip_radii,
        })
    }
}
