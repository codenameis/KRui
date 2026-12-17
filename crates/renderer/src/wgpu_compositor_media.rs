//! Canvas and raster/external image primitive emission helpers for `WgpuFrameResources`.

use crate::dual_atlas::AtlasPackError;
use crate::gpu_context::SharedGpuAtlas;
use crate::sdf_instance::SdfQuadInstance;
use crate::tessellate::compute_physical_scissor;
use crate::wgpu_compositor::frame_resources::{
    ActiveLayer, AuxBinding, LayerSlotKind, PassDrawItem, RecordCounters, RecordEnv,
    WgpuFrameResources,
};
use crate::wgpu_compositor_emit::pop_layer_into_parent;
use crate::wgpu_compositor_exec::{
    submit_recorded_segment_with_scissor, SegmentSubmitPhase, SubmitTarget,
};
use krui_core::ImageSource;
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color};
use std::sync::{Arc, MutexGuard};

fn reserve_canvas_budget(
    prim_clamped: bool,
    vert_len: usize,
    idx_len: usize,
    counters: &mut RecordCounters,
    limits: &krui_core::GpuResourceLimits,
) -> bool {
    let over_cap = counters.verts + vert_len > limits.max_vertices_per_frame
        || counters.indices + idx_len > limits.max_indices_per_frame;
    if prim_clamped || over_cap {
        counters.clamped += 1;
        if over_cap {
            return false;
        }
    }
    counters.verts += vert_len;
    counters.indices += idx_len;
    true
}

impl WgpuFrameResources {
    #[expect(
        clippy::too_many_arguments,
        reason = "Internal helper takes explicit parameters without wrapper struct"
    )]
    pub(crate) fn emit_canvas_batch(
        &mut self,
        target_id: usize,
        viewport: LayoutRect,
        clip_pair: (Option<LayoutRect>, f32, [f32; 4]),
        transform: Affine2,
        opacity: f32,
        commands: &Arc<[krui_core::CanvasCommand]>,
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
        free_layers: &mut Vec<usize>,
    ) {
        if opacity <= 0.0 {
            return;
        }
        if commands
            .iter()
            .any(|c| matches!(c, krui_core::CanvasCommand::PushClip { .. }))
        {
            self.emit_clipped_canvas_batch(
                target_id,
                viewport,
                clip_pair,
                transform,
                opacity,
                commands,
                env,
                initialized,
                counters,
            );
            return;
        }
        let (clip, clip_radius, _) = clip_pair;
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
            viewport,
            clip,
            clip_radius,
            env.sf.surface_scale,
            transform,
            opacity,
            logical_vp,
            env.limits,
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
            target_id,
            verts,
            indices,
            scissor,
            clip_pair,
            env,
            initialized,
            free_layers,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Internal helper takes explicit parameters without wrapper struct"
    )]
    fn emit_clipped_canvas_batch(
        &mut self,
        target_id: usize,
        viewport: LayoutRect,
        clip_pair: (Option<LayoutRect>, f32, [f32; 4]),
        transform: Affine2,
        opacity: f32,
        commands: &Arc<[krui_core::CanvasCommand]>,
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
    ) {
        if let Some(decoded) =
            self.canvas_cache
                .get_or_rasterize_clipped(commands, viewport, env.sf.surface_scale)
        {
            self.emit_image_primitive(
                target_id,
                viewport,
                [0.0, 0.0, 1.0, 1.0],
                clip_pair,
                transform,
                opacity,
                0.0,
                &ImageSource::Decoded(decoded),
                env,
                initialized,
                counters,
            );
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Internal helper takes explicit parameters without wrapper struct"
    )]
    fn push_canvas_draw(
        &mut self,
        target_id: usize,
        verts: &[crate::tessellate::GpuVertex],
        indices: &[u32],
        scissor: Option<[u32; 4]>,
        (clip, clip_radius, clip_radii): (Option<LayoutRect>, f32, [f32; 4]),
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        free_layers: &mut Vec<usize>,
    ) {
        let base_vertex = self.segment.canvas_verts.len() as i32;
        let idx_start = self.segment.canvas_indices.len() as u32;
        self.segment.canvas_verts.extend_from_slice(verts);
        self.segment.canvas_indices.extend_from_slice(indices);
        let idx_end = self.segment.canvas_indices.len() as u32;
        let max_r = clip_radii.into_iter().fold(clip_radius, f32::max);
        let need_rounded = match clip {
            Some(clip_rect) if (max_r * env.sf.surface_scale) > 0.5 => {
                let radii = if clip_radii.into_iter().any(|r| r > 0.0) {
                    clip_radii
                } else {
                    [clip_radius; 4]
                };
                verts_touch_rounded_corners(
                    verts,
                    indices,
                    clip_rect,
                    radii,
                    (env.sf.surface_scale, env.sf.phys_w, env.sf.phys_h),
                )
            }
            _ => false,
        };
        let rounded_layer = need_rounded.then(|| free_layers.pop()).flatten();
        let draw_tid = match rounded_layer {
            Some(pool_idx) => {
                initialized[1 + pool_idx] = false;
                1 + pool_idx
            }
            None => target_id,
        };
        let items = self
            .segment
            .ensure_draw_pass(draw_tid, initialized, env.clear_color);
        items.push(PassDrawItem::Canvas {
            index_range: idx_start..idx_end,
            base_vertex,
            scissor,
        });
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
                drawn_bounds: Some([0.0, 0.0, env.sf.phys_w, env.sf.phys_h]),
            };
            pop_layer_into_parent(&mut self.segment, &layer, target_id, env, initialized);
            free_layers.push(pool_idx);
        }
    }
}

fn verts_touch_rounded_corners(
    verts: &[crate::tessellate::GpuVertex],
    indices: &[u32],
    clip: LayoutRect,
    radii: [f32; 4],
    (surface_scale, phys_w, phys_h): (f32, f32, f32),
) -> bool {
    if verts.is_empty() || indices.len() < 3 {
        return false;
    }
    let scale = surface_scale.max(1.0);
    let lw = (phys_w / scale).max(1.0);
    let lh = (phys_h / scale).max(1.0);
    let eps = 1.5 / scale;
    let (x0, y0, x1, y1) = (clip.x, clip.y, clip.x + clip.width, clip.y + clip.height);
    let raw = [
        (
            radii[0],
            x0 - eps,
            x0 + radii[0] + eps,
            y0 - eps,
            y0 + radii[0] + eps,
        ),
        (
            radii[1],
            x1 - radii[1] - eps,
            x1 + eps,
            y0 - eps,
            y0 + radii[1] + eps,
        ),
        (
            radii[2],
            x1 - radii[2] - eps,
            x1 + eps,
            y1 - radii[2] - eps,
            y1 + eps,
        ),
        (
            radii[3],
            x0 - eps,
            x0 + radii[3] + eps,
            y1 - radii[3] - eps,
            y1 + eps,
        ),
    ];
    let mut ndc = [[0.0_f32; 4]; 4];
    let mut n = 0_usize;
    for (r, cx0, cx1, cy0, cy1) in raw {
        if r * scale > 0.5 {
            ndc[n] = [
                (cx0 / lw) * 2.0 - 1.0,
                (cx1 / lw) * 2.0 - 1.0,
                1.0 - (cy1 / lh) * 2.0,
                1.0 - (cy0 / lh) * 2.0,
            ];
            n += 1;
        }
    }
    if n == 0 {
        return false;
    }
    let active = &ndc[..n];
    indices.as_chunks::<3>().0.iter().any(|tri| {
        let (Some(a), Some(b), Some(c)) = (
            verts.get(tri[0] as usize),
            verts.get(tri[1] as usize),
            verts.get(tri[2] as usize),
        ) else {
            return false;
        };
        let tmin_x = a.position[0].min(b.position[0]).min(c.position[0]);
        let tmax_x = a.position[0].max(b.position[0]).max(c.position[0]);
        let tmin_y = a.position[1].min(b.position[1]).min(c.position[1]);
        let tmax_y = a.position[1].max(b.position[1]).max(c.position[1]);
        active.iter().any(|&[nx0, nx1, ny0, ny1]| {
            tmax_x >= nx0 && tmin_x <= nx1 && tmax_y >= ny0 && tmin_y <= ny1
        })
    })
}

impl WgpuFrameResources {
    #[expect(
        clippy::too_many_arguments,
        reason = "Internal helper takes explicit parameters without wrapper struct"
    )]
    pub(crate) fn emit_image_primitive(
        &mut self,
        target_id: usize,
        rect: LayoutRect,
        uv_rect: [f32; 4],
        (clip, clip_radius, clip_radii): (Option<LayoutRect>, f32, [f32; 4]),
        transform: Affine2,
        opacity: f32,
        border_radius: f32,
        source: &ImageSource,
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
    ) {
        if !counters.try_reserve(4, 6, &env.limits) {
            return;
        }
        let is_premul = matches!(source, ImageSource::Decoded(_));
        let Some(inst) = SdfQuadInstance::image_quad(
            rect,
            uv_rect,
            clip,
            clip_radius,
            clip_radii,
            transform,
            opacity,
            border_radius,
            is_premul,
            env.sf,
        ) else {
            return;
        };
        let aux_bg = match source {
            ImageSource::Decoded(img) => Some(env.ctx.resolve_image_aux_bg(img)),
            ImageSource::External { id, .. } => env.ctx.resolve_external_aux_bg(*id),
        };
        let Some(bg) = aux_bg else {
            return;
        };
        let aux_idx = self.segment.intern_aux_bg(bg);
        self.segment.push_sdf(
            target_id,
            initialized,
            env.clear_color,
            inst,
            AuxBinding::Custom(aux_idx),
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Internal helper takes explicit glyph emission parameters without wrapper structs"
    )]
    pub(crate) fn emit_text_glyphs(
        &mut self,
        target_id: usize,
        origin: (f32, f32),
        (clip, clip_radius, clip_radii): (Option<LayoutRect>, f32, [f32; 4]),
        transform: Affine2,
        opacity: f32,
        color: Color,
        glyphs: &[krui_text::RasterizedGlyph],
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
    ) {
        if opacity <= 0.0 || glyphs.is_empty() {
            return;
        }
        let mut atlas_guard = Some(crate::gpu_context::lock_unpoisoned(&env.ctx.atlas));
        for g in glyphs {
            if !counters.try_reserve(4, 6, &env.limits) {
                break;
            }
            let (is_color, raw): (bool, &[u8]) = match &g.color_rgba {
                Some(rgba) => (true, rgba.as_ref()),
                None => (false, g.alpha_mask.as_ref()),
            };
            let Some(slot) = self.pack_glyph_with_guard(
                &mut atlas_guard,
                (g.cache_key, g.width, g.height, is_color, raw),
                env,
            ) else {
                continue;
            };
            if let Some(inst) = SdfQuadInstance::glyph(
                g,
                slot,
                origin,
                clip,
                clip_radius,
                clip_radii,
                transform,
                opacity,
                color,
                env.sf,
            ) {
                self.segment.push_sdf(
                    target_id,
                    initialized,
                    env.clear_color,
                    inst,
                    AuxBinding::Dummy,
                );
            }
        }
    }

    fn pack_glyph_with_guard<'a>(
        &mut self,
        atlas_guard: &mut Option<MutexGuard<'a, SharedGpuAtlas>>,
        (cache_key, w, h, is_color, raw): (u64, u32, u32, bool, &[u8]),
        env: &RecordEnv<'a>,
    ) -> Option<crate::dual_atlas::GlyphSlot> {
        let first_try = atlas_guard
            .get_or_insert_with(|| crate::gpu_context::lock_unpoisoned(&env.ctx.atlas))
            .packer
            .try_pack_glyph(cache_key, w, h, is_color, raw);
        match first_try {
            Ok(slot) => Some(slot),
            Err(AtlasPackError::InvalidOrOversized) => None,
            Err(AtlasPackError::AllLayersFull) => {
                drop(atlas_guard.take());
                submit_recorded_segment_with_scissor(
                    self,
                    env.ctx,
                    SubmitTarget {
                        view: env.out_view,
                        format: env.out_format,
                        vp_size: env.vp_size,
                    },
                    env.use_swapchain_scene,
                    SegmentSubmitPhase::Intermediate,
                    env.root_scissor,
                );
                self.segment.clear();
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
