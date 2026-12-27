//! GPU-instanced SDF quad data layout (`SdfQuadInstance`) and builders for `StyledBox`,
//! outer/inset `BoxShadow`, monochrome/color `TextGlyphs`, backdrop blur, and `PopLayer`.

use bytemuck::{Pod, Zeroable};
use krui_core::{ResolvedConicGradient, ResolvedRadialGradient};
use krui_layout::LayoutRect;
#[cfg(test)]
use krui_style::BoxShadow;
use krui_style::{Affine2, Color, LinearGradient};

pub(crate) const KIND_STYLED_BOX: u32 = 0;
pub(crate) const KIND_OUTER_SHADOW: u32 = 1;
pub(crate) const KIND_INSET_SHADOW: u32 = 2;
pub(crate) const KIND_MASK_GLYPH: u32 = 3;
pub(crate) const KIND_COLOR_GLYPH: u32 = 4;
pub(crate) const KIND_SAMPLE_AUX_TEX: u32 = 5;
pub(crate) const KIND_IMAGE_TEX: u32 = 6;

/// Per-instance GPU payload (`240` bytes) consumed by `vs_main` / `fs_main` in `shader.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SdfQuadInstance {
    /// Physical screen-space bounds `[min_x, min_y, max_x, max_y]`.
    pub screen_bounds: [f32; 4],
    /// Transformed physical box center and inverse viewport `[cx, cy, 1.0 / phys_w, 1.0 / phys_h]`.
    pub center_and_vp: [f32; 4],
    /// Inverse 2x2 linear transform matrix `[a, b, c, d]`.
    pub inv_linear: [f32; 4],
    /// Local half-extents, uniform corner radius, and border width `[hw, hh, r, bw]`.
    pub box_geom: [f32; 4],
    /// Clip rectangle `[cx, cy, hw, hh]` in physical pixels; negative extents disable clipping.
    pub clip_geom: [f32; 4],
    /// Primary RGBA color (fill, shadow, glyph foreground, or quad tint).
    pub color_a: [f32; 4],
    /// Secondary RGBA color (border color for boxes).
    pub color_b: [f32; 4],
    /// Gradient start RGBA color.
    pub grad_start: [f32; 4],
    /// Gradient end RGBA color.
    pub grad_end: [f32; 4],
    /// Texture UV bounds `[u0, v0, u1, v1]` or gradient positions/center+radii.
    pub uv_rect: [f32; 4],
    /// Shadow parameters `[ox, oy, blur, spread]` or middle linear gradient stop RGBA color.
    pub shadow_params: [f32; 4],
    /// Extra per-instance scalars `[opacity, clip_radius, grad_angle_or_inner_stop, mode_or_outer_stop]`.
    pub extra_params: [f32; 4],
    /// Packed instance metadata `[kind, layer_or_premultiplied, gradient_mode, reserved]`.
    pub flags: [u32; 4],
    /// Normalized corner radii `[top_left, top_right, bottom_right, bottom_left]` in physical pixels.
    pub corner_radii: [f32; 4],
    /// Normalized 4-corner ancestor clip radii `[tl, tr, br, bl]` in physical pixels.
    pub clip_radii: [f32; 4],
}

const fn sdf_attr(shader_location: u32, format: wgpu::VertexFormat) -> wgpu::VertexAttribute {
    wgpu::VertexAttribute {
        offset: (shader_location as u64) * 16,
        shader_location,
        format,
    }
}

pub(crate) const SDF_INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 15] = [
    sdf_attr(0, wgpu::VertexFormat::Float32x4),
    sdf_attr(1, wgpu::VertexFormat::Float32x4),
    sdf_attr(2, wgpu::VertexFormat::Float32x4),
    sdf_attr(3, wgpu::VertexFormat::Float32x4),
    sdf_attr(4, wgpu::VertexFormat::Float32x4),
    sdf_attr(5, wgpu::VertexFormat::Float32x4),
    sdf_attr(6, wgpu::VertexFormat::Float32x4),
    sdf_attr(7, wgpu::VertexFormat::Float32x4),
    sdf_attr(8, wgpu::VertexFormat::Float32x4),
    sdf_attr(9, wgpu::VertexFormat::Float32x4),
    sdf_attr(10, wgpu::VertexFormat::Float32x4),
    sdf_attr(11, wgpu::VertexFormat::Float32x4),
    sdf_attr(12, wgpu::VertexFormat::Uint32x4),
    sdf_attr(13, wgpu::VertexFormat::Float32x4),
    sdf_attr(14, wgpu::VertexFormat::Float32x4),
];

/// Shared surface coordinate parameters for a single frame/pass.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SurfaceFrameTransform {
    pub surface_scale: f32,
    pub glyph_raster_scale: f32,
    pub phys_w: f32,
    pub phys_h: f32,
}

/// Geometry and paint inputs for constructing `StyledBox` and `BoxShadow` SDF instances.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BoxInstanceSpec {
    pub rect: LayoutRect,
    pub clip: Option<LayoutRect>,
    pub clip_radius: f32,
    pub clip_radii: [f32; 4],
    pub transform: Affine2,
    pub opacity: f32,
    pub background_color: Color,
    pub background_gradient: Option<LinearGradient>,
    pub radial_gradient: Option<ResolvedRadialGradient>,
    pub conic_gradient: Option<ResolvedConicGradient>,
    pub border_color: Color,
    pub border_width: f32,
    pub border_radius: f32,
    pub corner_radii: [f32; 4],
}

/// Resolves and normalizes 4-corner radii `[tl, tr, br, bl]` via shared [`crate::radii`].
pub(crate) use crate::radii::{effective_radii_4, normalize_radii_4};

pub(crate) fn encode_clip_geom(
    clip: Option<LayoutRect>,
    clip_radius: f32,
    clip_radii: [f32; 4],
    scale: f32,
) -> Option<([f32; 4], [f32; 4], f32)> {
    let Some(c) = clip else {
        return Some(([0.0, 0.0, -1.0, -1.0], [0.0; 4], 0.0));
    };
    if !(c.x.is_finite()
        && c.y.is_finite()
        && c.width.is_finite()
        && c.height.is_finite()
        && c.width > 0.0
        && c.height > 0.0
        && scale.is_finite()
        && scale > 0.0)
    {
        return None;
    }
    let hw = 0.5 * c.width * scale;
    let hh = 0.5 * c.height * scale;
    let cx = c.x * scale + hw;
    let cy = c.y * scale + hh;
    let r4 = normalize_radii_4(
        2.0 * hw,
        2.0 * hh,
        effective_radii_4(clip_radius, clip_radii).map(|v| v * scale),
    );
    let max_r = r4.into_iter().fold(0.0_f32, f32::max);
    Some(([cx, cy, hw, hh], r4, max_r))
}

pub(crate) struct ScreenBoundsProjection {
    pub(crate) center_screen: (f32, f32),
    pub(crate) transform: Affine2,
    pub(crate) local_offset: (f32, f32),
    pub(crate) local_half_ext: (f32, f32),
    pub(crate) phys_w: f32,
    pub(crate) phys_h: f32,
}

pub(crate) fn project_screen_bounds(proj: ScreenBoundsProjection) -> Option<[f32; 4]> {
    let ScreenBoundsProjection {
        center_screen,
        transform,
        local_offset,
        local_half_ext,
        phys_w,
        phys_h,
    } = proj;
    let dx = transform.a * local_offset.0 + transform.c * local_offset.1;
    let dy = transform.b * local_offset.0 + transform.d * local_offset.1;
    let rx = transform.a.abs() * local_half_ext.0 + transform.c.abs() * local_half_ext.1;
    let ry = transform.b.abs() * local_half_ext.0 + transform.d.abs() * local_half_ext.1;
    let min_x = (center_screen.0 + dx - rx - 1.5).floor().clamp(0.0, phys_w);
    let min_y = (center_screen.1 + dy - ry - 1.5).floor().clamp(0.0, phys_h);
    let max_x = (center_screen.0 + dx + rx + 1.5).ceil().clamp(0.0, phys_w);
    let max_y = (center_screen.1 + dy + ry + 1.5).ceil().clamp(0.0, phys_h);
    (max_x > min_x && max_y > min_y).then_some([min_x, min_y, max_x, max_y])
}

pub(crate) struct ProjectedBoxCommon {
    pub bounds: [f32; 4],
    pub center_and_vp: [f32; 4],
    pub inv_linear: [f32; 4],
    pub box_geom: [f32; 4],
    pub clip_geom: [f32; 4],
    pub clip_radii: [f32; 4],
    pub clip_r_phys: f32,
    pub corner_radii: [f32; 4],
}

pub(crate) fn prepare_box_common(
    spec: &BoxInstanceSpec,
    sf: SurfaceFrameTransform,
    offset: (f32, f32),
    pad: (f32, f32),
) -> Option<ProjectedBoxCommon> {
    if !spec.rect.x.is_finite()
        || !spec.rect.y.is_finite()
        || !spec.rect.width.is_finite()
        || !spec.rect.height.is_finite()
        || !spec.opacity.is_finite()
        || !spec.border_width.is_finite()
        || spec.rect.width <= 0.0
        || spec.rect.height <= 0.0
        || spec.opacity <= 0.0
    {
        return None;
    }
    let (clip_geom, clip_radii, clip_r_phys) = encode_clip_geom(
        spec.clip,
        spec.clip_radius,
        spec.clip_radii,
        sf.surface_scale,
    )?;
    let inv = spec.transform.inverse()?;
    let s = sf.surface_scale;
    let (hw, hh) = (0.5 * spec.rect.width * s, 0.5 * spec.rect.height * s);
    let (scx, scy) = spec.transform.transform_point(
        spec.rect.x + 0.5 * spec.rect.width,
        spec.rect.y + 0.5 * spec.rect.height,
    );
    let center_phys = (scx * s, scy * s);
    let bounds = project_screen_bounds(ScreenBoundsProjection {
        center_screen: center_phys,
        transform: spec.transform,
        local_offset: offset,
        local_half_ext: (hw + pad.0, hh + pad.1),
        phys_w: sf.phys_w,
        phys_h: sf.phys_h,
    })?;
    let corner_radii = normalize_radii_4(
        2.0 * hw,
        2.0 * hh,
        effective_radii_4(spec.border_radius, spec.corner_radii).map(|r| (r * s).max(0.0)),
    );
    Some(ProjectedBoxCommon {
        bounds,
        center_and_vp: [
            center_phys.0,
            center_phys.1,
            1.0 / sf.phys_w,
            1.0 / sf.phys_h,
        ],
        inv_linear: [inv.a, inv.b, inv.c, inv.d],
        box_geom: [
            hw,
            hh,
            (spec.border_radius * s).max(0.0),
            (spec.border_width * s).max(0.0),
        ],
        clip_geom,
        clip_radii,
        clip_r_phys,
        corner_radii,
    })
}

mod box_build;
pub(crate) use self::box_build::box_gradient_lut;

#[cfg(test)]
mod tests {
    use super::*;

    fn instance_needs_effects(inst: &SdfQuadInstance) -> bool {
        let [kind, layer_or_flag, grad_mode, extra_flag] = inst.flags;
        match kind {
            KIND_STYLED_BOX => layer_or_flag != 0 || grad_mode != 0 || extra_flag != 0,
            KIND_MASK_GLYPH | KIND_COLOR_GLYPH => grad_mode != 0 || extra_flag != 0,
            _ => true,
        }
    }

    #[test]
    fn instance_needs_effects_classifies_lean_vs_effects() {
        let sf = SurfaceFrameTransform {
            surface_scale: 1.0,
            glyph_raster_scale: 1.0,
            phys_w: 800.0,
            phys_h: 600.0,
        };
        let spec = BoxInstanceSpec {
            rect: LayoutRect {
                x: 10.0,
                y: 10.0,
                width: 80.0,
                height: 40.0,
            },
            clip: None,
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::WHITE,
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::BLACK,
            border_width: 1.0,
            border_radius: 6.0,
            corner_radii: [6.0; 4],
        };
        let solid = SdfQuadInstance::styled_box(&spec, sf).expect("solid box");
        assert!(!instance_needs_effects(&solid));

        let shadow = SdfQuadInstance::box_shadow(
            &spec,
            BoxShadow {
                offset_x: 0.0,
                offset_y: 2.0,
                blur_radius: 4.0,
                spread_radius: 0.0,
                color: Color {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 80,
                },
                inset: false,
            },
            sf,
        )
        .expect("shadow");
        assert!(instance_needs_effects(&shadow));
        let mut grad = solid;
        grad.flags[2] = 1;
        assert!(instance_needs_effects(&grad));
    }
}
