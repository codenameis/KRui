//! Compact 64-byte GPU-instanced lean quad payload (`LeanQuadInstance`) and 32-byte `FrameUniform`
//! for axis-aligned solid/bordered rounded boxes and monochrome/color glyphs.

use crate::dual_atlas::GlyphSlot;
use crate::radii::{effective_radii_4, normalize_radii_4};
use crate::sdf_instance::{
    BoxInstanceSpec, KIND_COLOR_GLYPH, KIND_MASK_GLYPH, KIND_STYLED_BOX, SurfaceFrameTransform,
    encode_clip_geom,
};
use bytemuck::{Pod, Zeroable};
use krui_scene::PositionedGlyph;
use krui_style::LayoutRect;
use krui_style::{Affine2, Color};

/// Per-pass uniform (`32` bytes) bound at `@group(1) @binding(0)` for `vs_lean` / `fs_lean`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct FrameUniform {
    /// `[phys_w, phys_h, 1.0 / phys_w, 1.0 / phys_h]`.
    pub vp_and_inv: [f32; 4],
    /// `[mask_dim, color_dim, 1.0 / mask_dim, 1.0 / color_dim]`.
    pub atlas_and_inv: [f32; 4],
}

impl FrameUniform {
    pub(crate) fn new(phys_w: f32, phys_h: f32, mask_dim: u32, color_dim: u32) -> Self {
        let md = mask_dim.max(1) as f32;
        let cd = color_dim.max(1) as f32;
        Self {
            vp_and_inv: [phys_w, phys_h, 1.0 / phys_w.max(1.0), 1.0 / phys_h.max(1.0)],
            atlas_and_inv: [md, cd, 1.0 / md, 1.0 / cd],
        }
    }
}

/// Compact per-instance GPU payload (`64` bytes) consumed by `vs_lean` / `fs_lean`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct LeanQuadInstance {
    /// Unpadded physical box rect `[x0, y0, x1, y1]`; expanded in `vs_lean`.
    pub box_rect: [f32; 4],
    /// Physical rectangular clip `[cx0, cy0, cx1, cy1]`; `cx1 < cx0` disables clipping.
    pub clip_rect: [f32; 4],
    /// Packed RGBA8 `[fill_or_fg, border]`.
    pub packed_colors: [u32; 2],
    /// Packed `u16` atlas texel coords `[u0 | (v0 << 16), u1 | (v1 << 16)]`.
    pub packed_uv: [u32; 2],
    /// Packed `u16` 1/16-px fixed-point corner radii `[tl | (tr << 16), br | (bl << 16)]`.
    pub packed_radii: [u32; 2],
    /// `[bw_fixed16 | (opacity_u16 << 16), (kind & 0xFF) | ((layer & 0xFFFF) << 8)]`.
    pub border_opacity_flags: [u32; 2],
}

const _: () = assert!(std::mem::size_of::<FrameUniform>() == 32);
const _: () = assert!(std::mem::size_of::<LeanQuadInstance>() == 64);

pub(crate) const LEAN_INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 6] = [
    wgpu::VertexAttribute {
        offset: 0,
        shader_location: 0,
        format: wgpu::VertexFormat::Float32x4,
    },
    wgpu::VertexAttribute {
        offset: 16,
        shader_location: 1,
        format: wgpu::VertexFormat::Float32x4,
    },
    wgpu::VertexAttribute {
        offset: 32,
        shader_location: 2,
        format: wgpu::VertexFormat::Uint32x2,
    },
    wgpu::VertexAttribute {
        offset: 40,
        shader_location: 3,
        format: wgpu::VertexFormat::Uint32x2,
    },
    wgpu::VertexAttribute {
        offset: 48,
        shader_location: 4,
        format: wgpu::VertexFormat::Uint32x2,
    },
    wgpu::VertexAttribute {
        offset: 56,
        shader_location: 5,
        format: wgpu::VertexFormat::Uint32x2,
    },
];

pub(crate) enum LeanEncodeResult {
    Lean(LeanQuadInstance),
    Fallback,
    Empty,
}

#[inline]
pub(crate) fn pack_rgba8(c: Color) -> u32 {
    u32::from_le_bytes([c.r, c.g, c.b, c.a])
}

#[inline]
fn try_pack_fixed16(v: f32) -> Option<u32> {
    if !(0.0..=4095.0).contains(&v) {
        return None;
    }
    let q = (v * 16.0).round();
    if (q / 16.0 - v).abs() > (1.0 / 32.0) + 1e-4 {
        return None;
    }
    Some(q as u32)
}

#[inline]
fn try_pack_radii_fixed16(r4: [f32; 4]) -> Option<[u32; 2]> {
    let tl = try_pack_fixed16(r4[0])?;
    let tr = try_pack_fixed16(r4[1])?;
    let br = try_pack_fixed16(r4[2])?;
    let bl = try_pack_fixed16(r4[3])?;
    Some([tl | (tr << 16), br | (bl << 16)])
}

#[inline]
fn try_pack_opacity_u16(opacity: f32) -> Option<u32> {
    if !opacity.is_finite() {
        return None;
    }
    let op = opacity.clamp(0.0, 1.0);
    let q = (op * 65_535.0).round();
    if (q / 65_535.0 - op).abs() > 1e-5 {
        return None;
    }
    Some(q as u32)
}

fn encode_lean_clip(
    clip: Option<LayoutRect>,
    clip_radius: f32,
    clip_radii: [f32; 4],
    scale: f32,
) -> Option<Result<[f32; 4], ()>> {
    let (clip_geom, _, clip_r_phys) = encode_clip_geom(clip, clip_radius, clip_radii, scale)?;
    if clip_geom[2] < 0.0 {
        return Some(Ok([0.0, 0.0, -1.0, -1.0]));
    }
    if clip_r_phys > 0.0 {
        return Some(Err(()));
    }
    Some(Ok([
        clip_geom[0] - clip_geom[2],
        clip_geom[1] - clip_geom[3],
        clip_geom[0] + clip_geom[2],
        clip_geom[1] + clip_geom[3],
    ]))
}

fn quad_visible_in_viewport(box_rect: [f32; 4], pad: f32, phys_w: f32, phys_h: f32) -> bool {
    let min_x = (box_rect[0] - pad).floor().clamp(0.0, phys_w);
    let min_y = (box_rect[1] - pad).floor().clamp(0.0, phys_h);
    let max_x = (box_rect[2] + pad).ceil().clamp(0.0, phys_w);
    let max_y = (box_rect[3] + pad).ceil().clamp(0.0, phys_h);
    max_x > min_x && max_y > min_y
}

/// Input parameters for encoding a glyph via [`LeanQuadInstance::try_from_glyph`].
pub(crate) struct LeanGlyphQuadArgs {
    pub(crate) origin: (f32, f32),
    pub(crate) clip: Option<LayoutRect>,
    pub(crate) clip_radius: f32,
    pub(crate) clip_radii_raw: [f32; 4],
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
    pub(crate) default_color: Color,
    pub(crate) sf: SurfaceFrameTransform,
    pub(crate) skip_glyph_gamma: bool,
}

impl LeanQuadInstance {
    /// Returns the conservative expanded physical bounds matching `vs_lean`.
    pub(crate) fn expanded_bounds(&self, phys_w: f32, phys_h: f32) -> [f32; 4] {
        let kind = self.border_opacity_flags[1] & 0xFF;
        let pad = if kind == KIND_STYLED_BOX { 1.5 } else { 1.0 };
        [
            (self.box_rect[0] - pad).floor().clamp(0.0, phys_w),
            (self.box_rect[1] - pad).floor().clamp(0.0, phys_h),
            (self.box_rect[2] + pad).ceil().clamp(0.0, phys_w),
            (self.box_rect[3] + pad).ceil().clamp(0.0, phys_h),
        ]
    }

    /// Encodes a pure-translation solid/bordered rounded box into 64 bytes when lossless.
    pub(crate) fn try_from_styled_box(
        spec: &BoxInstanceSpec,
        sf: SurfaceFrameTransform,
    ) -> LeanEncodeResult {
        let BoxInstanceSpec {
            rect,
            clip,
            clip_radius,
            clip_radii,
            transform,
            opacity,
            background_color,
            background_gradient,
            radial_gradient,
            conic_gradient,
            border_color,
            border_width,
            border_radius,
            corner_radii,
        } = *spec;
        if !rect.x.is_finite()
            || !rect.y.is_finite()
            || !rect.width.is_finite()
            || !rect.height.is_finite()
            || !opacity.is_finite()
            || !border_width.is_finite()
            || !transform.tx.is_finite()
            || !transform.ty.is_finite()
            || rect.width <= 0.0
            || rect.height <= 0.0
            || opacity <= 0.0
        {
            return LeanEncodeResult::Empty;
        }
        if background_gradient.is_some()
            || radial_gradient.is_some()
            || conic_gradient.is_some()
            || !transform.is_pure_translation()
        {
            return LeanEncodeResult::Fallback;
        }
        let has_fill = background_color.a > 0;
        let has_border = border_width > 0.0 && border_color.a > 0;
        if !has_fill && !has_border {
            return LeanEncodeResult::Empty;
        }
        let s = sf.surface_scale;
        let clip_rect = match encode_lean_clip(clip, clip_radius, clip_radii, s) {
            None => return LeanEncodeResult::Empty,
            Some(Err(())) => return LeanEncodeResult::Fallback,
            Some(Ok(c)) => c,
        };
        let tx = transform.tx * s;
        let ty = transform.ty * s;
        let x0 = rect.x * s + tx;
        let y0 = rect.y * s + ty;
        let x1 = (rect.x + rect.width) * s + tx;
        let y1 = (rect.y + rect.height) * s + ty;
        let box_rect = [x0, y0, x1, y1];
        if !box_rect.iter().all(|v| v.is_finite())
            || !quad_visible_in_viewport(box_rect, 1.5, sf.phys_w, sf.phys_h)
        {
            return LeanEncodeResult::Empty;
        }
        let r4 = normalize_radii_4(
            x1 - x0,
            y1 - y0,
            effective_radii_4(border_radius, corner_radii).map(|r| (r * s).max(0.0)),
        );
        let Some(packed_radii) = try_pack_radii_fixed16(r4) else {
            return LeanEncodeResult::Fallback;
        };
        let Some(bw_q) = try_pack_fixed16((border_width * s).max(0.0)) else {
            return LeanEncodeResult::Fallback;
        };
        let Some(op_q) = try_pack_opacity_u16(opacity) else {
            return LeanEncodeResult::Fallback;
        };
        LeanEncodeResult::Lean(Self {
            box_rect,
            clip_rect,
            packed_colors: [pack_rgba8(background_color), pack_rgba8(spec.border_color)],
            packed_uv: [0, 0],
            packed_radii,
            border_opacity_flags: [bw_q | (op_q << 16), KIND_STYLED_BOX],
        })
    }

    /// Encodes a pure-translation monochrome or color glyph into 64 bytes when lossless.
    pub(crate) fn try_from_glyph(
        g: &PositionedGlyph,
        slot: GlyphSlot,
        args: LeanGlyphQuadArgs,
    ) -> LeanEncodeResult {
        let LeanGlyphQuadArgs {
            origin,
            clip,
            clip_radius,
            clip_radii_raw,
            transform,
            opacity,
            default_color,
            sf,
            skip_glyph_gamma,
        } = args;
        let fg = g.glyph_color.unwrap_or(default_color);
        if g.width == 0
            || g.height == 0
            || !opacity.is_finite()
            || !origin.0.is_finite()
            || !origin.1.is_finite()
            || !transform.tx.is_finite()
            || !transform.ty.is_finite()
            || opacity <= 0.0
            || (!slot.is_color && fg.a == 0)
        {
            return LeanEncodeResult::Empty;
        }
        if !transform.is_pure_translation() || slot.layer > u16::MAX as u32 {
            return LeanEncodeResult::Fallback;
        }
        let s = sf.surface_scale;
        let clip_rect = match encode_lean_clip(clip, clip_radius, clip_radii_raw, s) {
            None => return LeanEncodeResult::Empty,
            Some(Err(())) => return LeanEncodeResult::Fallback,
            Some(Ok(c)) => c,
        };
        let Some(op_q) = try_pack_opacity_u16(opacity) else {
            return LeanEncodeResult::Fallback;
        };
        let gw = (g.width as f32) / sf.glyph_raster_scale * s;
        let gh = (g.height as f32) / sf.glyph_raster_scale * s;
        let ox_phys = ((origin.0 + transform.tx) * s).round();
        let oy_phys = ((origin.1 + transform.ty) * s).round();
        let x0 = ox_phys + (g.x * s).round();
        let y0 = oy_phys + (g.y * s).round();
        let box_rect = [x0, y0, x0 + gw, y0 + gh];
        if !quad_visible_in_viewport(box_rect, 1.0, sf.phys_w, sf.phys_h) {
            return LeanEncodeResult::Empty;
        }
        let [u0, v0, u1, v1] = slot.texel_rect;
        let kind = if slot.is_color {
            KIND_COLOR_GLYPH
        } else {
            KIND_MASK_GLYPH
        };
        LeanEncodeResult::Lean(Self {
            box_rect,
            clip_rect,
            packed_colors: [pack_rgba8(fg), 0],
            packed_uv: [
                u32::from(u0) | (u32::from(v0) << 16),
                u32::from(u1) | (u32::from(v1) << 16),
            ],
            packed_radii: [0, 0],
            border_opacity_flags: [
                op_q << 16,
                kind | ((slot.layer & 0xFFFF) << 8) | (u32::from(skip_glyph_gamma) << 24),
            ],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_context::{GpuContext, lock_unpoisoned};
    use crate::sdf_instance::SdfQuadInstance;
    use crate::wgpu_compositor_exec::{SegmentSubmitPhase, SubmitTarget, submit_recorded_segment};
    use crate::wgpu_frame_resources::{AuxBinding, WgpuFrameResources};

    #[test]
    fn lean_quad_instance_size_is_64_bytes() {
        assert_eq!(std::mem::size_of::<LeanQuadInstance>(), 64);
        assert_eq!(std::mem::size_of::<FrameUniform>(), 32);
    }

    #[test]
    fn lean_packs_pill_radii_and_fractional_dpi_without_sdf_fallback() {
        let pill_spec = BoxInstanceSpec {
            rect: LayoutRect {
                x: 10.0,
                y: 10.0,
                width: 120.0,
                height: 36.0,
            },
            clip: None,
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::rgb(37, 99, 235),
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            border_radius: 9999.0,
            corner_radii: [0.0; 4],
        };
        for scale in [1.0_f32, 1.2, 1.25, 1.333] {
            let sf = SurfaceFrameTransform {
                surface_scale: scale,
                glyph_raster_scale: scale,
                phys_w: 800.0,
                phys_h: 600.0,
            };
            assert!(
                matches!(
                    LeanQuadInstance::try_from_styled_box(&pill_spec, sf),
                    LeanEncodeResult::Lean(_)
                ),
                "pill box at scale={scale} must stay on 64B Lean path"
            );
            let frac_spec = BoxInstanceSpec {
                border_radius: 6.0,
                border_width: 1.0,
                border_color: Color::WHITE,
                ..pill_spec
            };
            assert!(
                matches!(
                    LeanQuadInstance::try_from_styled_box(&frac_spec, sf),
                    LeanEncodeResult::Lean(_)
                ),
                "fractional DPI bordered box at scale={scale} must stay on 64B Lean path"
            );
        }
    }

    fn readback_rgba8(ctx: &GpuContext, tex: &wgpu::Texture, w: u32, h: u32) -> Vec<u8> {
        let row_bytes = (w * 4).div_ceil(256) * 256;
        let buf = ctx.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("Wave1 Parity Readback"),
            size: u64::from(row_bytes) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = ctx
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        ctx.queue().submit(std::iter::once(enc.finish()));
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        ctx.device()
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("device poll failed during readback");
        let mapped = slice.get_mapped_range().expect("map readback");
        let mut out = vec![0_u8; (w * h * 4) as usize];
        for row in 0..h as usize {
            let s = row * row_bytes as usize;
            let d = row * (w as usize * 4);
            out[d..d + w as usize * 4].copy_from_slice(&mapped[s..s + w as usize * 4]);
        }
        drop(mapped);
        buf.unmap();
        out
    }

    fn make_target(ctx: &GpuContext, w: u32, h: u32) -> (wgpu::Texture, wgpu::TextureView) {
        let tex = ctx.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("Wave1 Parity Target"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        (tex, view)
    }

    fn sample_box_spec(
        rect: LayoutRect,
        clip: Option<LayoutRect>,
        opacity: f32,
        background_color: Color,
        (border_color, border_width, corner_radii): (Color, f32, [f32; 4]),
    ) -> BoxInstanceSpec {
        BoxInstanceSpec {
            rect,
            clip,
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            transform: if border_width > 0.0 {
                Affine2::translation(2.0, 1.0)
            } else {
                Affine2::IDENTITY
            },
            opacity,
            background_color,
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color,
            border_width,
            border_radius: 0.0,
            corner_radii,
        }
    }

    const fn test_color(r: u8, g: u8, b: u8, a: u8) -> Color {
        Color { r, g, b, a }
    }

    type GlyphFixture = (PositionedGlyph, Vec<u8>);

    fn build_parity_fixtures() -> ([BoxInstanceSpec; 2], GlyphFixture, GlyphFixture) {
        let boxes = [
            sample_box_spec(
                LayoutRect {
                    x: 8.0,
                    y: 8.0,
                    width: 60.0,
                    height: 36.0,
                },
                None,
                1.0,
                test_color(42, 128, 220, 255),
                (Color::TRANSPARENT, 0.0, [6.0; 4]),
            ),
            sample_box_spec(
                LayoutRect {
                    x: 78.0,
                    y: 10.0,
                    width: 64.0,
                    height: 44.0,
                },
                Some(LayoutRect {
                    x: 84.0,
                    y: 14.0,
                    width: 52.0,
                    height: 36.0,
                }),
                0.5,
                test_color(230, 90, 60, 255),
                (test_color(255, 240, 120, 255), 5.0, [2.0, 12.0, 18.0, 8.0]),
            ),
        ];
        let mask_g = PositionedGlyph {
            x: 16.0,
            y: 68.0,
            width: 12,
            height: 12,
            cache_key: 77_001,
            is_notdef: false,
            is_color: false,
            span_index: 0,
            char_start: 0,
            char_end: 1,
            glyph_color: Some(test_color(250, 250, 250, 255)),
        };
        let mask_bytes: Vec<u8> = (0..144).map(|i| (((i * 19) % 255) as u8).max(16)).collect();
        let color_g = PositionedGlyph {
            x: 42.0,
            y: 68.0,
            width: 10,
            height: 10,
            cache_key: 77_002,
            is_notdef: false,
            is_color: true,
            span_index: 0,
            char_start: 1,
            char_end: 2,
            glyph_color: None,
        };
        let color_bytes: Vec<u8> = (0..100)
            .flat_map(|i| [(i * 2) as u8, (255 - i) as u8, 180, 210])
            .collect();
        (boxes, (mask_g, mask_bytes), (color_g, color_bytes))
    }

    fn render_parity_pass(
        (ctx, res): (&GpuContext, &mut WgpuFrameResources),
        (view, w, h, use_lean): (&wgpu::TextureView, u32, u32, bool),
        boxes: &[BoxInstanceSpec; 2],
        glyphs: &[(&PositionedGlyph, GlyphSlot); 2],
        sf: SurfaceFrameTransform,
    ) {
        let mut init = [false; 1];
        res.segment.clear();
        for b in boxes {
            if use_lean {
                let LeanEncodeResult::Lean(li) = LeanQuadInstance::try_from_styled_box(b, sf)
                else {
                    panic!("box must encode on lean fast-path");
                };
                res.segment
                    .push_lean(0, &mut init, Some(Color::BLACK), None, li);
            } else {
                let inst = SdfQuadInstance::styled_box(b, sf).expect("effects box");
                res.segment.push_sdf(
                    0,
                    &mut init,
                    (Some(Color::BLACK), None),
                    inst,
                    AuxBinding::Dummy,
                );
            }
        }
        for &(g, slot) in glyphs {
            if use_lean {
                let LeanEncodeResult::Lean(li) = LeanQuadInstance::try_from_glyph(
                    g,
                    slot,
                    LeanGlyphQuadArgs {
                        origin: (0.0, 0.0),
                        clip: None,
                        clip_radius: 0.0,
                        clip_radii_raw: [0.0; 4],
                        transform: Affine2::IDENTITY,
                        opacity: 1.0,
                        default_color: Color::WHITE,
                        sf,
                        skip_glyph_gamma: false,
                    },
                ) else {
                    panic!("glyph must encode on lean fast-path");
                };
                res.segment
                    .push_lean(0, &mut init, Some(Color::BLACK), None, li);
            } else {
                let inst = SdfQuadInstance::glyph(
                    crate::sdf_instance_layers::GlyphQuadSpec {
                        g,
                        slot,
                        origin: (0.0, 0.0),
                        clip: None,
                        clip_radius: 0.0,
                        clip_radii_raw: [0.0; 4],
                        transform: Affine2::IDENTITY,
                        opacity: 1.0,
                        default_color: Color::WHITE,
                        skip_glyph_gamma: false,
                    },
                    sf,
                )
                .expect("effects glyph");
                res.segment.push_sdf(
                    0,
                    &mut init,
                    (Some(Color::BLACK), None),
                    inst,
                    AuxBinding::Dummy,
                );
            }
        }
        submit_recorded_segment(
            res,
            ctx,
            SubmitTarget {
                view,
                view_cache_key: None,
                format: wgpu::TextureFormat::Rgba8Unorm,
                vp_size: (w, h),
                sampleable: true,
            },
            false,
            SegmentSubmitPhase::Final,
        );
    }

    #[test]
    fn lean_quad_renders_bit_identical_to_effects_sdf() {
        let ctx = GpuContext::try_new().expect("wgpu adapter required");
        let (w, h) = (192_u32, 128_u32);
        let sf = SurfaceFrameTransform {
            surface_scale: 1.0,
            glyph_raster_scale: 1.0,
            phys_w: w as f32,
            phys_h: h as f32,
        };
        let (boxes, (mask_g, mask_bytes), (color_g, color_bytes)) = build_parity_fixtures();
        let (mask_slot, color_slot) = {
            let mut guard = lock_unpoisoned(&ctx.atlas);
            let ms = guard
                .packer
                .try_pack_glyph(mask_g.cache_key, 12, 12, false, &mask_bytes)
                .expect("pack mask glyph");
            let cs = guard
                .packer
                .try_pack_glyph(color_g.cache_key, 10, 10, true, &color_bytes)
                .expect("pack color glyph");
            (ms, cs)
        };
        let glyphs = [(&mask_g, mask_slot), (&color_g, color_slot)];
        let (lean_tex, lean_view) = make_target(&ctx, w, h);
        let (fx_tex, fx_view) = make_target(&ctx, w, h);
        let mut res = WgpuFrameResources::new(ctx.device(), &ctx.frame_bgl);
        render_parity_pass(
            (&ctx, &mut res),
            (&lean_view, w, h, true),
            &boxes,
            &glyphs,
            sf,
        );
        render_parity_pass(
            (&ctx, &mut res),
            (&fx_view, w, h, false),
            &boxes,
            &glyphs,
            sf,
        );
        let lean_px = readback_rgba8(&ctx, &lean_tex, w, h);
        let fx_px = readback_rgba8(&ctx, &fx_tex, w, h);
        let max_diff = lean_px
            .iter()
            .zip(fx_px.iter())
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert_eq!(
            max_diff, 0,
            "lean shader must be bit-identical to effects shader"
        );
    }

    #[test]
    fn non_finite_opacity_is_rejected_by_lean_and_sdf_encoders() {
        let spec = BoxInstanceSpec {
            rect: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 40.0,
                height: 40.0,
            },
            clip: None,
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            transform: Affine2::IDENTITY,
            opacity: f32::NAN,
            background_color: Color::rgba(255, 0, 0, 255),
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            border_radius: 0.0,
            corner_radii: [0.0; 4],
        };
        let sf = SurfaceFrameTransform {
            phys_w: 200.0,
            phys_h: 200.0,
            surface_scale: 1.0,
            glyph_raster_scale: 1.0,
        };
        assert!(matches!(
            LeanQuadInstance::try_from_styled_box(&spec, sf),
            LeanEncodeResult::Empty
        ));
        assert!(
            crate::sdf_instance::prepare_box_common(&spec, sf, (0.0, 0.0), (0.0, 0.0)).is_none()
        );
        assert!(try_pack_opacity_u16(f32::NAN).is_none());
    }
}
