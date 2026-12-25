//! Primitive emission helpers (`StyledBox`, `TextGlyphs`, `CanvasBatch`) for `WgpuFrameResources`.

use crate::blur_pass::{plan_dual_kawase_steps, DualKawasePlanRequest};
use crate::sdf_instance::{BoxInstanceSpec, SdfQuadInstance};
use crate::wgpu_compositor::frame_resources::{
    accumulate_active_layer_bounds, ActiveLayer, AuxBinding, EncoderSegment, LayerSlotKind,
    RecordCounters, RecordEnv, SegmentOp, WgpuFrameResources,
};
use crate::wgpu_compositor_wave4::pop_layer_into_parent;
use krui_core::DrawPrimitive;
use krui_style::BoxShadow;

struct PrimRecordCtx<'a, 'b> {
    active_tid: usize,
    inline_opacity: f32,
    env: &'a RecordEnv<'b>,
    initialized: &'a mut [bool],
    counters: &'a mut RecordCounters,
    free_layers: &'a mut Vec<usize>,
    layer_stack: &'a mut [ActiveLayer],
    start_cursors: &'a mut (usize, usize, usize),
}

impl WgpuFrameResources {
    pub(crate) fn record_primitives(
        &mut self,
        primitives: &[DrawPrimitive],
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
    ) {
        let mut layers = LayerRecordState {
            stack: Vec::new(),
            free_layers: (0..self.layer_pool.layers.len()).rev().collect(),
            inline_opacity: 1.0_f32,
        };
        for prim in primitives {
            if handle_layer_op(&mut self.segment, prim, &mut layers, env, initialized) {
                continue;
            }
            let mut start_cursors = (
                self.segment.lean_instances.len(),
                self.segment.effects_instances.len(),
                self.segment.canvas_verts.len(),
            );
            let active_tid = active_offscreen_tid(&layers.stack);
            self.record_draw_primitive(
                prim,
                &mut PrimRecordCtx {
                    active_tid,
                    inline_opacity: layers.inline_opacity,
                    env,
                    initialized,
                    counters,
                    free_layers: &mut layers.free_layers,
                    layer_stack: &mut layers.stack,
                    start_cursors: &mut start_cursors,
                },
            );
            accumulate_active_layer_bounds(&mut layers.stack, &self.segment, start_cursors, env);
        }
        while let Some(popped) = layers.stack.pop() {
            let parent_tid = active_offscreen_tid(&layers.stack);
            pop_layer_into_parent(&mut self.segment, &popped, parent_tid, env, initialized);
        }
    }

    fn record_draw_primitive(&mut self, prim: &DrawPrimitive, ctx: &mut PrimRecordCtx<'_, '_>) {
        match prim {
            DrawPrimitive::StyledBox {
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
                box_shadow,
                backdrop_blur_px,
            } => {
                let spec = BoxInstanceSpec {
                    rect: *rect,
                    clip: *clip,
                    clip_radius: *clip_radius,
                    clip_radii: *clip_radii,
                    transform: *transform,
                    opacity: *opacity * ctx.inline_opacity,
                    background_color: *background_color,
                    background_gradient: *background_gradient,
                    radial_gradient: *radial_gradient,
                    conic_gradient: *conic_gradient,
                    border_color: *border_color,
                    border_width: *border_width,
                    border_radius: *border_radius,
                    corner_radii: *corner_radii,
                };
                if ctx.counters.try_reserve(4, 6, &ctx.env.limits) {
                    self.emit_styled_box_ops(
                        ctx.active_tid,
                        &spec,
                        (*box_shadow, *backdrop_blur_px),
                        ctx.env,
                        ctx.initialized,
                    );
                }
            }
            DrawPrimitive::TextGlyphs { .. } => self.record_text_glyphs_prim(prim, ctx),
            DrawPrimitive::CanvasBatch { .. } => self.record_canvas_batch_prim(prim, ctx),
            DrawPrimitive::Image { .. } => self.record_image_prim(prim, ctx),
            DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer => {}
        }
    }

    fn record_text_glyphs_prim(&mut self, prim: &DrawPrimitive, ctx: &mut PrimRecordCtx<'_, '_>) {
        let DrawPrimitive::TextGlyphs {
            origin_x,
            origin_y,
            clip,
            clip_radius,
            clip_radii,
            transform,
            opacity,
            color,
            glyphs,
        } = prim
        else {
            return;
        };
        self.emit_text_glyphs(
            ctx.active_tid,
            crate::wgpu_compositor_media::TextGlyphDraw {
                origin: (*origin_x, *origin_y),
                clip: crate::wgpu_compositor_media::MediaClip {
                    rect: *clip,
                    radius: *clip_radius,
                    radii: *clip_radii,
                },
                transform: *transform,
                opacity: *opacity * ctx.inline_opacity,
                color: *color,
                glyphs,
            },
            crate::wgpu_compositor_media::GlyphEmitCtx {
                env: ctx.env,
                initialized: ctx.initialized,
                counters: ctx.counters,
                layer_stack: ctx.layer_stack,
                start_cursors: ctx.start_cursors,
            },
        );
    }

    fn record_canvas_batch_prim(&mut self, prim: &DrawPrimitive, ctx: &mut PrimRecordCtx<'_, '_>) {
        let DrawPrimitive::CanvasBatch {
            viewport,
            clip,
            clip_radius,
            clip_radii,
            transform,
            opacity,
            commands,
        } = prim
        else {
            return;
        };
        self.emit_canvas_batch(
            crate::wgpu_compositor_media::CanvasBatchDraw {
                target_id: ctx.active_tid,
                viewport: *viewport,
                clip: crate::wgpu_compositor_media::MediaClip {
                    rect: *clip,
                    radius: *clip_radius,
                    radii: *clip_radii,
                },
                transform: *transform,
                opacity: *opacity * ctx.inline_opacity,
                commands,
            },
            ctx.env,
            ctx.initialized,
            ctx.counters,
            ctx.free_layers,
        );
    }

    fn record_image_prim(&mut self, prim: &DrawPrimitive, ctx: &mut PrimRecordCtx<'_, '_>) {
        let DrawPrimitive::Image {
            rect,
            uv_rect,
            clip,
            clip_radius,
            clip_radii,
            transform,
            opacity,
            border_radius,
            source,
        } = prim
        else {
            return;
        };
        self.emit_image_primitive(
            ctx.active_tid,
            crate::wgpu_compositor_media::ImageQuadDraw {
                rect: *rect,
                uv_rect: *uv_rect,
                clip: crate::wgpu_compositor_media::MediaClip {
                    rect: *clip,
                    radius: *clip_radius,
                    radii: *clip_radii,
                },
                transform: *transform,
                opacity: *opacity * ctx.inline_opacity,
                border_radius: *border_radius,
                source,
            },
            ctx.env,
            ctx.initialized,
            ctx.counters,
        );
    }

    pub(crate) fn emit_styled_box_ops(
        &mut self,
        target_id: usize,
        spec: &BoxInstanceSpec,
        (box_shadow, backdrop_blur_px): (Option<BoxShadow>, f32),
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
    ) {
        let blur_inst =
            self.plan_box_backdrop_blur(target_id, spec, backdrop_blur_px, env, initialized);
        if let Some(sh) = box_shadow.filter(|s| !s.inset) {
            if let Some(sh_inst) = SdfQuadInstance::box_shadow(spec, sh, env.sf) {
                self.segment.push_sdf(
                    target_id,
                    initialized,
                    (env.clear_color, env.root_scissor),
                    sh_inst,
                    AuxBinding::Dummy,
                );
            }
        }
        if let Some(bi) = blur_inst {
            self.segment.push_sdf(
                target_id,
                initialized,
                (env.clear_color, env.root_scissor),
                bi,
                AuxBinding::BlurredHalfB,
            );
        }
        crate::wgpu_compositor_wave4::emit_box_gradient_stack(
            &mut self.segment,
            &mut self.gradient_luts,
            target_id,
            initialized,
            spec,
            env,
        );
        if let Some(sh) = box_shadow.filter(|s| s.inset) {
            if let Some(sh_inst) = SdfQuadInstance::box_shadow(spec, sh, env.sf) {
                self.segment.push_sdf(
                    target_id,
                    initialized,
                    (env.clear_color, env.root_scissor),
                    sh_inst,
                    AuxBinding::Dummy,
                );
            }
        }
    }

    fn plan_box_backdrop_blur(
        &mut self,
        target_id: usize,
        spec: &BoxInstanceSpec,
        backdrop_blur_px: f32,
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
    ) -> Option<SdfQuadInstance> {
        if backdrop_blur_px <= 0.5 || spec.opacity <= 0.0 {
            return None;
        }
        let blur_inst = SdfQuadInstance::backdrop_blur_box(spec, env.sf)?;
        let _ = self.segment.ensure_draw_pass(
            target_id,
            initialized,
            env.clear_color,
            env.root_scissor,
        );
        let mut steps = Vec::with_capacity(5);
        plan_dual_kawase_steps(
            DualKawasePlanRequest {
                src_target_id: target_id,
                vp_size: env.vp_size,
                box_bounds: blur_inst.screen_bounds,
                blur_phys_px: backdrop_blur_px * env.sf.surface_scale,
                uniform_align: env.ctx.blur_uniform_align,
            },
            &mut self.segment.blur_uniform_bytes,
            &mut steps,
        );
        self.segment.blur_count += steps.len();
        self.segment.ops.push(SegmentOp::BlurChain { steps });
        Some(blur_inst)
    }
}

fn active_offscreen_tid(layer_stack: &[ActiveLayer]) -> usize {
    layer_stack
        .iter()
        .rev()
        .find_map(|l| match l.kind {
            LayerSlotKind::Offscreen(idx) => Some(1 + idx),
            LayerSlotKind::Overflow { .. } => None,
        })
        .unwrap_or(0)
}

struct LayerRecordState {
    stack: Vec<ActiveLayer>,
    free_layers: Vec<usize>,
    inline_opacity: f32,
}

fn handle_layer_op(
    segment: &mut EncoderSegment,
    prim: &DrawPrimitive,
    state: &mut LayerRecordState,
    env: &RecordEnv<'_>,
    initialized: &mut [bool],
) -> bool {
    let LayerRecordState {
        stack: layer_stack,
        free_layers,
        inline_opacity,
    } = state;
    match prim {
        DrawPrimitive::PushLayer {
            clip,
            clip_radius,
            clip_radii,
            local_clip,
            clip_path,
            perspective,
            opacity,
            filter,
            ..
        } => {
            let kind = if let Some(pool_idx) = free_layers.pop() {
                initialized[1 + pool_idx] = false;
                LayerSlotKind::Offscreen(pool_idx)
            } else {
                let prev = *inline_opacity;
                *inline_opacity = (prev * opacity.clamp(0.0, 1.0)).clamp(0.0, 1.0);
                LayerSlotKind::Overflow {
                    prev_inline_opacity: prev,
                }
            };
            layer_stack.push(ActiveLayer {
                kind,
                clip: *clip,
                clip_radius: *clip_radius,
                clip_radii: *clip_radii,
                local_clip: *local_clip,
                clip_path: clip_path.clone(),
                perspective: *perspective,
                opacity: *opacity,
                filter: *filter,
                drawn_bounds: None,
            });
            true
        }
        DrawPrimitive::PopLayer => {
            if let Some(popped) = layer_stack.pop() {
                match popped.kind {
                    LayerSlotKind::Offscreen(pool_idx) => {
                        let start_lean = segment.lean_instances.len();
                        let start_sdf = segment.effects_instances.len();
                        let parent_tid = active_offscreen_tid(layer_stack);
                        pop_layer_into_parent(segment, &popped, parent_tid, env, initialized);
                        accumulate_active_layer_bounds(
                            layer_stack,
                            segment,
                            (start_lean, start_sdf, segment.canvas_verts.len()),
                            env,
                        );
                        free_layers.push(pool_idx);
                    }
                    LayerSlotKind::Overflow {
                        prev_inline_opacity,
                    } => {
                        *inline_opacity = prev_inline_opacity;
                    }
                }
            }
            true
        }
        _ => false,
    }
}
