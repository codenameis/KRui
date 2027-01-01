//! Canvas and raster/external image primitive emission helpers for `WgpuFrameResources`.

mod clip_geom;
use self::clip_geom::canvas_needs_rounded_layer;

use crate::dual_atlas::AtlasPackError;
use crate::gpu_context::SharedGpuAtlas;
use crate::lean_instance::{LeanEncodeResult, LeanQuadInstance};
use crate::sdf_instance::SdfQuadInstance;
use crate::tessellate::compute_physical_scissor;
use crate::tessellate_vertex::GpuVertex;
use crate::wgpu_compositor_effects::pop_layer_into_parent;
use crate::wgpu_compositor_exec::{
    SegmentSubmitPhase, SubmitTarget, submit_recorded_segment_with_pending_scroll,
};
use crate::wgpu_frame_resources::{
    ActiveLayer, AuxBinding, LayerSlotKind, PassDrawItem, RecordCounters, RecordEnv,
    WgpuFrameResources, accumulate_active_layer_bounds,
};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color};
use krui_ui_types::ImageSource;
use std::sync::{Arc, MutexGuard};

fn reserve_canvas_budget(
    prim_clamped: bool,
    vert_len: usize,
    idx_len: usize,
    counters: &mut RecordCounters,
    limits: &krui_scene::GpuResourceLimits,
) -> bool {
    if counters.bypass_budget {
        return true;
    }
    let ok = counters.try_reserve(vert_len, idx_len, limits);
    if ok && prim_clamped {
        counters.clamped += 1;
    }
    ok
}

#[derive(Clone, Copy)]
pub(crate) struct MediaClip {
    pub(crate) rect: Option<LayoutRect>,
    pub(crate) radius: f32,
    pub(crate) radii: [f32; 4],
}

pub(crate) struct CanvasBatchDraw<'a> {
    pub(crate) target_id: usize,
    pub(crate) viewport: LayoutRect,
    pub(crate) clip: MediaClip,
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
    pub(crate) commands: &'a Arc<[krui_ui_types::CanvasCommand]>,
}

pub(crate) struct ImageQuadDraw<'a> {
    pub(crate) rect: LayoutRect,
    pub(crate) uv_rect: [f32; 4],
    pub(crate) clip: MediaClip,
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
    pub(crate) border_radius: f32,
    pub(crate) source: &'a ImageSource,
}

pub(crate) struct TextGlyphDraw<'a> {
    pub(crate) origin: (f32, f32),
    pub(crate) clip: MediaClip,
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
    pub(crate) color: Color,
    pub(crate) glyphs: &'a [krui_scene::PositionedGlyph],
    pub(crate) glyph_source: Option<&'a dyn krui_scene::DeferredGlyphSource>,
}

struct CanvasMeshDraw<'a> {
    target_id: usize,
    verts: &'a [GpuVertex],
    indices: &'a [u32],
    scissor: Option<[u32; 4]>,
    clip: MediaClip,
}

struct GlyphPackInput<'a> {
    cache_key: u64,
    w: u32,
    h: u32,
    is_color: bool,
    raw: &'a [u8],
}

pub(crate) struct GlyphEmitCtx<'a, 'b> {
    pub(crate) env: &'a RecordEnv<'b>,
    pub(crate) initialized: &'a mut [bool],
    pub(crate) counters: &'a mut RecordCounters,
    pub(crate) layer_stack: &'a mut [ActiveLayer],
    pub(crate) start_cursors: &'a mut (usize, usize, usize),
}

struct GlyphQuadTarget<'a, 'b> {
    target_id: usize,
    initialized: &'a mut [bool],
    env: &'a RecordEnv<'b>,
}

enum PackGlyphOutcome {
    Ready(crate::dual_atlas::GlyphSlot),
    Pending,
    Missing,
}

impl WgpuFrameResources {
    pub(crate) fn emit_canvas_batch(
        &mut self,
        draw: CanvasBatchDraw<'_>,
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
        free_layers: &mut Vec<usize>,
    ) {
        let CanvasBatchDraw {
            target_id,
            viewport,
            clip: clip_spec,
            transform,
            opacity,
            commands,
        } = draw;
        if opacity <= 0.0 {
            return;
        }
        if commands
            .iter()
            .any(krui_ui_types::CanvasCommand::is_push_clip)
        {
            self.emit_clipped_canvas_batch(target_id, draw, env, initialized, counters);
            return;
        }
        let MediaClip { rect: clip, .. } = clip_spec;
        let (vw, vh) = env.vp_size;
        let Some(scissor) = compute_physical_scissor(clip, env.sf.surface_scale, vw, vh) else {
            return;
        };
        let logical_vp = (
            env.sf.phys_w / env.sf.surface_scale,
            env.sf.phys_h / env.sf.surface_scale,
        );
        let cached = self.canvas_cache.get_or_tessellate(
            commands,
            crate::canvas_cache::CanvasTessellateSpec {
                viewport,
                surface_scale: env.sf.surface_scale,
                transform,
                opacity,
                logical_vp,
                limits: env.limits,
            },
        );
        let (verts, indices, prim_clamped) = cached.as_ref();
        if !reserve_canvas_budget(
            *prim_clamped,
            verts.len(),
            indices.len(),
            counters,
            &env.limits,
        ) || verts.is_empty()
            || indices.is_empty()
        {
            return;
        }
        self.push_canvas_draw(
            CanvasMeshDraw {
                target_id,
                verts,
                indices,
                scissor,
                clip: clip_spec,
            },
            env,
            (initialized, counters),
            free_layers,
        );
    }

    fn emit_clipped_canvas_batch(
        &mut self,
        target_id: usize,
        draw: CanvasBatchDraw<'_>,
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
    ) {
        let tx = draw.transform;
        let tx_scale = tx.a.hypot(tx.b).max(tx.c.hypot(tx.d));
        let eff_scale = if tx_scale.is_finite() && tx_scale > 0.0 {
            (env.sf.surface_scale * tx_scale).clamp(0.25, 16.0)
        } else {
            env.sf.surface_scale
        };
        if let Some(decoded) =
            self.canvas_cache
                .get_or_rasterize_clipped(draw.commands, draw.viewport, eff_scale)
        {
            self.emit_image_primitive(
                target_id,
                ImageQuadDraw {
                    rect: draw.viewport,
                    uv_rect: [0.0, 0.0, 1.0, 1.0],
                    clip: draw.clip,
                    transform: draw.transform,
                    opacity: draw.opacity,
                    border_radius: 0.0,
                    source: &ImageSource::Decoded(decoded),
                },
                env,
                initialized,
                counters,
            );
        }
    }

    fn push_canvas_draw(
        &mut self,
        mesh: CanvasMeshDraw<'_>,
        env: &RecordEnv<'_>,
        (initialized, counters): (&mut [bool], &mut RecordCounters),
        free_layers: &mut Vec<usize>,
    ) {
        let CanvasMeshDraw {
            target_id,
            verts,
            indices,
            scissor,
            clip:
                MediaClip {
                    rect: clip,
                    radius: clip_radius,
                    radii: clip_radii,
                },
        } = mesh;
        let need_rounded =
            canvas_needs_rounded_layer(verts, indices, clip, (clip_radius, clip_radii), env);
        let rounded_layer = need_rounded.then(|| free_layers.pop()).flatten();
        let draw_tid = match rounded_layer {
            Some(pool_idx) => {
                initialized[1 + pool_idx] = false;
                1 + pool_idx
            }
            None => target_id,
        };
        let Some(canvas_scissor) =
            resolve_canvas_scissor(scissor, env.root_scissor, draw_tid, env.use_swapchain_scene)
        else {
            free_layers.extend(rounded_layer);
            return;
        };
        let has_pass = self
            .segment
            .ensure_draw_pass(draw_tid, initialized, env.clear_color, env.root_scissor)
            .is_some();
        if !has_pass {
            free_layers.extend(rounded_layer);
            return;
        }
        let base_vertex = self.segment.canvas_verts.len() as i32;
        let idx_start = self.segment.canvas_indices.len() as u32;
        self.segment.canvas_verts.extend_from_slice(verts);
        self.segment.canvas_indices.extend_from_slice(indices);
        let idx_end = self.segment.canvas_indices.len() as u32;
        if let Some(items) =
            self.segment
                .ensure_draw_pass(draw_tid, initialized, env.clear_color, env.root_scissor)
        {
            items.push(PassDrawItem::Canvas {
                index_range: idx_start..idx_end,
                base_vertex,
                scissor: canvas_scissor,
            });
        }
        if let Some(pool_idx) = rounded_layer {
            let layer = ActiveLayer {
                kind: LayerSlotKind::Offscreen(pool_idx),
                clip,
                clip_radius,
                clip_radii,
                local_clip: None,
                clip_path: None,
                perspective: None,
                opacity: 1.0,
                filter: krui_style::CssFilterEffect::IDENTITY,
                drawn_bounds: Some(match clip {
                    Some(c) => {
                        let r = crate::damage_expand::transform_padded_bounds_px(
                            c,
                            0.0,
                            Affine2::IDENTITY,
                            1.0,
                            env.vp_size,
                            env.sf.surface_scale,
                        );
                        [
                            r.x as f32,
                            r.y as f32,
                            r.x.saturating_add(r.width) as f32,
                            r.y.saturating_add(r.height) as f32,
                        ]
                    }
                    None => [0.0, 0.0, env.sf.phys_w, env.sf.phys_h],
                }),
            };
            pop_layer_into_parent(
                &mut self.segment,
                &layer,
                target_id,
                env,
                (initialized, counters),
            );
            free_layers.push(pool_idx);
        }
    }

    pub(crate) fn emit_image_primitive(
        &mut self,
        target_id: usize,
        draw: ImageQuadDraw<'_>,
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
    ) {
        let ImageQuadDraw {
            rect,
            uv_rect,
            clip:
                MediaClip {
                    rect: clip,
                    radius: clip_radius,
                    radii: clip_radii,
                },
            transform,
            opacity,
            border_radius,
            source,
        } = draw;
        if !counters.try_reserve(4, 6, &env.limits) {
            return;
        }
        let is_premul = matches!(source, ImageSource::Decoded(_));
        let (bg, eff_uv) = match source {
            ImageSource::Decoded(img) => {
                let desired_dim = crate::image_cache::compute_desired_image_upload_dim(
                    rect,
                    uv_rect,
                    transform,
                    env.sf.surface_scale,
                );
                (env.ctx.resolve_image_aux_bg(img, desired_dim), uv_rect)
            }
            ImageSource::External { id, .. } => {
                let Some((bg, ext_uv)) = env.ctx.resolve_external_aux_bg(*id) else {
                    return;
                };
                (bg, compose_sub_uv(uv_rect, ext_uv))
            }
        };
        if !eff_uv.iter().all(|v| v.is_finite()) {
            return;
        }
        let Some(inst) = SdfQuadInstance::image_quad(
            crate::sdf_instance_layers::ImageQuadSpec {
                rect,
                uv_rect: eff_uv,
                clip,
                clip_radius,
                clip_radii,
                transform,
                opacity,
                border_radius,
                is_premultiplied: is_premul,
            },
            env.sf,
        ) else {
            return;
        };
        let aux_idx = self.segment.intern_aux_bg(bg);
        self.segment.push_sdf(
            target_id,
            initialized,
            (env.clear_color, env.root_scissor),
            inst,
            AuxBinding::Custom(aux_idx),
        );
    }

    pub(crate) fn emit_text_glyphs(
        &mut self,
        target_id: usize,
        draw: TextGlyphDraw<'_>,
        ctx: GlyphEmitCtx<'_, '_>,
    ) {
        let GlyphEmitCtx {
            env,
            initialized,
            counters,
            layer_stack,
            start_cursors,
        } = ctx;
        if draw.opacity <= 0.0 || draw.glyphs.is_empty() {
            return;
        }
        let mut atlas_guard = Some(crate::gpu_context::lock_unpoisoned(&env.ctx.atlas));
        let mut run_marked_pending = false;
        for (glyph_idx, g) in draw.glyphs.iter().enumerate() {
            if g.width == 0 || g.height == 0 {
                continue;
            }
            if !counters.try_reserve(4, 6, &env.limits) {
                break;
            }
            let slot = match self.resolve_or_pack_glyph(
                &mut atlas_guard,
                (glyph_idx, g, draw.glyph_source),
                env,
                layer_stack,
                start_cursors,
            ) {
                PackGlyphOutcome::Ready(s) => s,
                PackGlyphOutcome::Pending => {
                    if !run_marked_pending {
                        run_marked_pending = true;
                        let rect =
                            compute_glyph_damage_rect(&draw, layer_stack, env.sf, env.vp_size);
                        crate::accumulate_pending_damage(&mut self.pending_glyph_damage, rect);
                    }
                    continue;
                }
                PackGlyphOutcome::Missing => continue,
            };
            self.push_glyph_quad(
                GlyphQuadTarget {
                    target_id,
                    initialized,
                    env,
                },
                g,
                slot,
                &draw,
            );
        }
    }

    fn push_glyph_quad(
        &mut self,
        target: GlyphQuadTarget<'_, '_>,
        g: &krui_scene::PositionedGlyph,
        slot: crate::dual_atlas::GlyphSlot,
        draw: &TextGlyphDraw<'_>,
    ) {
        let GlyphQuadTarget {
            target_id,
            initialized,
            env,
        } = target;
        let TextGlyphDraw {
            origin,
            clip:
                MediaClip {
                    rect: clip,
                    radius: clip_radius,
                    radii: clip_radii,
                },
            transform,
            opacity,
            color,
            ..
        } = *draw;
        let skip_glyph_gamma = env.out_format.has_srgb_suffix();
        match LeanQuadInstance::try_from_glyph(
            g,
            slot,
            crate::lean_instance::LeanGlyphQuadArgs {
                origin,
                clip,
                clip_radius,
                clip_radii_raw: clip_radii,
                transform,
                opacity,
                default_color: color,
                sf: env.sf,
                skip_glyph_gamma,
            },
        ) {
            LeanEncodeResult::Lean(li) => {
                self.segment.push_lean(
                    target_id,
                    initialized,
                    env.clear_color,
                    env.root_scissor,
                    li,
                );
            }
            LeanEncodeResult::Empty => {}
            LeanEncodeResult::Fallback => {
                if let Some(inst) = SdfQuadInstance::glyph(
                    crate::sdf_instance_layers::GlyphQuadSpec {
                        g,
                        slot,
                        origin,
                        clip,
                        clip_radius,
                        clip_radii_raw: clip_radii,
                        transform,
                        opacity,
                        default_color: color,
                        skip_glyph_gamma,
                    },
                    env.sf,
                ) {
                    self.segment.push_sdf(
                        target_id,
                        initialized,
                        (env.clear_color, env.root_scissor),
                        inst,
                        AuxBinding::Dummy,
                    );
                }
            }
        }
    }

    fn resolve_or_pack_glyph<'a>(
        &mut self,
        atlas_guard: &mut Option<MutexGuard<'a, SharedGpuAtlas>>,
        (glyph_idx, g, glyph_source): (
            usize,
            &krui_scene::PositionedGlyph,
            Option<&dyn krui_scene::DeferredGlyphSource>,
        ),
        env: &RecordEnv<'a>,
        layer_stack: &mut [ActiveLayer],
        start_cursors: &mut (usize, usize, usize),
    ) -> PackGlyphOutcome {
        let cached_slot = atlas_guard
            .get_or_insert_with(|| crate::gpu_context::lock_unpoisoned(&env.ctx.atlas))
            .packer
            .lookup_cached_slot(g.cache_key, g.is_color);
        if let Some(hit) = cached_slot {
            return PackGlyphOutcome::Ready(hit);
        }
        drop(atlas_guard.take());
        let Some(src) = glyph_source else {
            return PackGlyphOutcome::Missing;
        };
        if self.glyphs_rastered_this_frame >= self.glyph_raster_budget {
            self.pending_glyphs = true;
            return PackGlyphOutcome::Pending;
        }
        let decoded = match src.resolve_glyph(glyph_idx, g.cache_key) {
            krui_scene::GlyphResolve::Ready(b) => b,
            krui_scene::GlyphResolve::Pending => {
                self.pending_glyphs = true;
                return PackGlyphOutcome::Pending;
            }
            krui_scene::GlyphResolve::Missing => return PackGlyphOutcome::Missing,
        };
        self.glyphs_rastered_this_frame = self.glyphs_rastered_this_frame.saturating_add(1);
        crate::hot_path_counters::record_glyph_raster();
        // [Domain Why]: Reject bitmaps whose color channel shape disagrees with g.is_color so
        // lookup_cached_slot and try_pack_glyph never target opposite atlas arrays.
        let (is_color, raw): (bool, &[u8]) = match (g.is_color, &decoded.color_rgba) {
            (true, Some(rgba)) => (true, rgba.as_ref()),
            (false, None) => (false, decoded.alpha_mask.as_ref()),
            _ => return PackGlyphOutcome::Missing,
        };
        match self.pack_glyph_with_guard(
            atlas_guard,
            GlyphPackInput {
                cache_key: g.cache_key,
                w: g.width,
                h: g.height,
                is_color,
                raw,
            },
            env,
            layer_stack,
            start_cursors,
        ) {
            Some(slot) => PackGlyphOutcome::Ready(slot),
            None => PackGlyphOutcome::Missing,
        }
    }

    fn pack_glyph_with_guard<'a>(
        &mut self,
        atlas_guard: &mut Option<MutexGuard<'a, SharedGpuAtlas>>,
        glyph: GlyphPackInput<'_>,
        env: &RecordEnv<'a>,
        layer_stack: &mut [ActiveLayer],
        start_cursors: &mut (usize, usize, usize),
    ) -> Option<crate::dual_atlas::GlyphSlot> {
        let GlyphPackInput {
            cache_key,
            w,
            h,
            is_color,
            raw,
        } = glyph;
        let first_try = atlas_guard
            .get_or_insert_with(|| crate::gpu_context::lock_unpoisoned(&env.ctx.atlas))
            .packer
            .try_pack_glyph(cache_key, w, h, is_color, raw);
        match first_try {
            Ok(slot) => Some(slot),
            Err(AtlasPackError::InvalidOrOversized) => None,
            Err(AtlasPackError::AllLayersFull) => {
                drop(atlas_guard.take());
                accumulate_active_layer_bounds(layer_stack, &self.segment, *start_cursors, env);
                submit_recorded_segment_with_pending_scroll(
                    self,
                    env.ctx,
                    SubmitTarget {
                        view: env.out_view,
                        view_cache_key: None,
                        format: env.out_format,
                        vp_size: env.vp_size,
                        sampleable: env.out_is_sampleable,
                    },
                    env.use_swapchain_scene,
                    SegmentSubmitPhase::Intermediate,
                    env.pending_scroll,
                );
                self.segment.clear();
                *start_cursors = (0, 0, 0);
                let mut next_guard = crate::gpu_context::lock_unpoisoned(&env.ctx.atlas);
                let _ = next_guard.packer.evict_oldest_page(is_color);
                let retry = next_guard
                    .packer
                    .try_pack_glyph(cache_key, w, h, is_color, raw)
                    .ok();
                *atlas_guard = Some(next_guard);
                retry
            }
        }
    }
}

pub(crate) fn compute_glyph_damage_rect(
    draw: &TextGlyphDraw<'_>,
    layer_stack: &[ActiveLayer],
    sf: crate::sdf_instance::SurfaceFrameTransform,
    vp_size: (u32, u32),
) -> krui_ui_types::DamageRect {
    if layer_stack
        .iter()
        .any(|l| l.perspective.is_some() || !l.filter.is_identity())
    {
        return krui_ui_types::DamageRect::new(0, 0, vp_size.0, vp_size.1);
    }
    let Some(local_rect) = crate::damage_expand::glyph_batch_bounds(
        draw.origin.0,
        draw.origin.1,
        draw.glyphs,
        sf.glyph_raster_scale,
    ) else {
        return krui_ui_types::DamageRect::new(0, 0, 0, 0);
    };
    let px = crate::damage_expand::transform_padded_bounds_px(
        local_rect,
        0.0,
        draw.transform,
        2.0,
        vp_size,
        sf.surface_scale,
    );
    let clamped = match draw.clip.rect {
        Some(c) => {
            let clip_px = crate::damage_expand::transform_padded_bounds_px(
                c,
                0.0,
                Affine2::IDENTITY,
                1.0,
                vp_size,
                sf.surface_scale,
            );
            let x0 = px.x.max(clip_px.x);
            let y0 = px.y.max(clip_px.y);
            let x1 =
                px.x.saturating_add(px.width)
                    .min(clip_px.x.saturating_add(clip_px.width));
            let y1 =
                px.y.saturating_add(px.height)
                    .min(clip_px.y.saturating_add(clip_px.height));
            krui_ui_types::DamageRect::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
        }
        None => px,
    };
    clamped.clamp_to(vp_size.0, vp_size.1)
}

#[inline]
fn compose_sub_uv(local: [f32; 4], outer: [f32; 4]) -> [f32; 4] {
    let ow = outer[2] - outer[0];
    let oh = outer[3] - outer[1];
    [
        outer[0] + local[0] * ow,
        outer[1] + local[1] * oh,
        outer[0] + local[2] * ow,
        outer[1] + local[3] * oh,
    ]
}

#[inline]
fn resolve_canvas_scissor(
    scissor: Option<[u32; 4]>,
    root_scissor: Option<[u32; 4]>,
    draw_tid: usize,
    use_swapchain_scene: bool,
) -> Option<Option<[u32; 4]>> {
    if draw_tid == 0 && !use_swapchain_scene {
        crate::wgpu_frame_resources::intersect_opt_scissors(scissor, root_scissor)
    } else {
        Some(scissor)
    }
}

#[cfg(test)]
mod tests {
    use super::{compose_sub_uv, reserve_canvas_budget, resolve_canvas_scissor};
    use crate::wgpu_frame_resources::RecordCounters;

    #[test]
    fn reserve_canvas_budget_respects_bypass_and_counts_clamped_once() {
        let limits = krui_scene::GpuResourceLimits {
            max_vertices_per_frame: 600,
            max_indices_per_frame: 900,
            ..krui_scene::GpuResourceLimits::default()
        };
        let mut c = RecordCounters {
            clamped: 0,
            verts: 0,
            indices: 0,
            bypass_budget: false,
        };
        assert!(reserve_canvas_budget(false, 400, 600, &mut c, &limits));
        assert_eq!((c.verts, c.indices, c.clamped), (400, 600, 0));

        assert!(!reserve_canvas_budget(false, 400, 600, &mut c, &limits));
        assert_eq!((c.verts, c.indices, c.clamped), (400, 600, 1));

        c.bypass_budget = true;
        assert!(reserve_canvas_budget(true, 400, 600, &mut c, &limits));
        assert_eq!((c.verts, c.indices, c.clamped), (400, 600, 1));

        let mut fresh = RecordCounters {
            clamped: 0,
            verts: 0,
            indices: 0,
            bypass_budget: false,
        };
        assert!(reserve_canvas_budget(true, 100, 150, &mut fresh, &limits));
        assert_eq!((fresh.verts, fresh.indices, fresh.clamped), (100, 150, 1));
        assert!(!reserve_canvas_budget(true, 700, 1000, &mut fresh, &limits));
        assert_eq!((fresh.verts, fresh.indices, fresh.clamped), (100, 150, 2));
    }

    #[test]
    fn resolve_canvas_scissor_preserves_css_clip_on_offscreen_and_swapchain_scene() {
        let css_clip = Some([10, 20, 30, 40]);
        let damage = Some([25, 20, 100, 100]);
        assert_eq!(
            resolve_canvas_scissor(css_clip, damage, 0, false),
            Some(Some([25, 20, 15, 40]))
        );
        assert_eq!(
            resolve_canvas_scissor(css_clip, Some([200, 200, 10, 10]), 0, false),
            None
        );
        assert_eq!(
            resolve_canvas_scissor(css_clip, damage, 0, true),
            Some(css_clip)
        );
        assert_eq!(
            resolve_canvas_scissor(css_clip, damage, 1, false),
            Some(css_clip)
        );
    }

    #[test]
    fn compose_sub_uv_crops_local_uv_inside_over_allocated_external_rect() {
        let out = compose_sub_uv([0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 0.6875, 0.5]);
        assert_eq!(out, [0.0, 0.0, 0.6875, 0.5]);
        let sub = compose_sub_uv([0.25, 0.5, 0.75, 1.0], [0.0, 0.0, 0.8, 0.4]);
        assert!((sub[0] - 0.2).abs() < 1e-6);
        assert!((sub[1] - 0.2).abs() < 1e-6);
        assert!((sub[2] - 0.6).abs() < 1e-6);
        assert!((sub[3] - 0.4).abs() < 1e-6);
    }
}
