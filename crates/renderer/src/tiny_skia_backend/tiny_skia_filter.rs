//! Offscreen CSS `filter` pipeline (`blur` + W3C color matrix), sub-bounds layer
//! compositing, and dirty-region pooling for `TinySkiaRenderer`.

use super::renderer_state::TinySkiaRenderer;
use super::tiny_skia_blur::{blur_sub_pixmap_multiscale, sample_blurred_bilinear};
use super::tiny_skia_clip_cache::ClipMaskCache;
use super::tiny_skia_images::{CompositeCoverage, composite_layer_skia};
use super::tiny_skia_layer_bounds::{
    clip_rect_phys, estimate_prim_phys_bounds, intersect_bounds, union_bounds,
};
use crate::MAX_LAYER_POOL_DEPTH;
use krui_scene::{DrawPrimitive, ResolvedClipPath};
use krui_style::LayoutRect;
use krui_style::{Affine2, CssFilterEffect, Mat4};

pub(super) struct SkiaOffscreenLayer {
    parent_px: tiny_skia::Pixmap,
    clip: Option<LayoutRect>,
    clip_radius: f32,
    clip_radii: [f32; 4],
    local_clip: Option<(LayoutRect, [f32; 4], Affine2)>,
    clip_path: Option<ResolvedClipPath>,
    perspective: Option<(LayoutRect, Mat4)>,
    opacity: f32,
    filter: CssFilterEffect,
    drawn_bounds: Option<[u32; 4]>,
    origin: (i32, i32),
}

pub(super) enum SkiaLayerEntry {
    Offscreen(Box<SkiaOffscreenLayer>),
    Overflow(f32),
}

/// Unions the physical bounding box of `prim` into the active offscreen layer's dirty region.
pub(super) fn record_offscreen_prim_bounds(
    layer_stack: &mut [SkiaLayerEntry],
    prim: &DrawPrimitive,
    scale: f32,
    vp: (u32, u32),
    origin: (i32, i32),
) {
    let Some(SkiaLayerEntry::Offscreen(layer)) = layer_stack
        .iter_mut()
        .rev()
        .find(|entry| matches!(entry, SkiaLayerEntry::Offscreen(_)))
    else {
        return;
    };
    let prim_bounds = estimate_prim_phys_bounds(prim, scale, vp, origin);
    layer.drawn_bounds = union_bounds(layer.drawn_bounds, prim_bounds);
}

pub(super) struct SkiaLayerState {
    pub(super) stack: Vec<SkiaLayerEntry>,
    pub(super) active_offscreens: usize,
    pub(super) inline_opacity: f32,
}

impl SkiaLayerState {
    pub(super) fn new() -> Self {
        Self {
            stack: Vec::new(),
            active_offscreens: 0,
            inline_opacity: 1.0,
        }
    }
}

pub(super) fn step_layer_op_skia(
    renderer: &mut TinySkiaRenderer,
    prim: &DrawPrimitive,
    state: &mut SkiaLayerState,
    (pw, ph): (u32, u32),
    scale: f32,
    origin: (i32, i32),
) -> bool {
    if prim.is_push_layer() {
        push_layer_skia(
            renderer,
            prim,
            &mut state.stack,
            &mut state.active_offscreens,
            &mut state.inline_opacity,
            (pw, ph, origin),
        );
        true
    } else if prim.is_pop_layer() {
        pop_layer_skia(
            renderer,
            &mut state.stack,
            &mut state.active_offscreens,
            &mut state.inline_opacity,
            scale,
        );
        true
    } else {
        false
    }
}

fn overflow_layer_entry(inline_opacity: &mut f32, opacity: f32) -> SkiaLayerEntry {
    let prev_op = *inline_opacity;
    *inline_opacity = crate::radii::clamp01_finite(prev_op * crate::radii::clamp01_finite(opacity));
    SkiaLayerEntry::Overflow(prev_op)
}

fn push_layer_skia(
    renderer: &mut TinySkiaRenderer,
    prim: &DrawPrimitive,
    layer_stack: &mut Vec<SkiaLayerEntry>,
    active_offscreens: &mut usize,
    inline_opacity: &mut f32,
    (pw, ph, origin): (u32, u32, (i32, i32)),
) {
    let Some(pl) = prim.push_layer_view() else {
        return;
    };
    let entry = if *active_offscreens < MAX_LAYER_POOL_DEPTH && renderer.pixmap.is_some() {
        if let Some(fresh) = renderer.acquire_layer_pixmap(pw, ph) {
            if let Some(parent_px) = renderer.pixmap.replace(fresh) {
                *active_offscreens += 1;
                SkiaLayerEntry::Offscreen(Box::new(SkiaOffscreenLayer {
                    parent_px,
                    clip: pl.clip.map(|c| c.rect),
                    clip_radius: pl.clip.map_or(0.0, krui_scene::ClipEntry::max_radius),
                    clip_radii: pl.clip.map_or([0.0; 4], |c| c.radii),
                    local_clip: pl.local_clip(),
                    clip_path: pl.clip_path().cloned(),
                    perspective: pl.perspective(),
                    opacity: pl.opacity,
                    filter: pl.filter(),
                    drawn_bounds: None,
                    origin,
                }))
            } else {
                overflow_layer_entry(inline_opacity, pl.opacity)
            }
        } else {
            overflow_layer_entry(inline_opacity, pl.opacity)
        }
    } else {
        overflow_layer_entry(inline_opacity, pl.opacity)
    };
    layer_stack.push(entry);
}

fn composite_subrect_fast(
    dst: &mut tiny_skia::Pixmap,
    src: &tiny_skia::Pixmap,
    bounds: [u32; 4],
    mask: Option<&tiny_skia::Mask>,
    opacity: f32,
) {
    let op_256 = (opacity.clamp(0.0, 1.0) * 256.0).round() as u32;
    if op_256 == 0 {
        return;
    }
    let pw = dst.width();
    let [x0, y0, x1, y1] = [
        bounds[0].min(pw),
        bounds[1].min(dst.height()),
        bounds[2].min(pw),
        bounds[3].min(dst.height()),
    ];
    let mask_bytes = mask.map(tiny_skia::Mask::data);
    let src_data = src.data();
    let dst_data = dst.data_mut();
    for py in y0..y1 {
        let row_px = (py * pw) as usize;
        for px in x0..x1 {
            let d_px = row_px + px as usize;
            let s = d_px * 4;
            let sa0 = src_data[s + 3] as u32;
            if sa0 == 0 {
                continue;
            }
            let m = mask_bytes.map_or(255_u32, |mb| mb[d_px] as u32);
            if m == 0 {
                continue;
            }
            if m == 255 && op_256 == 256 && sa0 == 255 {
                dst_data[s..s + 4].copy_from_slice(&src_data[s..s + 4]);
                continue;
            }
            let w256 = (op_256 * (m + (m >> 7))) >> 8;
            let sa = (sa0 * w256) >> 8;
            if sa == 0 {
                continue;
            }
            let inv = 255 - sa;
            dst_data[s] = (((src_data[s] as u32 * w256) >> 8)
                + ((dst_data[s] as u32 * inv + 127) / 255))
                .min(255) as u8;
            dst_data[s + 1] = (((src_data[s + 1] as u32 * w256) >> 8)
                + ((dst_data[s + 1] as u32 * inv + 127) / 255))
                .min(255) as u8;
            dst_data[s + 2] = (((src_data[s + 2] as u32 * w256) >> 8)
                + ((dst_data[s + 2] as u32 * inv + 127) / 255))
                .min(255) as u8;
            dst_data[s + 3] = (sa + ((dst_data[s + 3] as u32 * inv + 127) / 255)).min(255) as u8;
        }
    }
}

fn composite_identity_offscreen(
    parent_px: &mut tiny_skia::Pixmap,
    src_px: &tiny_skia::Pixmap,
    mask_cache: &mut ClipMaskCache,
    (clip, clip_radius, clip_radii, opacity): (Option<LayoutRect>, f32, [f32; 4], f32),
    (bounds, scale, origin): ([u32; 4], f32, (i32, i32)),
) -> Option<[u32; 4]> {
    let vp = (parent_px.width(), parent_px.height());
    let (eff_bounds, mask) = match clip {
        Some(c)
            if super::tiny_skia_clip_cache::is_axis_aligned_rect_clip(
                c,
                clip_radius,
                clip_radii,
                scale,
            ) =>
        {
            let rect_bounds = [
                (c.x * scale - origin.0 as f32)
                    .round()
                    .clamp(0.0, vp.0 as f32) as u32,
                (c.y * scale - origin.1 as f32)
                    .round()
                    .clamp(0.0, vp.1 as f32) as u32,
                ((c.x + c.width) * scale - origin.0 as f32)
                    .round()
                    .clamp(0.0, vp.0 as f32) as u32,
                ((c.y + c.height) * scale - origin.1 as f32)
                    .round()
                    .clamp(0.0, vp.1 as f32) as u32,
            ];
            (intersect_bounds(bounds, rect_bounds)?, None)
        }
        Some(c) => {
            let eff = intersect_bounds(bounds, clip_rect_phys(c, scale, vp, 2.0, origin)?)?;
            let mask = mask_cache.get_or_build_4_offset(
                vp,
                origin,
                Some(c),
                (clip_radius, clip_radii),
                scale,
            );
            (eff, mask)
        }
        None => (bounds, None),
    };
    composite_subrect_fast(parent_px, src_px, eff_bounds, mask, opacity);
    Some(eff_bounds)
}

fn pop_layer_skia(
    renderer: &mut TinySkiaRenderer,
    layer_stack: &mut Vec<SkiaLayerEntry>,
    active_offscreens: &mut usize,
    inline_opacity: &mut f32,
    scale: f32,
) {
    let Some(popped) = layer_stack.pop() else {
        return;
    };
    match popped {
        SkiaLayerEntry::Offscreen(mut layer) => {
            *active_offscreens = active_offscreens.saturating_sub(1);
            let Some(mut child_px) = renderer.pixmap.take() else {
                renderer.pixmap = Some(layer.parent_px);
                return;
            };
            let mut written_parent_bounds = layer.drawn_bounds;
            let simple_composite = layer.perspective.is_none()
                && layer.local_clip.is_none()
                && layer.clip_path.is_none();
            if layer.filter.is_identity() && simple_composite {
                if let Some(bounds) = layer.drawn_bounds {
                    written_parent_bounds = composite_identity_offscreen(
                        &mut layer.parent_px,
                        &child_px,
                        &mut renderer.mask_cache,
                        (
                            layer.clip,
                            layer.clip_radius,
                            layer.clip_radii,
                            layer.opacity,
                        ),
                        (bounds, scale, layer.origin),
                    );
                }
            } else if let Some(filtered_bounds) =
                apply_layer_filter_skia(&mut child_px, layer.filter, scale, layer.drawn_bounds)
            {
                layer.drawn_bounds = Some(filtered_bounds);
                if simple_composite {
                    written_parent_bounds = composite_identity_offscreen(
                        &mut layer.parent_px,
                        &child_px,
                        &mut renderer.mask_cache,
                        (
                            layer.clip,
                            layer.clip_radius,
                            layer.clip_radii,
                            layer.opacity,
                        ),
                        (filtered_bounds, scale, layer.origin),
                    );
                } else {
                    let coverage = composite_layer_skia(
                        &mut layer.parent_px,
                        &child_px,
                        &mut renderer.mask_cache,
                        (
                            layer.clip,
                            layer.clip_radius,
                            layer.clip_radii,
                            layer.local_clip,
                            layer.clip_path,
                        ),
                        layer.perspective,
                        (layer.opacity, scale, layer.origin),
                    );
                    written_parent_bounds = match coverage {
                        CompositeCoverage::Empty => None,
                        CompositeCoverage::Unchanged => Some(filtered_bounds),
                        CompositeCoverage::Projected(b) => Some(b),
                    };
                }
            } else if !layer.filter.is_identity() {
                written_parent_bounds = None;
            } else {
                let coverage = composite_layer_skia(
                    &mut layer.parent_px,
                    &child_px,
                    &mut renderer.mask_cache,
                    (
                        layer.clip,
                        layer.clip_radius,
                        layer.clip_radii,
                        layer.local_clip,
                        layer.clip_path,
                    ),
                    layer.perspective,
                    (layer.opacity, scale, layer.origin),
                );
                let (pw, ph) = (child_px.width(), child_px.height());
                layer.drawn_bounds = Some([0, 0, pw, ph]);
                written_parent_bounds = match coverage {
                    CompositeCoverage::Empty => None,
                    CompositeCoverage::Unchanged => Some([0, 0, pw, ph]),
                    CompositeCoverage::Projected(b) => Some(b),
                };
            }
            if let Some(SkiaLayerEntry::Offscreen(parent_layer)) = layer_stack.last_mut() {
                parent_layer.drawn_bounds =
                    union_bounds(parent_layer.drawn_bounds, written_parent_bounds);
            }
            renderer.pixmap = Some(layer.parent_px);
            renderer.layer_pool.push((child_px, layer.drawn_bounds));
        }
        SkiaLayerEntry::Overflow(prev_op) => *inline_opacity = prev_op,
    }
}

/// Applies `filter` strictly within `drawn_bounds` (expanded for blur) onto an offscreen layer.
pub(super) fn apply_layer_filter_skia(
    pixmap: &mut tiny_skia::Pixmap,
    filter: CssFilterEffect,
    scale: f32,
    drawn_bounds: Option<[u32; 4]>,
) -> Option<[u32; 4]> {
    let bounds = drawn_bounds?;
    let (pw, ph) = (pixmap.width() as usize, pixmap.height() as usize);
    let has_blur = filter.blur_px.is_finite() && filter.blur_px > 0.5;
    let clamped_blur = if has_blur {
        filter.blur_px.clamp(0.0, 64.0)
    } else {
        0.0
    };
    let blur_pad = if has_blur {
        ((clamped_blur * scale).round() as usize)
            .clamp(1, 48)
            .saturating_mul(2)
    } else {
        0
    };
    let fx0 = (bounds[0] as usize).saturating_sub(blur_pad).min(pw);
    let fy0 = (bounds[1] as usize).saturating_sub(blur_pad).min(ph);
    let fx1 = (bounds[2] as usize).saturating_add(blur_pad).min(pw);
    let fy1 = (bounds[3] as usize).saturating_add(blur_pad).min(ph);
    let (fw, fh) = (fx1.saturating_sub(fx0), fy1.saturating_sub(fy0));
    if fw == 0 || fh == 0 {
        return None;
    }
    if filter.is_identity() {
        return Some([fx0 as u32, fy0 as u32, fx1 as u32, fy1 as u32]);
    }
    if has_blur {
        let radius = ((clamped_blur * scale).round() as usize).clamp(1, 48);
        let ds = if radius >= 4 && fw >= 16 && fh >= 16 {
            4
        } else {
            1
        };
        let (bw, bh, blurred) =
            blur_sub_pixmap_multiscale(pixmap.data(), pw, (fx0, fy0), (fw, fh), radius, ds);
        let dst = pixmap.data_mut();
        for py in fy0..fy1 {
            for px in fx0..fx1 {
                let off = (py * pw + px) * 4;
                let sample = sample_blurred_bilinear(&blurred, bw, bh, ds, px - fx0, py - fy0);
                dst[off..off + 4].copy_from_slice(&sample);
            }
        }
    }
    if filter.has_color_matrix() {
        let dst = pixmap.data_mut();
        for py in fy0..fy1 {
            let row_start = (py * pw + fx0) * 4;
            let row_end = (py * pw + fx1) * 4;
            filter.apply_premultiplied_rgba8_slice(&mut dst[row_start..row_end]);
        }
    }
    Some([fx0 as u32, fy0 as u32, fx1 as u32, fy1 as u32])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RendererBackend;
    use krui_scene::{GpuResourceLimits, PaintScene};
    use krui_style::Color;

    fn mk_box(x: f32, y: f32, w: f32, h: f32, col: Color) -> DrawPrimitive {
        DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x,
                y,
                width: w,
                height: h,
            },
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: col,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [4.0; 4],
            effects: None,
        }
    }

    fn mk_scene(bx: f32, by: f32, col: Color, opacity: f32) -> PaintScene {
        let mut s = PaintScene::new(160, 120, Color::BLACK);
        s.primitives.push(DrawPrimitive::PushLayer {
            bounds: LayoutRect {
                x: bx,
                y: by,
                width: 48.0,
                height: 32.0,
            },
            clip: None,
            opacity,
            extras: None,
        });
        s.primitives.push(mk_box(bx, by, 48.0, 32.0, col));
        s.primitives.push(DrawPrimitive::PopLayer);
        s
    }

    #[test]
    fn pooled_subrect_layer_clears_previous_frame_pixels_cleanly() {
        let mut r = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
        let first = mk_scene(
            12.0,
            16.0,
            Color {
                r: 220,
                g: 60,
                b: 60,
                a: 255,
            },
            0.75,
        );
        r.render_scene(&first);
        let second = mk_scene(
            90.0,
            70.0,
            Color {
                r: 60,
                g: 200,
                b: 120,
                a: 255,
            },
            0.75,
        );
        r.render_scene(&second);

        let mut fresh = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
        fresh.render_scene(&second);
        assert_eq!(r.framebuffer_rgba(), fresh.framebuffer_rgba());
    }

    #[test]
    fn axis_aligned_rect_clip_bypasses_mask_allocation_with_parity() {
        let mut r = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
        let mut s = PaintScene::new(160, 120, Color::TRANSPARENT);
        s.primitives.push(DrawPrimitive::PushLayer {
            bounds: LayoutRect {
                x: 10.0,
                y: 10.0,
                width: 80.0,
                height: 80.0,
            },
            clip: Some(std::sync::Arc::new(krui_scene::ClipEntry::new(
                LayoutRect {
                    x: 20.0,
                    y: 20.0,
                    width: 40.0,
                    height: 30.0,
                },
                [0.0; 4],
            ))),
            opacity: 0.5,
            extras: None,
        });
        s.primitives.push(mk_box(
            10.0,
            10.0,
            80.0,
            80.0,
            Color {
                r: 200,
                g: 80,
                b: 40,
                a: 255,
            },
        ));
        s.primitives.push(DrawPrimitive::PopLayer);
        r.render_scene(&s);
        let (_, allocs) = r.mask_cache.stats();
        assert_eq!(allocs, 0);
        let px = r.framebuffer_rgba().expect("framebuffer");
        let inside = ((30 * 160 + 30) * 4) as usize;
        let outside = ((15 * 160 + 15) * 4) as usize;
        assert!(px[inside + 3] > 100);
        assert_eq!(px[outside + 3], 0);
    }

    #[test]
    fn nested_perspective_layer_preserves_projected_pixels_inside_outer_opacity_layer() {
        let mut r = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
        let mut s = PaintScene::new(160, 120, Color::BLACK);
        s.primitives.push(DrawPrimitive::PushLayer {
            bounds: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 160.0,
                height: 120.0,
            },
            clip: None,
            opacity: 0.75,
            extras: None,
        });
        s.primitives.push(DrawPrimitive::PushLayer {
            bounds: LayoutRect {
                x: 10.0,
                y: 10.0,
                width: 30.0,
                height: 30.0,
            },
            clip: None,
            opacity: 1.0,
            extras: Some(std::sync::Arc::new(krui_scene::LayerExtras {
                perspective: Some((
                    LayoutRect {
                        x: 10.0,
                        y: 10.0,
                        width: 30.0,
                        height: 30.0,
                    },
                    Mat4::translation(80.0, 50.0, 0.0),
                )),
                ..krui_scene::LayerExtras::default()
            })),
        });
        s.primitives.push(mk_box(
            10.0,
            10.0,
            30.0,
            30.0,
            Color {
                r: 220,
                g: 80,
                b: 40,
                a: 255,
            },
        ));
        s.primitives.push(DrawPrimitive::PopLayer);
        s.primitives.push(DrawPrimitive::PopLayer);
        r.render_scene(&s);
        let px = r.framebuffer_rgba().expect("framebuffer");
        let projected = ((75 * 160 + 105) * 4) as usize;
        assert!(
            px[projected] > 120,
            "expected projected pixel at (105,75) to survive outer opacity pop, got {:?}",
            &px[projected..projected + 4]
        );
    }

    #[test]
    fn glyph_edge_straddle_offscreen_cancel_and_infinite_effects_match_damage_contract() {
        #[derive(Debug)]
        struct SolidGlyph(std::sync::Arc<[u8]>);
        impl krui_scene::DeferredGlyphSource for SolidGlyph {
            fn resolve_glyph(&self, _idx: usize, _key: u64) -> krui_scene::GlyphResolve {
                krui_scene::GlyphResolve::Ready(krui_scene::DecodedGlyphBitmap {
                    alpha_mask: std::sync::Arc::clone(&self.0),
                    color_rgba: None,
                    is_color: false,
                })
            }
        }
        let glyph = krui_scene::PositionedGlyph {
            cache_key: 1,
            x: 0.0,
            y: 0.0,
            width: 8,
            height: 8,
            is_notdef: false,
            is_color: false,
            span_index: 0,
            char_start: 0,
            char_end: 1,
            glyph_color: None,
        };
        let src = Some(
            std::sync::Arc::new(SolidGlyph(std::sync::Arc::from(vec![255_u8; 64])))
                as std::sync::Arc<dyn krui_scene::DeferredGlyphSource>,
        );
        let mut r = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
        let mut s = PaintScene::new(160, 120, Color::BLACK);
        // B1: top-left straddling glyph must not overflow usize or panic.
        s.primitives.push(DrawPrimitive::TextGlyphs {
            origin_x: -2.0,
            origin_y: 0.0,
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            color: Color::WHITE,
            glyphs: std::sync::Arc::from([glyph]),
            glyph_source: src.clone(),
        });
        r.render_scene(&s);
        let px = r.framebuffer_rgba().expect("framebuffer");
        assert_eq!(px[0], 255);
        assert_eq!(px[5 * 4], 255);
        assert_eq!(px[6 * 4], 0);

        // N2: far-offscreen opposite-sign coordinates must not cancel into viewport.
        let mut off = PaintScene::new(160, 120, Color::BLACK);
        let mut g_far = glyph;
        g_far.x = -2_147_483_600.0;
        off.primitives.push(DrawPrimitive::TextGlyphs {
            origin_x: 3e9,
            origin_y: 0.0,
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            color: Color::WHITE,
            glyphs: std::sync::Arc::from([g_far]),
            glyph_source: src,
        });
        r.render_scene(&off);
        let px = r.framebuffer_rgba().expect("framebuffer");
        assert!(px.as_chunks::<4>().0.iter().all(|c| c[0] == 0));

        // M1 + M2: infinite PushLayer blur and BoxShadow write zero halo/shadow outside box.
        let mut inf = PaintScene::new(160, 120, Color::BLACK);
        inf.primitives.push(DrawPrimitive::PushLayer {
            bounds: LayoutRect {
                x: 40.0,
                y: 40.0,
                width: 20.0,
                height: 20.0,
            },
            clip: None,
            opacity: 1.0,
            extras: Some(std::sync::Arc::new(krui_scene::LayerExtras {
                filter: CssFilterEffect {
                    blur_px: f32::INFINITY,
                    ..CssFilterEffect::default()
                },
                ..krui_scene::LayerExtras::default()
            })),
        });
        inf.primitives.push(DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 40.0,
                y: 40.0,
                width: 20.0,
                height: 20.0,
            },
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::WHITE,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: Some(std::sync::Arc::new(krui_scene::BoxEffects {
                box_shadow: Some(krui_style::BoxShadow {
                    offset_x: 0.0,
                    offset_y: 0.0,
                    blur_radius: f32::INFINITY,
                    spread_radius: 0.0,
                    color: Color::WHITE,
                    inset: false,
                }),
                ..krui_scene::BoxEffects::default()
            })),
        });
        inf.primitives.push(DrawPrimitive::PopLayer);
        r.render_scene(&inf);
        let px = r.framebuffer_rgba().expect("framebuffer");
        assert_eq!(px[((50 * 160 + 20) * 4) as usize], 0);
        assert_eq!(px[((10 * 160 + 10) * 4) as usize], 0);
    }

    #[test]
    fn finite_overflow_box_shadow_paints_zero_veil() {
        let mut r = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
        let mut ov = PaintScene::new(160, 120, Color::BLACK);
        ov.primitives.push(DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 60.0,
                y: 40.0,
                width: 20.0,
                height: 20.0,
            },
            clip: None,
            transform: Affine2::rotation_deg(45.0),
            opacity: 1.0,
            background_color: Color::WHITE,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: Some(std::sync::Arc::new(krui_scene::BoxEffects {
                box_shadow: Some(krui_style::BoxShadow {
                    offset_x: 0.0,
                    offset_y: 0.0,
                    blur_radius: 2e38,
                    spread_radius: 0.0,
                    color: Color::WHITE,
                    inset: false,
                }),
                ..krui_scene::BoxEffects::default()
            })),
        });
        r.render_scene(&ov);
        let px = r.framebuffer_rgba().expect("framebuffer");
        assert_eq!(px[((10 * 160 + 10) * 4) as usize], 0);
    }
}
