//! Glyph atlas packing and `TextGlyphs` emission helpers split from `wgpu_compositor_media.rs`.

use super::{MediaClip, TextGlyphDraw};
use crate::dual_atlas::AtlasPackError;
use crate::gpu_context::SharedGpuAtlas;
use crate::lean_instance::{LeanEncodeResult, LeanQuadInstance};
use crate::sdf_instance::SdfQuadInstance;
use crate::wgpu_compositor::frame_resources::{
    ActiveLayer, AuxBinding, RecordCounters, RecordEnv, WgpuFrameResources,
};
use crate::wgpu_compositor_exec::{
    submit_recorded_segment_with_pending_scroll, SegmentSubmitPhase, SubmitTarget,
};
use std::sync::MutexGuard;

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

impl WgpuFrameResources {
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
        for g in draw.glyphs {
            if g.width == 0 || g.height == 0 {
                continue;
            }
            if !counters.try_reserve(4, 6, &env.limits) {
                break;
            }
            let Some(slot) =
                self.resolve_or_pack_glyph(&mut atlas_guard, g, env, layer_stack, start_cursors)
            else {
                continue;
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
        g: &krui_text::RasterizedGlyph,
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
                    crate::sdf_instance_aux::GlyphQuadSpec {
                        g,
                        slot,
                        origin,
                        clip,
                        clip_radius,
                        clip_radii_raw: clip_radii,
                        transform,
                        opacity,
                        default_color: color,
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
        g: &krui_text::RasterizedGlyph,
        env: &RecordEnv<'a>,
        layer_stack: &mut [ActiveLayer],
        start_cursors: &mut (usize, usize, usize),
    ) -> Option<crate::dual_atlas::GlyphSlot> {
        let cached_slot = atlas_guard
            .get_or_insert_with(|| crate::gpu_context::lock_unpoisoned(&env.ctx.atlas))
            .packer
            .lookup_cached_slot(g.cache_key, g.is_color);
        if let Some(hit) = cached_slot {
            return Some(hit);
        }
        if g.alpha_mask.is_empty() && g.color_rgba.is_none() {
            drop(atlas_guard.take());
            let decoded = krui_text::rasterize_deferred_glyph(g)?;
            let (is_color, raw): (bool, &[u8]) = match &decoded.color_rgba {
                Some(rgba) => (true, rgba.as_ref()),
                None => (false, decoded.alpha_mask.as_ref()),
            };
            self.pack_glyph_with_guard(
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
            )
        } else {
            let (is_color, raw): (bool, &[u8]) = match &g.color_rgba {
                Some(rgba) => (true, rgba.as_ref()),
                None => (false, g.alpha_mask.as_ref()),
            };
            self.pack_glyph_with_guard(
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
            )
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
                crate::wgpu_compositor::frame_resources::accumulate_active_layer_bounds(
                    layer_stack,
                    &self.segment,
                    *start_cursors,
                    env,
                );
                submit_recorded_segment_with_pending_scroll(
                    self,
                    env.ctx,
                    SubmitTarget {
                        view: env.out_view,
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
