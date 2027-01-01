//! Auxiliary `SdfQuadInstance` builders (`glyph`, `backdrop_blur_box`, `image_quad`, `composite_layer`).

use crate::dual_atlas::GlyphSlot;
use crate::sdf_instance::{
    BoxInstanceSpec, KIND_COLOR_GLYPH, KIND_IMAGE_TEX, KIND_MASK_GLYPH, KIND_SAMPLE_AUX_TEX,
    ScreenBoundsProjection, SdfQuadInstance, SurfaceFrameTransform, encode_clip_geom,
    prepare_box_common, project_screen_bounds,
};
use krui_scene::PositionedGlyph;
use krui_style::LayoutRect;
use krui_style::{Affine2, Color};

pub(crate) struct GlyphQuadSpec<'a> {
    pub(crate) g: &'a PositionedGlyph,
    pub(crate) slot: GlyphSlot,
    pub(crate) origin: (f32, f32),
    pub(crate) clip: Option<LayoutRect>,
    pub(crate) clip_radius: f32,
    pub(crate) clip_radii_raw: [f32; 4],
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
    pub(crate) default_color: Color,
    pub(crate) skip_glyph_gamma: bool,
}

pub(crate) struct ImageQuadSpec {
    pub(crate) rect: LayoutRect,
    pub(crate) uv_rect: [f32; 4],
    pub(crate) clip: Option<LayoutRect>,
    pub(crate) clip_radius: f32,
    pub(crate) clip_radii: [f32; 4],
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
    pub(crate) border_radius: f32,
    pub(crate) is_premultiplied: bool,
}

pub(crate) struct CompositeLayerSpec {
    pub(crate) clip: Option<LayoutRect>,
    pub(crate) clip_radius: f32,
    pub(crate) clip_radii_raw: [f32; 4],
    pub(crate) local_clip: Option<(LayoutRect, [f32; 4], Affine2)>,
    pub(crate) drawn_bounds: Option<[f32; 4]>,
    pub(crate) opacity: f32,
    pub(crate) filter: krui_style::CssFilterEffect,
}

impl SdfQuadInstance {
    pub(crate) fn glyph(spec: GlyphQuadSpec<'_>, sf: SurfaceFrameTransform) -> Option<Self> {
        let GlyphQuadSpec {
            g,
            slot,
            origin,
            clip,
            clip_radius,
            clip_radii_raw,
            transform,
            opacity,
            default_color,
            skip_glyph_gamma,
        } = spec;
        let fg = g.glyph_color.unwrap_or(default_color);
        if g.width == 0
            || g.height == 0
            || !opacity.is_finite()
            || opacity <= 0.0
            || (!slot.is_color && fg.a == 0)
        {
            return None;
        }
        let (clip_geom, clip_radii, clip_r_phys) =
            encode_clip_geom(clip, clip_radius, clip_radii_raw, sf.surface_scale)?;
        let inv = transform.inverse()?;
        let (hw, hh, center_phys) = compute_glyph_center(g, origin, transform, sf);
        let bounds = project_screen_bounds(ScreenBoundsProjection {
            center_screen: center_phys,
            transform,
            local_offset: (0.0, 0.0),
            local_half_ext: (hw + 1.0, hh + 1.0),
            phys_w: sf.phys_w,
            phys_h: sf.phys_h,
        })?;
        let kind = if slot.is_color {
            KIND_COLOR_GLYPH
        } else {
            KIND_MASK_GLYPH
        };
        Some(Self {
            screen_bounds: bounds,
            center_and_vp: [
                center_phys.0,
                center_phys.1,
                1.0 / sf.phys_w,
                1.0 / sf.phys_h,
            ],
            inv_linear: [inv.a, inv.b, inv.c, inv.d],
            box_geom: [hw, hh, 0.0, 0.0],
            clip_geom,
            color_a: fg.to_f32_array(),
            color_b: [0.0; 4],
            grad_start: [0.0; 4],
            grad_end: [0.0; 4],
            uv_rect: slot.uv,
            shadow_params: [0.0; 4],
            extra_params: [opacity.clamp(0.0, 1.0), clip_r_phys, 0.0, 0.0],
            flags: [kind, slot.layer, 0, u32::from(skip_glyph_gamma)],
            corner_radii: [0.0; 4],
            clip_radii,
        })
    }

    pub(crate) fn backdrop_blur_box(
        spec: &BoxInstanceSpec,
        sf: SurfaceFrameTransform,
    ) -> Option<Self> {
        if !spec.opacity.is_finite() || spec.opacity <= 0.0 {
            return None;
        }
        let c = prepare_box_common(spec, sf, (0.0, 0.0), (2.0, 2.0))?;
        Some(Self {
            screen_bounds: c.bounds,
            center_and_vp: c.center_and_vp,
            inv_linear: c.inv_linear,
            box_geom: [c.box_geom[0], c.box_geom[1], c.box_geom[2], 0.0],
            clip_geom: c.clip_geom,
            color_a: [1.0; 4],
            color_b: [0.0; 4],
            grad_start: [0.0; 4],
            grad_end: [0.0; 4],
            uv_rect: [0.0; 4],
            shadow_params: [0.0; 4],
            extra_params: [spec.opacity.clamp(0.0, 1.0), c.clip_r_phys, 0.0, 1.0],
            flags: [KIND_SAMPLE_AUX_TEX, 0, 0, 0],
            corner_radii: c.corner_radii,
            clip_radii: c.clip_radii,
        })
    }

    pub(crate) fn image_quad(spec: ImageQuadSpec, sf: SurfaceFrameTransform) -> Option<Self> {
        let ImageQuadSpec {
            rect,
            uv_rect,
            clip,
            clip_radius,
            clip_radii,
            transform,
            opacity,
            border_radius,
            is_premultiplied,
        } = spec;
        if !opacity.is_finite() || opacity <= 0.0 || !uv_rect.iter().all(|v| v.is_finite()) {
            return None;
        }
        let snapped_rect = snap_identity_image_rect(rect, transform, sf.surface_scale);
        let spec = BoxInstanceSpec {
            rect: snapped_rect,
            clip,
            clip_radius,
            clip_radii,
            transform,
            opacity,
            background_color: Color::TRANSPARENT,
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            border_radius,
            corner_radii: [border_radius; 4],
        };
        let c = prepare_box_common(&spec, sf, (0.0, 0.0), (1.0, 1.0))?;
        Some(Self {
            screen_bounds: c.bounds,
            center_and_vp: c.center_and_vp,
            inv_linear: c.inv_linear,
            box_geom: [c.box_geom[0], c.box_geom[1], c.box_geom[2], 0.0],
            clip_geom: c.clip_geom,
            color_a: [1.0; 4],
            color_b: [0.0; 4],
            grad_start: [0.0; 4],
            grad_end: [0.0; 4],
            uv_rect,
            shadow_params: [0.0; 4],
            extra_params: [opacity.clamp(0.0, 1.0), c.clip_r_phys, 0.0, 0.0],
            flags: [KIND_IMAGE_TEX, u32::from(is_premultiplied), 0, 0],
            corner_radii: c.corner_radii,
            clip_radii: c.clip_radii,
        })
    }

    pub(crate) fn composite_layer(
        spec: CompositeLayerSpec,
        sf: SurfaceFrameTransform,
    ) -> Option<Self> {
        let CompositeLayerSpec {
            clip,
            clip_radius,
            clip_radii_raw,
            local_clip,
            drawn_bounds,
            opacity,
            filter,
        } = spec;
        let drawn = drawn_bounds?;
        if !opacity.is_finite() || opacity <= 0.0 || !drawn.iter().all(|v| v.is_finite()) {
            return None;
        }
        let (clip_geom, clip_radii, clip_r_phys) =
            encode_clip_geom(clip, clip_radius, clip_radii_raw, sf.surface_scale)?;
        let cx = |v: f32| v.clamp(0.0, sf.phys_w);
        let cy = |v: f32| v.clamp(0.0, sf.phys_h);
        let mut bounds = ScreenRectMut {
            x0: cx(drawn[0].floor()),
            y0: cy(drawn[1].floor()),
            x1: cx(drawn[2].ceil()),
            y1: cy(drawn[3].ceil()),
        };
        if let Some(c) = clip {
            let s = sf.surface_scale;
            bounds.x0 = bounds.x0.max(cx((c.x * s).floor()));
            bounds.y0 = bounds.y0.max(cy((c.y * s).floor()));
            bounds.x1 = bounds.x1.min(cx(((c.x + c.width) * s).ceil()));
            bounds.y1 = bounds.y1.min(cy(((c.y + c.height) * s).ceil()));
        }
        let local_spec = local_clip.map(|(rect, corner_radii, transform)| LocalLayerClipSpec {
            rect,
            corner_radii,
            transform,
        });
        let (center_and_vp, inv_linear, box_geom, corner_radii, local_mask_flag) =
            resolve_layer_local_clip_geom(
                OuterClipSpec {
                    clip,
                    clip_radius,
                    clip_radii: clip_radii_raw,
                },
                local_spec,
                opacity,
                sf,
                &mut bounds,
            )?;
        if bounds.x1 <= bounds.x0 || bounds.y1 <= bounds.y0 {
            return None;
        }
        let has_mat = filter.has_color_matrix();
        let (color_a, color_b, grad_start, grad_end) = filter_matrix_rows(filter, has_mat);
        Some(Self {
            screen_bounds: [bounds.x0, bounds.y0, bounds.x1, bounds.y1],
            center_and_vp,
            inv_linear,
            box_geom,
            clip_geom,
            color_a,
            color_b,
            grad_start,
            grad_end,
            uv_rect: [0.0; 4],
            shadow_params: [0.0; 4],
            extra_params: [opacity.clamp(0.0, 1.0), clip_r_phys, 0.0, local_mask_flag],
            flags: [KIND_SAMPLE_AUX_TEX, u32::from(has_mat), 0, 0],
            corner_radii,
            clip_radii,
        })
    }
}

fn filter_matrix_rows(
    filter: krui_style::CssFilterEffect,
    has_mat: bool,
) -> ([f32; 4], [f32; 4], [f32; 4], [f32; 4]) {
    let m = filter.to_color_matrix_4x5();
    if has_mat && m.iter().flatten().all(|v| v.is_finite()) {
        (
            [m[0][0], m[0][1], m[0][2], m[0][4]],
            [m[1][0], m[1][1], m[1][2], m[1][4]],
            [m[2][0], m[2][1], m[2][2], m[2][4]],
            [m[3][3], 0.0, 0.0, 0.0],
        )
    } else {
        let a = if m[3][3].is_finite() { m[3][3] } else { 1.0 };
        ([1.0; 4], [0.0; 4], [0.0; 4], [a, 0.0, 0.0, 0.0])
    }
}

type LayerLocalClipResult = ([f32; 4], [f32; 4], [f32; 4], [f32; 4], f32);

#[derive(Clone, Copy)]
struct OuterClipSpec {
    clip: Option<LayoutRect>,
    clip_radius: f32,
    clip_radii: [f32; 4],
}

#[derive(Clone, Copy)]
struct LocalLayerClipSpec {
    rect: LayoutRect,
    corner_radii: [f32; 4],
    transform: Affine2,
}

#[derive(Clone, Copy)]
struct ScreenRectMut {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

fn resolve_layer_local_clip_geom(
    outer: OuterClipSpec,
    local_clip: Option<LocalLayerClipSpec>,
    opacity: f32,
    sf: SurfaceFrameTransform,
    bounds: &mut ScreenRectMut,
) -> Option<LayerLocalClipResult> {
    let Some(local) = local_clip else {
        return Some((
            [
                0.5 * sf.phys_w,
                0.5 * sf.phys_h,
                1.0 / sf.phys_w,
                1.0 / sf.phys_h,
            ],
            [1.0, 0.0, 0.0, 1.0],
            [0.5 * sf.phys_w, 0.5 * sf.phys_h, 0.0, 0.0],
            [0.0; 4],
            0.0,
        ));
    };
    let c = prepare_local_layer_clip(outer, local, opacity, sf)?;
    bounds.x0 = bounds.x0.max(c.bounds[0]);
    bounds.y0 = bounds.y0.max(c.bounds[1]);
    bounds.x1 = bounds.x1.min(c.bounds[2]);
    bounds.y1 = bounds.y1.min(c.bounds[3]);
    Some((
        c.center_and_vp,
        c.inv_linear,
        [c.box_geom[0], c.box_geom[1], c.box_geom[2], 0.0],
        c.corner_radii,
        1.0,
    ))
}

fn prepare_local_layer_clip(
    outer: OuterClipSpec,
    local: LocalLayerClipSpec,
    opacity: f32,
    sf: SurfaceFrameTransform,
) -> Option<crate::sdf_instance::ProjectedBoxCommon> {
    let spec = BoxInstanceSpec {
        rect: local.rect,
        clip: outer.clip,
        clip_radius: outer.clip_radius,
        clip_radii: outer.clip_radii,
        transform: local.transform,
        opacity,
        background_color: Color::TRANSPARENT,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 0.0,
        corner_radii: local.corner_radii,
    };
    prepare_box_common(&spec, sf, (0.0, 0.0), (1.0, 1.0))
}

fn compute_glyph_center(
    g: &PositionedGlyph,
    origin: (f32, f32),
    transform: Affine2,
    sf: SurfaceFrameTransform,
) -> (f32, f32, (f32, f32)) {
    let s = sf.surface_scale;
    let gw_logical = (g.width as f32) / sf.glyph_raster_scale;
    let gh_logical = (g.height as f32) / sf.glyph_raster_scale;
    let (hw, hh) = (0.5 * gw_logical * s, 0.5 * gh_logical * s);
    let center_phys = if transform.is_pure_translation() {
        let ox_phys = ((origin.0 + transform.tx) * s).round();
        let oy_phys = ((origin.1 + transform.ty) * s).round();
        let gx_phys = ox_phys + (g.x * s).round();
        let gy_phys = oy_phys + (g.y * s).round();
        (gx_phys + hw, gy_phys + hh)
    } else {
        let (scx, scy) = transform.transform_point(
            origin.0 + g.x + 0.5 * gw_logical,
            origin.1 + g.y + 0.5 * gh_logical,
        );
        (scx * s, scy * s)
    };
    (hw, hh, center_phys)
}

fn snap_identity_image_rect(rect: LayoutRect, transform: Affine2, s: f32) -> LayoutRect {
    if transform != Affine2::IDENTITY || rect.width <= 0.0 || rect.height <= 0.0 {
        return rect;
    }
    let x0 = (rect.x * s).round();
    let y0 = (rect.y * s).round();
    let x1 = ((rect.x + rect.width) * s).round().max(x0 + 1.0);
    let y1 = ((rect.y + rect.height) * s).round().max(y0 + 1.0);
    LayoutRect {
        x: x0 / s,
        y: y0 / s,
        width: (x1 - x0) / s,
        height: (y1 - y0) / s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_finite_or_zero_opacity_is_rejected() {
        let sf = SurfaceFrameTransform {
            surface_scale: 1.0,
            glyph_raster_scale: 1.0,
            phys_w: 200.0,
            phys_h: 200.0,
        };
        let rect = LayoutRect {
            x: 10.0,
            y: 10.0,
            width: 40.0,
            height: 40.0,
        };
        for opacity in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -0.5] {
            let box_spec = BoxInstanceSpec {
                rect,
                clip: None,
                clip_radius: 0.0,
                clip_radii: [0.0; 4],
                transform: Affine2::IDENTITY,
                opacity,
                background_color: Color::WHITE,
                background_gradient: None,
                radial_gradient: None,
                conic_gradient: None,
                border_color: Color::TRANSPARENT,
                border_width: 0.0,
                border_radius: 0.0,
                corner_radii: [0.0; 4],
            };
            assert!(SdfQuadInstance::backdrop_blur_box(&box_spec, sf).is_none());
            assert!(
                SdfQuadInstance::image_quad(
                    ImageQuadSpec {
                        rect,
                        uv_rect: [0.0, 0.0, 1.0, 1.0],
                        clip: None,
                        clip_radius: 0.0,
                        clip_radii: [0.0; 4],
                        transform: Affine2::IDENTITY,
                        opacity,
                        border_radius: 0.0,
                        is_premultiplied: false,
                    },
                    sf,
                )
                .is_none()
            );
            assert!(
                SdfQuadInstance::composite_layer(
                    CompositeLayerSpec {
                        clip: None,
                        clip_radius: 0.0,
                        clip_radii_raw: [0.0; 4],
                        local_clip: None,
                        drawn_bounds: Some([0.0, 0.0, 20.0, 20.0]),
                        opacity,
                        filter: krui_style::CssFilterEffect::IDENTITY,
                    },
                    sf,
                )
                .is_none()
            );
        }
    }
}
