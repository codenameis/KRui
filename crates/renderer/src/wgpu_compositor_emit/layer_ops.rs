//! Offscreen layer stack operations and backdrop-blur eligibility checks for `wgpu_compositor_emit`.

use crate::sdf_instance::BoxInstanceSpec;
use crate::wgpu_compositor_effects::pop_layer_into_parent;
use crate::wgpu_frame_resources::{
    ActiveLayer, EncoderSegment, LayerSlotKind, RecordCounters, RecordEnv,
    accumulate_active_layer_bounds,
};
use krui_scene::DrawPrimitive;
use krui_style::BoxShadow;

pub(super) struct LayerRecordState {
    pub(super) stack: Vec<ActiveLayer>,
    pub(super) free_layers: Vec<usize>,
    pub(super) inline_opacity: f32,
}

pub(super) fn active_offscreen_tid(layer_stack: &[ActiveLayer]) -> usize {
    layer_stack
        .iter()
        .rev()
        .find_map(|l| match l.kind {
            LayerSlotKind::Offscreen(idx) => Some(1 + idx),
            LayerSlotKind::Overflow { .. } => None,
        })
        .unwrap_or(0)
}

pub(super) fn handle_layer_op(
    segment: &mut EncoderSegment,
    prim: &DrawPrimitive,
    state: &mut LayerRecordState,
    env: &RecordEnv<'_>,
    (initialized, counters): (&mut [bool], &mut RecordCounters),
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
                *inline_opacity =
                    crate::radii::clamp01_finite(prev * crate::radii::clamp01_finite(*opacity));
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
                        let start_verts = segment.canvas_verts.len();
                        let parent_tid = active_offscreen_tid(layer_stack);
                        pop_layer_into_parent(
                            segment,
                            &popped,
                            parent_tid,
                            env,
                            (initialized, counters),
                        );
                        accumulate_active_layer_bounds(
                            layer_stack,
                            segment,
                            (start_lean, start_sdf, start_verts),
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
        DrawPrimitive::StyledBox { .. }
        | DrawPrimitive::TextGlyphs { .. }
        | DrawPrimitive::CanvasBatch { .. }
        | DrawPrimitive::Image { .. } => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WgpuPrimBudgetState {
    Unseen,
    Charged,
    Clamped,
}

pub(super) fn flush_remaining_layers(
    segment: &mut crate::wgpu_frame_resources::EncoderSegment,
    layers: &mut LayerRecordState,
    env: &RecordEnv<'_>,
    (initialized, counters): (&mut [bool], &mut RecordCounters),
) {
    while let Some(popped) = layers.stack.pop() {
        let start_lean = segment.lean_instances.len();
        let start_sdf = segment.effects_instances.len();
        let start_verts = segment.canvas_verts.len();
        let parent_tid = active_offscreen_tid(&layers.stack);
        pop_layer_into_parent(segment, &popped, parent_tid, env, (initialized, counters));
        accumulate_active_layer_bounds(
            &mut layers.stack,
            segment,
            (start_lean, start_sdf, start_verts),
            env,
        );
    }
}

pub(super) fn step_layer_op_budgeted(
    segment: &mut crate::wgpu_frame_resources::EncoderSegment,
    (orig_idx, prim): (Option<usize>, &DrawPrimitive),
    budget: &mut (&mut [WgpuPrimBudgetState], &mut usize),
    layers: &mut LayerRecordState,
    env: &RecordEnv<'_>,
    (initialized, counters): (&mut [bool], &mut RecordCounters),
) -> bool {
    let is_layer = matches!(
        prim,
        DrawPrimitive::PushLayer { .. } | DrawPrimitive::PopLayer
    );
    if !is_layer {
        return false;
    }
    let state = orig_idx.map(|i| budget.0[i]);
    let prev_bypass = counters.bypass_budget;
    let (verts_before, clamped_before) = (counters.verts, counters.clamped);
    if orig_idx.is_none() || state == Some(WgpuPrimBudgetState::Charged) {
        counters.bypass_budget = true;
    }
    let _ = handle_layer_op(segment, prim, layers, env, (initialized, counters));
    counters.bypass_budget = prev_bypass;
    if let (Some(idx), Some(WgpuPrimBudgetState::Unseen)) = (orig_idx, state) {
        if counters.clamped > clamped_before && counters.verts == verts_before {
            budget.0[idx] = WgpuPrimBudgetState::Clamped;
        } else {
            budget.0[idx] = WgpuPrimBudgetState::Charged;
            *budget.1 += 1;
        }
    }
    true
}

pub(super) fn plan_box_backdrop_blur_in_segment(
    segment: &mut crate::wgpu_frame_resources::EncoderSegment,
    target_id: usize,
    spec: &BoxInstanceSpec,
    backdrop_blur_px: f32,
    env: &RecordEnv<'_>,
    initialized: &mut [bool],
) -> Option<crate::sdf_instance::SdfQuadInstance> {
    if !should_plan_backdrop_blur(
        target_id,
        BlurTargetCapabilities {
            use_swapchain_scene: env.use_swapchain_scene,
            out_is_sampleable: env.out_is_sampleable,
        },
        backdrop_blur_px,
        spec.opacity,
    ) {
        return None;
    }
    let blur_inst = crate::sdf_instance::SdfQuadInstance::backdrop_blur_box(spec, env.sf)?;
    let _ = segment.ensure_draw_pass(target_id, initialized, env.clear_color, env.root_scissor);
    let mut steps = Vec::with_capacity(5);
    crate::blur_pass::plan_dual_kawase_steps(
        crate::blur_pass::DualKawasePlanRequest {
            src_target_id: target_id,
            vp_size: env.vp_size,
            box_bounds: blur_inst.screen_bounds,
            blur_phys_px: backdrop_blur_px * env.sf.surface_scale,
            uniform_align: env.ctx.blur_uniform_align,
        },
        &mut segment.blur_uniform_bytes,
        &mut steps,
    );
    segment.blur_count += steps.len();
    segment
        .ops
        .push(crate::wgpu_frame_resources::SegmentOp::BlurChain { steps });
    Some(blur_inst)
}

pub(super) fn has_stacked_gradients(spec: &BoxInstanceSpec) -> bool {
    usize::from(spec.background_gradient.is_some())
        + usize::from(spec.radial_gradient.is_some())
        + usize::from(spec.conic_gradient.is_some())
        >= 2
}

pub(super) fn styled_box_quad_count(
    spec: &BoxInstanceSpec,
    box_shadow: Option<BoxShadow>,
    backdrop_blur_px: f32,
) -> usize {
    1 + usize::from(box_shadow.is_some_and(|s| !s.inset))
        + usize::from(box_shadow.is_some_and(|s| s.inset))
        + usize::from(backdrop_blur_px.is_finite() && backdrop_blur_px > 0.5)
        + usize::from(spec.background_gradient.is_some())
        + usize::from(spec.radial_gradient.is_some())
        + usize::from(spec.conic_gradient.is_some())
        + usize::from(spec.opacity < 0.999 && has_stacked_gradients(spec))
}

#[derive(Clone, Copy)]
pub(super) struct BlurTargetCapabilities {
    pub(super) use_swapchain_scene: bool,
    pub(super) out_is_sampleable: bool,
}

pub(super) fn should_plan_backdrop_blur(
    target_id: usize,
    caps: BlurTargetCapabilities,
    backdrop_blur_px: f32,
    opacity: f32,
) -> bool {
    if target_id == 0 && !caps.use_swapchain_scene && !caps.out_is_sampleable {
        return false;
    }
    backdrop_blur_px.is_finite() && backdrop_blur_px > 0.5 && opacity.is_finite() && opacity > 0.0
}

#[cfg(test)]
mod tests {
    use super::{BlurTargetCapabilities, should_plan_backdrop_blur};

    #[test]
    fn preserve_non_sampleable_root_skips_backdrop_blur() {
        let none = BlurTargetCapabilities {
            use_swapchain_scene: false,
            out_is_sampleable: false,
        };
        let swapchain = BlurTargetCapabilities {
            use_swapchain_scene: true,
            out_is_sampleable: false,
        };
        let sampleable = BlurTargetCapabilities {
            use_swapchain_scene: false,
            out_is_sampleable: true,
        };
        let both = BlurTargetCapabilities {
            use_swapchain_scene: true,
            out_is_sampleable: true,
        };
        assert!(!should_plan_backdrop_blur(0, none, 12.0, 1.0));
        assert!(should_plan_backdrop_blur(0, swapchain, 12.0, 1.0));
        assert!(should_plan_backdrop_blur(0, sampleable, 12.0, 1.0));
        assert!(should_plan_backdrop_blur(1, none, 12.0, 1.0));
        assert!(!should_plan_backdrop_blur(1, both, f32::NAN, 1.0));
    }
}
