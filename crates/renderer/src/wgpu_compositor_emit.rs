//! Primitive emission helpers (`StyledBox`, `TextGlyphs`, `CanvasBatch`) for `WgpuFrameResources`.

mod layer_ops;
pub(crate) use self::layer_ops::WgpuPrimBudgetState;
use self::layer_ops::{
    active_offscreen_tid, flush_remaining_layers, handle_layer_op, has_stacked_gradients,
    plan_box_backdrop_blur_in_segment, step_layer_op_budgeted, styled_box_quad_count,
    LayerRecordState,
};
use crate::sdf_instance::{BoxInstanceSpec, SdfQuadInstance};
use crate::wgpu_frame_resources::{
    accumulate_active_layer_bounds, ActiveLayer, AuxBinding, LayerSlotKind, RecordCounters,
    RecordEnv, WgpuFrameResources,
};
use krui_scene::DrawPrimitive;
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
    fn record_non_layer_prim(
        &mut self,
        prim: &DrawPrimitive,
        layers: &mut LayerRecordState,
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
    ) {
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
            if !handle_layer_op(
                &mut self.segment,
                prim,
                &mut layers,
                env,
                (initialized, counters),
            ) {
                self.record_non_layer_prim(prim, &mut layers, env, initialized, counters);
            }
        }
        flush_remaining_layers(&mut self.segment, &mut layers, env, (initialized, counters));
    }

    pub(crate) fn record_damaged_primitives(
        &mut self,
        primitives: &[(Option<usize>, DrawPrimitive)],
        budget: &mut (&mut [WgpuPrimBudgetState], &mut usize),
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
    ) {
        let mut layers = LayerRecordState {
            stack: Vec::new(),
            free_layers: (0..self.layer_pool.layers.len()).rev().collect(),
            inline_opacity: 1.0_f32,
        };
        for (orig_idx, prim) in primitives {
            if step_layer_op_budgeted(
                &mut self.segment,
                (*orig_idx, prim),
                budget,
                &mut layers,
                env,
                (initialized, counters),
            ) {
                continue;
            }
            let state = orig_idx.map(|i| budget.0[i]);
            if state == Some(WgpuPrimBudgetState::Clamped) {
                continue;
            }
            let prev_bypass = counters.bypass_budget;
            let (vb, cb) = (counters.verts, counters.clamped);
            counters.bypass_budget |= state == Some(WgpuPrimBudgetState::Charged);
            self.record_non_layer_prim(prim, &mut layers, env, initialized, counters);
            counters.bypass_budget = prev_bypass;
            if let (Some(idx), Some(WgpuPrimBudgetState::Unseen)) = (*orig_idx, state) {
                if counters.clamped > cb && counters.verts == vb {
                    budget.0[idx] = WgpuPrimBudgetState::Clamped;
                } else {
                    budget.0[idx] = WgpuPrimBudgetState::Charged;
                    *budget.1 += 1;
                }
            }
        }
        flush_remaining_layers(&mut self.segment, &mut layers, env, (initialized, counters));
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
                    opacity: crate::radii::clamp01_finite(*opacity) * ctx.inline_opacity,
                    background_color: *background_color,
                    background_gradient: *background_gradient,
                    radial_gradient: *radial_gradient,
                    conic_gradient: *conic_gradient,
                    border_color: *border_color,
                    border_width: *border_width,
                    border_radius: *border_radius,
                    corner_radii: *corner_radii,
                };
                let quads = styled_box_quad_count(&spec, *box_shadow, *backdrop_blur_px);
                if ctx
                    .counters
                    .try_reserve(4 * quads, 6 * quads, &ctx.env.limits)
                {
                    if spec.opacity < 0.999
                        && has_stacked_gradients(&spec)
                        && !ctx.free_layers.is_empty()
                    {
                        self.emit_styled_box_grouped(&spec, (*box_shadow, *backdrop_blur_px), ctx);
                    } else {
                        self.emit_styled_box_ops(
                            ctx.active_tid,
                            &spec,
                            (*box_shadow, *backdrop_blur_px),
                            ctx.env,
                            ctx.initialized,
                        );
                    }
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
            glyph_source,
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
                opacity: crate::radii::clamp01_finite(*opacity) * ctx.inline_opacity,
                color: *color,
                glyphs,
                glyph_source: glyph_source.as_deref(),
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
                opacity: crate::radii::clamp01_finite(*opacity) * ctx.inline_opacity,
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
                opacity: crate::radii::clamp01_finite(*opacity) * ctx.inline_opacity,
                border_radius: *border_radius,
                source,
            },
            ctx.env,
            ctx.initialized,
            ctx.counters,
        );
    }

    fn emit_outer_shadow_and_blur(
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
    }

    fn emit_styled_box_grouped(
        &mut self,
        spec: &BoxInstanceSpec,
        fx: (Option<BoxShadow>, f32),
        ctx: &mut PrimRecordCtx<'_, '_>,
    ) {
        let target_id = ctx.active_tid;
        self.emit_outer_shadow_and_blur(target_id, spec, fx, ctx.env, ctx.initialized);
        let Some(pool_idx) = ctx.free_layers.pop() else {
            return;
        };
        let off_tid = 1 + pool_idx;
        ctx.initialized[off_tid] = false;
        let inner = BoxInstanceSpec {
            opacity: 1.0,
            clip: None,
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            ..*spec
        };
        let mut temp_stack = [ActiveLayer {
            kind: LayerSlotKind::Offscreen(pool_idx),
            clip: spec.clip,
            clip_radius: spec.clip_radius,
            clip_radii: spec.clip_radii,
            local_clip: None,
            clip_path: None,
            perspective: None,
            opacity: spec.opacity,
            filter: krui_style::CssFilterEffect::default(),
            drawn_bounds: None,
        }];
        let start = (
            self.segment.lean_instances.len(),
            self.segment.effects_instances.len(),
            self.segment.canvas_verts.len(),
        );
        crate::wgpu_compositor_effects::emit_box_gradient_stack(
            &mut self.segment,
            &mut self.gradient_luts,
            off_tid,
            ctx.initialized,
            &inner,
            ctx.env,
        );
        if let Some(sh) = fx.0.filter(|s| s.inset) {
            if let Some(sh_inst) = SdfQuadInstance::box_shadow(&inner, sh, ctx.env.sf) {
                self.segment.push_sdf(
                    off_tid,
                    ctx.initialized,
                    (ctx.env.clear_color, ctx.env.root_scissor),
                    sh_inst,
                    AuxBinding::Dummy,
                );
            }
        }
        accumulate_active_layer_bounds(&mut temp_stack, &self.segment, start, ctx.env);
        crate::wgpu_compositor_effects::pop_layer_into_parent(
            &mut self.segment,
            &temp_stack[0],
            target_id,
            ctx.env,
            (ctx.initialized, ctx.counters),
        );
        ctx.free_layers.push(pool_idx);
    }

    pub(crate) fn emit_styled_box_ops(
        &mut self,
        target_id: usize,
        spec: &BoxInstanceSpec,
        fx: (Option<BoxShadow>, f32),
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
    ) {
        self.emit_outer_shadow_and_blur(target_id, spec, fx, env, initialized);
        crate::wgpu_compositor_effects::emit_box_gradient_stack(
            &mut self.segment,
            &mut self.gradient_luts,
            target_id,
            initialized,
            spec,
            env,
        );
        if let Some(sh) = fx.0.filter(|s| s.inset) {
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
        plan_box_backdrop_blur_in_segment(
            &mut self.segment,
            target_id,
            spec,
            backdrop_blur_px,
            env,
            initialized,
        )
    }
}
