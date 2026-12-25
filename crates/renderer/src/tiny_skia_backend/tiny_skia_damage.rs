//! Sub-rectangle clipped partial CPU rasterization (`render_scene_damaged`) for `TinySkiaRenderer`.

use super::tiny_skia_filter::{record_offscreen_prim_bounds, step_layer_op_skia, SkiaLayerState};
use super::tiny_skia_prim::to_skia_color;
use super::{render_primitive_skia, SkiaRenderCaches, TinySkiaRenderer};
use crate::RendererBackend;
use krui_core::{ActiveBackendKind, DrawPrimitive, FrameRenderStats, PaintScene, ScrollShiftHint};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, DamageRect};

const FULL_REDRAW_AREA_PCT: u64 = 65;

impl TinySkiaRenderer {
    /// Rasterizes only the pixels covered by `dirty_rects`, preserving pixels outside `dirty_rects`
    /// untouched when dimensions already match. Falls back to `render_scene` on initial frame,
    /// viewport resize, or high damage coverage (`>= 65%`).
    pub fn render_scene_damaged(
        &mut self,
        scene: &PaintScene,
        dirty_rects: &[DamageRect],
    ) -> FrameRenderStats {
        self.render_scene_damaged_with_shifts(scene, dirty_rects, &[])
    }

    /// Shifts preserved scroll regions in `self.pixmap` and rasterizes only `dirty_rects`.
    pub fn render_scene_damaged_with_shifts(
        &mut self,
        scene: &PaintScene,
        dirty_rects: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> FrameRenderStats {
        let scale = scene.scale_factor.clamp(1.0, 4.0);
        let phys_w = ((scene.width as f32 * scale).round() as u32).max(1);
        let phys_h = ((scene.height as f32 * scale).round() as u32).max(1);
        let dims_match = self
            .pixmap
            .as_ref()
            .is_some_and(|pm| pm.width() == phys_w && pm.height() == phys_h);
        if !self.has_rendered || !dims_match {
            return self.render_scene(scene);
        }
        if dirty_rects.is_empty() && scroll_shifts.is_empty() {
            return FrameRenderStats {
                backend_kind: ActiveBackendKind::TinySkiaCpuFallback,
                draw_primitives_submitted: 0,
                draw_primitives_clamped: 0,
                vertices_generated: 0,
                indices_generated: 0,
            };
        }
        let max_cmds = scene
            .primitives
            .len()
            .min(self.limits.max_draw_commands_per_frame);
        let skipped = scene.primitives.len().saturating_sub(max_cmds);
        if scene_requires_full_redraw(&scene.primitives[..max_cmds]) {
            return self.render_scene(scene);
        }
        let mut expanded_rects: Vec<DamageRect> = dirty_rects
            .iter()
            .map(|r| r.clamp_to(phys_w, phys_h))
            .filter(|r| !r.is_empty())
            .collect();
        crate::damage_expand::expand_damage_rects(
            &scene.primitives[..max_cmds],
            &mut expanded_rects,
            scale,
            (phys_w, phys_h),
        );
        let fb_area = (phys_w as u64) * (phys_h as u64);
        let dmg_area: u64 = expanded_rects
            .iter()
            .map(|r| r.clamp_to(phys_w, phys_h).area())
            .sum();
        if dmg_area.saturating_mul(100) >= fb_area.saturating_mul(FULL_REDRAW_AREA_PCT) {
            return self.render_scene(scene);
        }
        let shifted = self
            .pixmap
            .as_mut()
            .is_some_and(|pm| apply_scroll_shifts_skia(pm, phys_w, phys_h, scroll_shifts));
        if !shifted {
            return self.render_scene(scene);
        }
        let (mut total_clamped, mut total_v, mut total_i) = (skipped, 0_usize, 0_usize);
        for &raw in &expanded_rects {
            let rect = raw.clamp_to(phys_w, phys_h);
            if rect.is_empty() {
                continue;
            }
            let (c, v, i) = self.rasterize_rect_region(
                &scene.primitives[..max_cmds],
                rect,
                scale,
                scene.clear_color,
            );
            total_clamped += c;
            total_v += v;
            total_i += i;
        }
        self.layer_pool.truncate(4);
        FrameRenderStats {
            backend_kind: ActiveBackendKind::TinySkiaCpuFallback,
            draw_primitives_submitted: max_cmds
                .saturating_sub(total_clamped.saturating_sub(skipped)),
            draw_primitives_clamped: total_clamped,
            vertices_generated: total_v,
            indices_generated: total_i,
        }
    }

    fn rasterize_rect_region(
        &mut self,
        primitives: &[DrawPrimitive],
        rect: DamageRect,
        scale: f32,
        clear_color: Color,
    ) -> (usize, usize, usize) {
        let Some((phys_w, phys_h)) = self.pixmap.as_ref().map(|pm| (pm.width(), pm.height()))
        else {
            return (0, 0, 0);
        };
        let Some(mut scratch_pm) = self.acquire_layer_pixmap(phys_w, phys_h) else {
            return (0, 0, 0);
        };
        clear_pixmap_subrect(&mut scratch_pm, rect, clear_color);
        let vp = (phys_w, phys_h);
        let scale_tx = Affine2::scale(scale, scale);
        let (clamped, mut verts, mut idx) = (0_usize, 0_usize, 0_usize);
        let mut layer_state = SkiaLayerState::new();
        let Some(mut main_pm) = self.pixmap.replace(scratch_pm) else {
            return (0, 0, 0);
        };

        for prim in primitives {
            if matches!(
                prim,
                DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer
            ) {
                let _ = step_layer_op_skia(self, prim, &mut layer_state, vp, scale);
                continue;
            }
            if !primitive_overlaps_damage(prim, rect, scale) {
                continue;
            }
            let Some(pm) = self.pixmap.as_mut() else {
                continue;
            };
            let mut caches = SkiaRenderCaches {
                mask: &mut self.mask_cache,
                shadow: &mut self.shadow_cache,
                image: &mut self.image_cache,
            };
            let (v, i) = render_primitive_skia(
                pm,
                &mut caches,
                prim,
                scale,
                scale_tx,
                layer_state.inline_opacity,
            );
            record_offscreen_prim_bounds(&mut layer_state.stack, prim, scale, vp);
            verts += v;
            idx += i;
        }
        while !layer_state.stack.is_empty() {
            let pop = DrawPrimitive::PopLayer;
            let _ = step_layer_op_skia(self, &pop, &mut layer_state, vp, scale);
        }
        let rendered_scratch = self.pixmap.take();
        if let Some(ref src_pm) = rendered_scratch {
            copy_pixmap_subrect(&mut main_pm, src_pm, rect);
        }
        self.pixmap = Some(main_pm);
        if let Some(buf) = rendered_scratch {
            self.layer_pool.push((buf, Some([0, 0, phys_w, phys_h])));
        }
        (clamped, verts, idx)
    }
}

fn scene_requires_full_redraw(primitives: &[DrawPrimitive]) -> bool {
    primitives.iter().any(|p| match p {
        DrawPrimitive::StyledBox {
            backdrop_blur_px, ..
        } => *backdrop_blur_px > 0.5,
        DrawPrimitive::PushLayer {
            filter,
            perspective,
            ..
        } => *filter != krui_style::CssFilterEffect::default() || perspective.is_some(),
        _ => false,
    })
}

fn clear_pixmap_subrect(pixmap: &mut tiny_skia::Pixmap, rect: DamageRect, clear_color: Color) {
    let sc = to_skia_color(clear_color, 1.0);
    let alpha = sc.alpha();
    let r = (sc.red() * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    let g = (sc.green() * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = (sc.blue() * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    let a = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    let pm = [r, g, b, a];
    let stride = pixmap.width() as usize * 4;
    let data = pixmap.data_mut();
    for y in rect.y..rect.bottom() {
        let row_start = y as usize * stride + rect.x as usize * 4;
        let row_end = row_start + rect.width as usize * 4;
        for chunk in data[row_start..row_end].as_chunks_mut::<4>().0 {
            chunk.copy_from_slice(&pm);
        }
    }
}

fn copy_pixmap_subrect(dst: &mut tiny_skia::Pixmap, src: &tiny_skia::Pixmap, rect: DamageRect) {
    let stride = dst.width() as usize * 4;
    let x_start = rect.x as usize * 4;
    let x_end = (rect.x + rect.width) as usize * 4;
    let src_data = src.data();
    let dst_data = dst.data_mut();
    for y in rect.y..rect.bottom() {
        let base = y as usize * stride;
        dst_data[base + x_start..base + x_end]
            .copy_from_slice(&src_data[base + x_start..base + x_end]);
    }
}

fn glyph_batch_bounds(
    origin_x: f32,
    origin_y: f32,
    glyphs: &[krui_text::RasterizedGlyph],
) -> Option<LayoutRect> {
    if glyphs.is_empty() {
        return None;
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    );
    for g in glyphs.iter() {
        let (gx, gy) = (origin_x + g.x, origin_y + g.y);
        min_x = min_x.min(gx);
        min_y = min_y.min(gy);
        max_x = max_x.max(gx + g.width as f32);
        max_y = max_y.max(gy + g.height as f32);
    }
    Some(LayoutRect {
        x: min_x,
        y: min_y,
        width: (max_x - min_x).max(0.0),
        height: (max_y - min_y).max(0.0),
    })
}

fn primitive_overlaps_damage(prim: &DrawPrimitive, dmg: DamageRect, scale: f32) -> bool {
    let (r, tx, pad) = match prim {
        DrawPrimitive::StyledBox {
            rect,
            transform,
            box_shadow,
            ..
        } => {
            let p = box_shadow
                .map(|s| {
                    s.blur_radius.max(0.0) * 2.5
                        + s.spread_radius.abs()
                        + s.offset_x.abs().max(s.offset_y.abs())
                })
                .unwrap_or(0.0);
            (*rect, *transform, 2.0 + p)
        }
        DrawPrimitive::Image {
            rect, transform, ..
        } => (*rect, *transform, 2.0),
        DrawPrimitive::TextGlyphs {
            origin_x,
            origin_y,
            transform,
            glyphs,
            ..
        } => {
            let Some(rect) = glyph_batch_bounds(*origin_x, *origin_y, glyphs) else {
                return false;
            };
            (rect, *transform, 2.0)
        }
        DrawPrimitive::CanvasBatch {
            viewport,
            transform,
            ..
        } => (*viewport, *transform, 2.0),
        DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer => return true,
    };
    let pts = [
        tx.transform_point(r.x - pad, r.y - pad),
        tx.transform_point(r.x + r.width + pad, r.y - pad),
        tx.transform_point(r.x + r.width + pad, r.y + r.height + pad),
        tx.transform_point(r.x - pad, r.y + r.height + pad),
    ];
    let min_x = (pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min) * scale)
        .floor()
        .max(0.0) as u32;
    let min_y = (pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min) * scale)
        .floor()
        .max(0.0) as u32;
    let max_x = (pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max) * scale)
        .ceil()
        .max(0.0) as u32;
    let max_y = (pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max) * scale)
        .ceil()
        .max(0.0) as u32;
    DamageRect::new(
        min_x,
        min_y,
        max_x.saturating_sub(min_x),
        max_y.saturating_sub(min_y),
    )
    .intersects(dmg)
}

#[derive(Clone, Copy)]
struct SkiaShiftPlan {
    src_x: u32,
    src_y: u32,
    dst_x: u32,
    dst_y: u32,
    copy_w: u32,
    copy_h: u32,
}

fn plan_skia_shift(hint: ScrollShiftHint, vw: u32, vh: u32) -> Result<Option<SkiaShiftPlan>, ()> {
    if hint.dx_px != 0 && hint.dy_px != 0 {
        return Err(());
    }
    let clip = hint.clip_rect_px.clamp_to(vw, vh);
    if clip.is_empty() || (hint.dx_px == 0 && hint.dy_px == 0) {
        return Ok(None);
    }
    let abs_dx = hint.dx_px.unsigned_abs();
    let abs_dy = hint.dy_px.unsigned_abs();
    if abs_dx >= clip.width || abs_dy >= clip.height {
        return Ok(None);
    }
    let (src_x, dst_x) = if hint.dx_px < 0 {
        (clip.x + abs_dx, clip.x)
    } else {
        (clip.x, clip.x + abs_dx)
    };
    let (src_y, dst_y) = if hint.dy_px < 0 {
        (clip.y + abs_dy, clip.y)
    } else {
        (clip.y, clip.y + abs_dy)
    };
    Ok(Some(SkiaShiftPlan {
        src_x,
        src_y,
        dst_x,
        dst_y,
        copy_w: clip.width - abs_dx,
        copy_h: clip.height - abs_dy,
    }))
}

fn apply_scroll_shifts_skia(
    pixmap: &mut tiny_skia::Pixmap,
    vw: u32,
    vh: u32,
    shifts: &[ScrollShiftHint],
) -> bool {
    if shifts.is_empty() {
        return true;
    }
    let mut plans = Vec::with_capacity(shifts.len());
    for &hint in shifts {
        let Ok(plan_opt) = plan_skia_shift(hint, vw, vh) else {
            return false;
        };
        if let Some(plan) = plan_opt {
            plans.push(plan);
        }
    }
    let stride = vw as usize * 4;
    let data = pixmap.data_mut();
    for p in plans {
        let copy_bytes = p.copy_w as usize * 4;
        let sx_off = p.src_x as usize * 4;
        let dx_off = p.dst_x as usize * 4;
        if p.dst_y <= p.src_y {
            for row in 0..p.copy_h {
                let s = (p.src_y + row) as usize * stride + sx_off;
                let d = (p.dst_y + row) as usize * stride + dx_off;
                data.copy_within(s..s + copy_bytes, d);
            }
        } else {
            for row in (0..p.copy_h).rev() {
                let s = (p.src_y + row) as usize * stride + sx_off;
                let d = (p.dst_y + row) as usize * stride + dx_off;
                data.copy_within(s..s + copy_bytes, d);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_core::GpuResourceLimits;
    use krui_style::Affine2;

    fn mk_box(x: f32, y: f32, w: f32, h: f32, col: Color) -> DrawPrimitive {
        DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x,
                y,
                width: w,
                height: h,
            },
            clip: None,
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: col,
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            border_radius: 0.0,
            corner_radii: [0.0; 4],
            box_shadow: None,
            backdrop_blur_px: 0.0,
        }
    }

    #[test]
    fn damaged_partial_render_matches_full_render_pixel_for_pixel() {
        let mut s = PaintScene::new(
            160,
            120,
            Color {
                r: 12,
                g: 16,
                b: 24,
                a: 255,
            },
        );
        s.primitives.push(mk_box(
            10.0,
            10.0,
            140.0,
            100.0,
            Color {
                r: 30,
                g: 41,
                b: 59,
                a: 255,
            },
        ));
        s.primitives.push(mk_box(
            20.0,
            20.0,
            30.0,
            20.0,
            Color {
                r: 59,
                g: 130,
                b: 246,
                a: 255,
            },
        ));

        let mut partial = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
        partial.render_scene(&s);
        s.primitives[1] = mk_box(
            20.0,
            20.0,
            30.0,
            20.0,
            Color {
                r: 34,
                g: 197,
                b: 94,
                a: 255,
            },
        );
        partial.render_scene_damaged(&s, &[DamageRect::new(18, 18, 34, 24)]);

        let mut full = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
        full.render_scene(&s);
        assert_eq!(partial.framebuffer_rgba(), full.framebuffer_rgba());
    }

    fn swatch(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 255 }
    }

    #[test]
    fn scroll_shift_partial_render_matches_full_render_pixel_for_pixel() {
        let clear = swatch(12, 16, 24);
        let row_colors = [
            swatch(30, 41, 59),
            swatch(59, 130, 246),
            swatch(34, 197, 94),
            swatch(234, 179, 8),
            swatch(239, 68, 68),
        ];
        let build_scrolled = |scroll_y: f32| {
            let mut s = PaintScene::new(120, 100, clear);
            let vp = LayoutRect {
                x: 10.0,
                y: 10.0,
                width: 100.0,
                height: 80.0,
            };
            s.primitives.push(DrawPrimitive::PushLayer {
                bounds: vp,
                clip: Some(vp),
                clip_radius: 0.0,
                clip_radii: [0.0; 4],
                local_clip: None,
                clip_path: None,
                perspective: None,
                opacity: 1.0,
                filter: Default::default(),
            });
            for (idx, &col) in row_colors.iter().enumerate() {
                let mut b = mk_box(12.0, 10.0 + idx as f32 * 30.0 - scroll_y, 96.0, 24.0, col);
                if let DrawPrimitive::StyledBox { clip, .. } = &mut b {
                    *clip = Some(vp);
                }
                s.primitives.push(b);
            }
            s.primitives.push(DrawPrimitive::PopLayer);
            s
        };

        let s0 = build_scrolled(0.0);
        let s1 = build_scrolled(20.0);
        let mut partial = TinySkiaRenderer::new(120, 100, GpuResourceLimits::default());
        partial.render_scene(&s0);
        partial.render_scene_damaged_with_shifts(
            &s1,
            &[DamageRect::new(10, 70, 100, 20)],
            &[ScrollShiftHint {
                clip_rect_px: DamageRect::new(10, 10, 100, 80),
                dx_px: 0,
                dy_px: -20,
            }],
        );
        let mut full = TinySkiaRenderer::new(120, 100, GpuResourceLimits::default());
        full.render_scene(&s1);
        assert_eq!(partial.framebuffer_rgba(), full.framebuffer_rgba());
    }

    #[test]
    fn translucent_clear_color_partial_damage_matches_full_render() {
        let clear = Color {
            r: 40,
            g: 120,
            b: 200,
            a: 128,
        };
        let mut s = PaintScene::new(120, 90, clear);
        s.primitives.push(mk_box(
            20.0,
            20.0,
            40.0,
            30.0,
            Color {
                r: 255,
                g: 80,
                b: 40,
                a: 160,
            },
        ));
        let mut partial = TinySkiaRenderer::new(120, 90, GpuResourceLimits::default());
        partial.render_scene(&s);
        s.primitives[0] = mk_box(
            20.0,
            20.0,
            40.0,
            30.0,
            Color {
                r: 20,
                g: 220,
                b: 140,
                a: 160,
            },
        );
        partial.render_scene_damaged(&s, &[DamageRect::new(18, 18, 44, 34)]);

        let mut full = TinySkiaRenderer::new(120, 90, GpuResourceLimits::default());
        full.render_scene(&s);
        assert_eq!(partial.framebuffer_rgba(), full.framebuffer_rgba());
    }
}
