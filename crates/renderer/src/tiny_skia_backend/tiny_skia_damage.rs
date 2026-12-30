//! Sub-rectangle clipped partial CPU rasterization (`render_scene_damaged`) for `TinySkiaRenderer`.

use super::renderer_state::{SkiaRenderCaches, TinySkiaRenderer};
use super::scene_dispatch::render_primitive_skia;
use super::tiny_skia_filter::{SkiaLayerState, record_offscreen_prim_bounds, step_layer_op_skia};
use super::tiny_skia_prim::to_skia_color;
use crate::RendererBackend;
use crate::damage_expand::{glyph_batch_bounds, local_box_shadow_pad, transform_padded_bounds_px};
use krui_scene::{ActiveBackendKind, DrawPrimitive, FrameRenderStats, PaintScene, ScrollShiftHint};
use krui_style::Color;
#[cfg(test)]
use krui_style::LayoutRect;
use krui_ui_types::DamageRect;

const FULL_REDRAW_AREA_PCT: u64 = 65;

/// Output of [`TinySkiaRenderer::render_scene_damaged_with_shifts_report`], exposing exact
/// physical rects actually rasterized (including shadow/AA expansion) or full-redraw fallback.
#[derive(Clone, Debug)]
pub struct DamagedRenderReport {
    pub stats: FrameRenderStats,
    pub did_full_redraw: bool,
    pub rendered_rects: Vec<DamageRect>,
}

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
        self.render_scene_damaged_with_shifts_report(scene, dirty_rects, scroll_shifts)
            .stats
    }

    /// Shifts preserved scroll regions and rasterizes `dirty_rects`, reporting whether a full
    /// redraw occurred and the exact physical rects rendered (after sibling/shadow expansion).
    pub fn render_scene_damaged_with_shifts_report(
        &mut self,
        scene: &PaintScene,
        dirty_rects: &[DamageRect],
        scroll_shifts: &[ScrollShiftHint],
    ) -> DamagedRenderReport {
        let max_dim = self.limits.max_viewport_dimension.max(1);
        let scale = crate::radii::sanitize_scale(scene.scale_factor);
        let phys_w = ((scene.width as f32 * scale).round() as u32).clamp(1, max_dim);
        let phys_h = ((scene.height as f32 * scale).round() as u32).clamp(1, max_dim);
        let full_report = |stats| DamagedRenderReport {
            stats,
            did_full_redraw: true,
            rendered_rects: vec![DamageRect::new(0, 0, phys_w, phys_h)],
        };
        let dims_match = self
            .pixmap
            .as_ref()
            .is_some_and(|pm| pm.width() == phys_w && pm.height() == phys_h);
        if !self.has_rendered
            || !dims_match
            || self.last_clear != Some(scene.clear_color)
            || self.had_active_anims
        {
            return full_report(self.render_scene(scene));
        }
        if self.glyph_budget.pending && !scroll_shifts.is_empty() {
            return full_report(self.render_scene(scene));
        }
        let merged_dirty =
            crate::merge_pending_damage(dirty_rects, &self.glyph_budget.pending_damage);
        let eff_dirty = merged_dirty.as_deref().unwrap_or(dirty_rects);
        if eff_dirty.is_empty() && scroll_shifts.is_empty() {
            if self.glyph_budget.pending {
                return full_report(self.render_scene(scene));
            }
            self.last_damage_summary = crate::LastDamageSummary::default();
            return DamagedRenderReport {
                stats: FrameRenderStats {
                    backend_kind: ActiveBackendKind::TinySkiaCpuFallback,
                    draw_primitives_submitted: 0,
                    draw_primitives_clamped: 0,
                    vertices_generated: 0,
                    indices_generated: 0,
                },
                did_full_redraw: false,
                rendered_rects: Vec::new(),
            };
        }
        let max_cmds = scene
            .primitives
            .len()
            .min(self.limits.max_draw_commands_per_frame);
        let skipped = scene.primitives.len().saturating_sub(max_cmds);
        if scene_requires_full_redraw(&scene.primitives[..max_cmds]) {
            return full_report(self.render_scene(scene));
        }
        let expanded_rects = crate::damage_expand::prepare_expanded_damage_rects(
            &scene.primitives[..max_cmds],
            eff_dirty,
            scale,
            (phys_w, phys_h),
        );
        if expanded_rects.is_empty() && (!scroll_shifts.is_empty() || self.glyph_budget.pending) {
            return full_report(self.render_scene(scene));
        }
        if crate::damage_expand::damage_coverage_exceeds_pct(
            &expanded_rects,
            (phys_w, phys_h),
            FULL_REDRAW_AREA_PCT,
        ) {
            return full_report(self.render_scene(scene));
        }
        let shifted = self
            .pixmap
            .as_mut()
            .is_some_and(|pm| apply_scroll_shifts_skia(pm, phys_w, phys_h, scroll_shifts));
        if !shifted {
            return full_report(self.render_scene(scene));
        }
        self.glyph_budget.begin_frame();
        let mut budget = DamagedBudget::new(skipped, max_cmds);
        for &raw in &expanded_rects {
            let rect = raw.clamp_to(phys_w, phys_h);
            if rect.is_empty() {
                continue;
            }
            self.rasterize_rect_region(
                &scene.primitives[..max_cmds],
                rect,
                scale,
                scene.clear_color,
                &mut budget,
            );
        }
        self.layer_pool.truncate(4);
        self.last_damage_summary = crate::LastDamageSummary {
            did_full_redraw: false,
            rendered_area_px: expanded_rects
                .iter()
                .map(|r| r.clamp_to(phys_w, phys_h).area())
                .sum(),
        };
        DamagedRenderReport {
            stats: FrameRenderStats {
                backend_kind: ActiveBackendKind::TinySkiaCpuFallback,
                draw_primitives_submitted: budget.submitted,
                draw_primitives_clamped: budget.clamped,
                vertices_generated: budget.verts,
                indices_generated: budget.idx,
            },
            did_full_redraw: false,
            rendered_rects: expanded_rects,
        }
    }

    fn rasterize_rect_region(
        &mut self,
        primitives: &[DrawPrimitive],
        rect: DamageRect,
        scale: f32,
        clear_color: Color,
        budget: &mut DamagedBudget,
    ) {
        let Some((phys_w, phys_h)) = self.pixmap.as_ref().map(|pm| (pm.width(), pm.height()))
        else {
            return;
        };
        let Some(tile_px_count) = (rect.width as usize).checked_mul(rect.height as usize) else {
            return;
        };
        let Some(tile_bytes) = tile_px_count.checked_mul(4) else {
            return;
        };
        if tile_bytes == 0 {
            return;
        }
        let Some(tile_size) = tiny_skia::IntSize::from_wh(rect.width, rect.height) else {
            return;
        };
        let mut buf = std::mem::take(&mut self.damage_tile_buf);
        fill_tile_clear_rgba(&mut buf, tile_px_count, clear_color);
        if buf.len() != tile_bytes {
            self.damage_tile_buf = buf;
            return;
        }
        let Some(scratch_pm) = tiny_skia::Pixmap::from_vec(buf, tile_size) else {
            return;
        };
        let tile = super::tiny_skia_prim::TileCtx {
            origin: (rect.x as i32, rect.y as i32),
            full_vp: (phys_w, phys_h),
        };
        let tile_vp = (rect.width, rect.height);
        let scale_tx = tile.scale_tx(scale);
        let mut layer_state = SkiaLayerState::new();
        let Some(mut main_pm) = self.pixmap.replace(scratch_pm) else {
            return;
        };

        for (prim_idx, prim) in primitives.iter().enumerate() {
            if prim.is_layer_op() {
                let _ =
                    step_layer_op_skia(self, prim, &mut layer_state, tile_vp, scale, tile.origin);
                continue;
            }
            if !primitive_overlaps_damage(prim, rect, scale) {
                continue;
            }
            let Some(charge_now) = try_admit_prim_budget(
                prim_idx,
                prim,
                budget,
                self.limits.max_vertices_per_frame,
                self.limits.max_indices_per_frame,
            ) else {
                continue;
            };
            let Some(pm) = self.pixmap.as_mut() else {
                continue;
            };
            let mut caches = SkiaRenderCaches {
                mask: &mut self.mask_cache,
                shadow: &mut self.shadow_cache,
                image: &mut self.image_cache,
                glyph: &mut self.glyph_cache,
                glyph_budget: &mut self.glyph_budget,
            };
            let (v, i) = render_primitive_skia(
                pm,
                &mut caches,
                prim,
                (scale, scale_tx, tile),
                layer_state.inline_opacity,
            );
            record_offscreen_prim_bounds(&mut layer_state.stack, prim, scale, tile_vp, tile.origin);
            if charge_now {
                budget.prim_states[prim_idx] = PrimBudgetState::Charged;
                budget.submitted += 1;
                budget.verts = budget.verts.saturating_add(v);
                budget.idx = budget.idx.saturating_add(i);
            }
        }
        while !layer_state.stack.is_empty() {
            let pop = DrawPrimitive::PopLayer;
            let _ = step_layer_op_skia(self, &pop, &mut layer_state, tile_vp, scale, tile.origin);
        }
        let rendered_scratch = self.pixmap.take();
        if let Some(ref src_pm) = rendered_scratch {
            copy_tile_to_pixmap_subrect(&mut main_pm, src_pm, rect);
        }
        self.pixmap = Some(main_pm);
        if let Some(buf) = rendered_scratch {
            self.damage_tile_buf = buf.take();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PrimBudgetState {
    Unseen,
    Charged,
    Clamped,
}

struct DamagedBudget {
    clamped: usize,
    verts: usize,
    idx: usize,
    submitted: usize,
    prim_states: Vec<PrimBudgetState>,
}

impl DamagedBudget {
    fn new(skipped: usize, max_cmds: usize) -> Self {
        Self {
            clamped: skipped,
            verts: 0,
            idx: 0,
            submitted: 0,
            prim_states: vec![PrimBudgetState::Unseen; max_cmds],
        }
    }
}

fn try_admit_prim_budget(
    prim_idx: usize,
    prim: &DrawPrimitive,
    budget: &mut DamagedBudget,
    max_verts: usize,
    max_idx: usize,
) -> Option<bool> {
    match budget.prim_states[prim_idx] {
        PrimBudgetState::Charged => Some(false),
        PrimBudgetState::Clamped => None,
        PrimBudgetState::Unseen => {
            let (est_v, est_i) = super::scene_dispatch::estimate_primitive_mesh_cost(prim);
            if budget.verts.saturating_add(est_v) > max_verts
                || budget.idx.saturating_add(est_i) > max_idx
            {
                budget.prim_states[prim_idx] = PrimBudgetState::Clamped;
                budget.clamped += 1;
                None
            } else {
                Some(true)
            }
        }
    }
}

fn scene_requires_full_redraw(primitives: &[DrawPrimitive]) -> bool {
    primitives.iter().any(|p| {
        p.uses_backdrop_blur()
            || p.push_layer_view().is_some_and(|pl| {
                pl.filter() != krui_style::CssFilterEffect::default() || pl.perspective().is_some()
            })
    })
}

fn fill_tile_clear_rgba(buf: &mut Vec<u8>, px_count: usize, clear_color: Color) {
    let sc = to_skia_color(clear_color, 1.0);
    let alpha = sc.alpha();
    let r = (sc.red() * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    let g = (sc.green() * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = (sc.blue() * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    let a = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    let pm = [r, g, b, a];
    let needed = px_count * 4;
    buf.clear();
    buf.reserve(needed);
    buf.extend(std::iter::repeat_n(pm, px_count).flatten());
}

fn copy_tile_to_pixmap_subrect(
    dst: &mut tiny_skia::Pixmap,
    src_tile: &tiny_skia::Pixmap,
    rect: DamageRect,
) {
    let dst_stride = dst.width() as usize * 4;
    let row_bytes = rect.width as usize * 4;
    let x_start = rect.x as usize * 4;
    let src_data = src_tile.data();
    let dst_data = dst.data_mut();
    for row in 0..rect.height as usize {
        let s_base = row * row_bytes;
        let d_base = (rect.y as usize + row) * dst_stride + x_start;
        dst_data[d_base..d_base + row_bytes].copy_from_slice(&src_data[s_base..s_base + row_bytes]);
    }
}

fn primitive_overlaps_damage(prim: &DrawPrimitive, dmg: DamageRect, scale: f32) -> bool {
    let vp = (dmg.right().max(1), dmg.bottom().max(1));
    let (r, tx, local_pad) = match prim.bounds_kind() {
        krui_scene::PrimBoundsKind::StyledBox {
            rect,
            transform,
            box_shadow,
            ..
        } => (rect, transform, local_box_shadow_pad(box_shadow)),
        krui_scene::PrimBoundsKind::Image { rect, transform } => (rect, transform, 0.0),
        krui_scene::PrimBoundsKind::TextGlyphs {
            origin_x,
            origin_y,
            transform,
            glyphs,
        } => {
            let Some(rect) = glyph_batch_bounds(origin_x, origin_y, glyphs, scale) else {
                return false;
            };
            (rect, transform, 0.0)
        }
        krui_scene::PrimBoundsKind::CanvasBatch {
            viewport,
            transform,
        } => (viewport, transform, 0.0),
        krui_scene::PrimBoundsKind::PushLayer { .. } | krui_scene::PrimBoundsKind::PopLayer => {
            return true;
        }
    };
    transform_padded_bounds_px(r, local_pad, tx, 2.0, vp, scale).intersects(dmg)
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
        return Err(());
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
    use krui_scene::GpuResourceLimits;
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
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: col,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: None,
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
                clip: Some(std::sync::Arc::new(krui_scene::ClipEntry::new(
                    vp, [0.0; 4],
                ))),
                opacity: 1.0,
                extras: None,
            });
            for (idx, &col) in row_colors.iter().enumerate() {
                let mut b = mk_box(12.0, 10.0 + idx as f32 * 30.0 - scroll_y, 96.0, 24.0, col);
                if let DrawPrimitive::StyledBox { clip, .. } = &mut b {
                    *clip = Some(std::sync::Arc::new(krui_scene::ClipEntry::new(
                        vp, [0.0; 4],
                    )));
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

    #[test]
    fn tile_sized_damage_reuses_small_buffer_and_matches_full_at_fractional_scale() {
        let mut s = PaintScene::new(160, 120, Color::rgb(12, 18, 28));
        s.scale_factor = 1.5;
        let round_clip = std::sync::Arc::new(krui_scene::ClipEntry::new(
            LayoutRect {
                x: 16.0,
                y: 12.0,
                width: 96.0,
                height: 72.0,
            },
            [8.0; 4],
        ));
        s.primitives
            .push(mk_box(0.0, 0.0, 160.0, 120.0, Color::rgb(12, 18, 28)));
        s.primitives.push(DrawPrimitive::PushLayer {
            bounds: LayoutRect {
                x: 16.0,
                y: 12.0,
                width: 96.0,
                height: 72.0,
            },
            clip: Some(round_clip.clone()),
            opacity: 0.75,
            extras: None,
        });
        s.primitives.push(DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 20.0,
                y: 16.0,
                width: 60.0,
                height: 40.0,
            },
            clip: Some(round_clip.clone()),
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::rgb(200, 90, 40),
            border_color: Color::rgb(255, 220, 120),
            border_width: 2.0,
            corner_radii: [0.0; 4],
            effects: None,
        });
        s.primitives.push(DrawPrimitive::PopLayer);

        let img = krui_ui_types::DecodedImage::from_rgba8(
            2,
            2,
            vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
            ],
        )
        .expect("img");
        s.primitives.push(DrawPrimitive::Image {
            rect: LayoutRect {
                x: 40.0,
                y: 30.0,
                width: 32.0,
                height: 24.0,
            },
            clip: Some(std::sync::Arc::new(krui_scene::ClipEntry::new(
                LayoutRect {
                    x: 44.0,
                    y: 32.0,
                    width: 24.0,
                    height: 18.0,
                },
                [0.0; 4],
            ))),
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            payload: std::sync::Arc::new(krui_scene::ImagePayload {
                source: krui_ui_types::ImageSource::Decoded(img),
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                border_radius: 0.0,
            }),
        });

        let mut partial = TinySkiaRenderer::new(240, 180, GpuResourceLimits::default());
        partial.render_scene(&s);
        s.primitives[2] = DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 20.0,
                y: 16.0,
                width: 60.0,
                height: 40.0,
            },
            clip: Some(round_clip),
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::rgb(40, 190, 130),
            border_color: Color::rgb(120, 255, 220),
            border_width: 2.0,
            corner_radii: [0.0; 4],
            effects: None,
        };
        let dirty = [DamageRect::new(26, 20, 98, 68)];
        let report = partial.render_scene_damaged_with_shifts_report(&s, &dirty, &[]);
        assert!(!report.did_full_redraw);
        let mut full = TinySkiaRenderer::new(240, 180, GpuResourceLimits::default());
        full.render_scene(&s);
        assert_eq!(partial.framebuffer_rgba(), full.framebuffer_rgba());

        let mut big = TinySkiaRenderer::new(1280, 720, GpuResourceLimits::default());
        let big_scene = PaintScene::new(1280, 720, Color::rgb(10, 10, 10));
        big.render_scene(&big_scene);
        let r = big.render_scene_damaged_with_shifts_report(
            &big_scene,
            &[DamageRect::new(100, 100, 16, 16)],
            &[],
        );
        assert!(!r.did_full_redraw);
        assert!(big.damage_tile_buf.capacity() <= 4 * 1024);
    }
}
