//! Single-encoder fused composed-target update and swapchain present helpers for `presenter`.

use crate::blur_pass::OffscreenLayerTarget;
use crate::gpu_context::GpuContext;
use crate::wgpu_compositor::frame_resources::{
    build_wgpu_frame_stats, make_record_env, RecordCounters, RootLoadOp, MAX_LAYER_POOL_DEPTH,
};
use crate::wgpu_compositor::{idle_layer_pool_cap, WgpuFrameResources};
use crate::wgpu_compositor_exec::{
    encode_aux_blit_to_view, encode_segment_ops_into_encoder, prepare_segment_for_encoder,
    push_swapchain_blit_instance, AuxBlitSpec, SubmitTarget,
};
use crate::wgpu_damage::{plan_damage_render, DamagePlan};
use crate::wgpu_damage_exec::{
    encode_damaged_frame_into_encoder, record_damaged_scene_into_segment, DamagedRenderTarget,
};
use krui_core::{
    ActiveBackendKind, FrameRenderStats, GpuResourceLimits, PaintScene, ScrollShiftHint,
};
use krui_style::{Color, DamageRect};

pub(super) struct FusedPresentState<'a> {
    pub(super) context: &'a GpuContext,
    pub(super) resources: &'a mut WgpuFrameResources,
    pub(super) target: &'a OffscreenLayerTarget,
    pub(super) composed_valid: &'a mut bool,
    pub(super) last_composed_clear: &'a mut Option<Color>,
    pub(super) config_format: wgpu::TextureFormat,
    pub(super) limits: GpuResourceLimits,
}

#[derive(Clone, Copy)]
pub(super) struct PresentFrameSpec {
    pub(super) vw: u32,
    pub(super) vh: u32,
    pub(super) surface_scale: f32,
    pub(super) can_copy: bool,
}

#[derive(Clone, Copy)]
struct PresentSurfaceSpec {
    vw: u32,
    vh: u32,
    config_format: wgpu::TextureFormat,
    can_copy: bool,
}

struct PresentGpu<'a> {
    resources: &'a mut WgpuFrameResources,
    context: &'a GpuContext,
}

struct PresentTargets<'a> {
    target: &'a OffscreenLayerTarget,
    frame: &'a wgpu::SurfaceTexture,
}

struct PartialSceneInput<'a> {
    scene: &'a PaintScene,
    rects: &'a [DamageRect],
    shifts: &'a [ScrollShiftHint],
    surface_scale: f32,
    limits: GpuResourceLimits,
}

struct FullRecordSpec {
    vw: u32,
    vh: u32,
    surface_scale: f32,
    limits: GpuResourceLimits,
}

struct PresentBlitBinding<'a> {
    atlas_bg: &'a wgpu::BindGroup,
    blit_idx: Option<u32>,
}

pub(super) fn update_and_present_composed_target(
    state: FusedPresentState<'_>,
    frame: &wgpu::SurfaceTexture,
    scene: &PaintScene,
    dirty: &[DamageRect],
    scroll_shifts: &[ScrollShiftHint],
    spec: PresentFrameSpec,
) -> FrameRenderStats {
    let FusedPresentState {
        context,
        resources,
        target,
        composed_valid,
        last_composed_clear,
        config_format,
        limits,
    } = state;
    let PresentFrameSpec {
        vw,
        vh,
        surface_scale,
        can_copy,
    } = spec;
    let surface = PresentSurfaceSpec {
        vw,
        vh,
        config_format,
        can_copy,
    };
    let plan = plan_damage_render(
        scene,
        dirty,
        scroll_shifts,
        (vw, vh, limits.max_draw_commands_per_frame),
        surface_scale,
        (*composed_valid).then_some(*last_composed_clear).flatten(),
    );
    let (stats, use_sc) = match plan {
        DamagePlan::NoOp => {
            resources.segment.clear();
            resources.current_frame_submits = 0;
            resources.pending_shifts_flushed = false;
            (empty_wgpu_stats(), false)
        }
        DamagePlan::FullRepaint => {
            let s = record_full_to_composed(
                resources,
                context,
                scene,
                target,
                FullRecordSpec {
                    vw,
                    vh,
                    surface_scale,
                    limits,
                },
            );
            *composed_valid = true;
            *last_composed_clear = Some(scene.clear_color);
            s
        }
        DamagePlan::Partial { rects, shifts } => {
            let s = execute_partial_present(
                PresentGpu { resources, context },
                PresentTargets { target, frame },
                PartialSceneInput {
                    scene,
                    rects: &rects,
                    shifts: &shifts,
                    surface_scale,
                    limits,
                },
                surface,
            );
            *composed_valid = true;
            *last_composed_clear = Some(scene.clear_color);
            return s;
        }
    };
    present_prepared_composed(
        PresentGpu { resources, context },
        PresentTargets { target, frame },
        surface,
        use_sc,
    );
    stats
}

const fn empty_wgpu_stats() -> FrameRenderStats {
    FrameRenderStats {
        backend_kind: ActiveBackendKind::Wgpu,
        draw_primitives_submitted: 0,
        draw_primitives_clamped: 0,
        vertices_generated: 0,
        indices_generated: 0,
    }
}

fn present_prepared_composed(
    gpu: PresentGpu<'_>,
    targets: PresentTargets<'_>,
    surface: PresentSurfaceSpec,
    use_sc: bool,
) {
    let PresentGpu { resources, context } = gpu;
    let PresentTargets { target, frame } = targets;
    let PresentSurfaceSpec {
        vw, vh, can_copy, ..
    } = surface;
    let blit_idx = (!can_copy)
        .then(|| push_swapchain_blit_instance(resources, vw, vh))
        .flatten();
    let atlas_bg = prepare_segment_for_encoder(
        resources,
        context,
        crate::wgpu_blur_exec::BlurOutputSpec {
            view: &target.view,
            size: (vw, vh),
            use_swapchain_scene: use_sc,
            sampleable: true,
        },
    );
    let mut encoder = context
        .device()
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("KRui Fused Composed Present Encoder"),
        });
    encode_segment_ops_into_encoder(
        &mut encoder,
        (resources, context),
        &atlas_bg,
        SubmitTarget {
            view: &target.view,
            format: target.format,
            vp_size: (vw, vh),
            sampleable: true,
        },
        use_sc,
        None,
    );
    finish_fused_present(
        encoder,
        PresentGpu { resources, context },
        PresentTargets { target, frame },
        PresentBlitBinding {
            atlas_bg: &atlas_bg,
            blit_idx,
        },
        surface,
    );
    resources.layer_pool.trim_idle(idle_layer_pool_cap(context));
}

fn execute_partial_present(
    gpu: PresentGpu<'_>,
    targets: PresentTargets<'_>,
    input: PartialSceneInput<'_>,
    surface: PresentSurfaceSpec,
) -> FrameRenderStats {
    let PresentGpu { resources, context } = gpu;
    let PresentTargets { target, frame } = targets;
    let PartialSceneInput {
        scene,
        rects,
        shifts,
        surface_scale,
        limits,
    } = input;
    let PresentSurfaceSpec {
        vw, vh, can_copy, ..
    } = surface;
    let dtarget = DamagedRenderTarget {
        texture: &target._tex,
        view: &target.view,
        format: target.format,
        vp_size: (vw, vh),
        surface_scale,
    };
    let (s, usc) = record_damaged_scene_into_segment(
        resources,
        context,
        scene,
        dtarget,
        (rects, shifts),
        limits,
    );
    let blit_idx = (!can_copy)
        .then(|| push_swapchain_blit_instance(resources, vw, vh))
        .flatten();
    let mut encoder = context
        .device()
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("KRui Fused Partial Damage + Present Encoder"),
        });
    let atlas_bg =
        encode_damaged_frame_into_encoder(&mut encoder, resources, context, dtarget, shifts, usc);
    finish_fused_present(
        encoder,
        PresentGpu { resources, context },
        PresentTargets { target, frame },
        PresentBlitBinding {
            atlas_bg: &atlas_bg,
            blit_idx,
        },
        surface,
    );
    resources.layer_pool.trim_idle(idle_layer_pool_cap(context));
    s
}

fn record_full_to_composed(
    resources: &mut WgpuFrameResources,
    context: &GpuContext,
    scene: &PaintScene,
    target: &OffscreenLayerTarget,
    spec: FullRecordSpec,
) -> (FrameRenderStats, bool) {
    let FullRecordSpec {
        vw,
        vh,
        surface_scale,
        limits,
    } = spec;
    let limits = limits.normalized();
    context.begin_image_frame();
    let (max_cmds, max_depth, use_sc) = resources.prepare_scene_targets(
        context,
        scene,
        crate::wgpu_compositor::SceneTargetPrep {
            out_format: target.format,
            out_is_sampleable: true,
            root_load: RootLoadOp::Clear,
            vp_size: (vw, vh),
            surface_scale,
        },
        &limits,
    );
    let root_clear = Some(scene.clear_color);
    let env = make_record_env(
        context,
        scene,
        crate::wgpu_compositor::frame_resources::RecordEnvSpec {
            clear_color: root_clear,
            out_view: &target.view,
            out_format: target.format,
            out_is_sampleable: true,
            vp_size: (vw, vh),
            surface_scale,
            use_swapchain_scene: use_sc,
            limits,
        },
    );
    let skipped = scene.primitives.len().saturating_sub(max_cmds);
    let mut initialized_buf = [false; 1 + MAX_LAYER_POOL_DEPTH];
    let initialized = &mut initialized_buf[..=max_depth];
    let mut counters = RecordCounters {
        clamped: skipped,
        verts: 0,
        indices: 0,
        bypass_budget: false,
    };
    resources.segment.clear();
    resources.current_frame_submits = 0;
    resources.pending_shifts_flushed = false;
    resources.record_primitives(
        &scene.primitives[..max_cmds],
        &env,
        initialized,
        &mut counters,
    );
    if !initialized[0] {
        let _ = resources
            .segment
            .ensure_draw_pass(0, initialized, root_clear, None);
    }
    (build_wgpu_frame_stats(max_cmds, skipped, &counters), use_sc)
}

fn finish_fused_present(
    mut encoder: wgpu::CommandEncoder,
    gpu: PresentGpu<'_>,
    targets: PresentTargets<'_>,
    blit: PresentBlitBinding<'_>,
    surface: PresentSurfaceSpec,
) {
    let PresentGpu { resources, context } = gpu;
    let PresentTargets { target, frame } = targets;
    let PresentBlitBinding { atlas_bg, blit_idx } = blit;
    let PresentSurfaceSpec {
        vw,
        vh,
        config_format,
        can_copy,
    } = surface;
    if can_copy {
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &target._tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &frame.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: vw,
                height: vh,
                depth_or_array_layers: 1,
            },
        );
    } else if let Some(idx) = blit_idx {
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let out_pipes = context.pipelines_for(config_format);
        encode_aux_blit_to_view(
            &mut encoder,
            AuxBlitSpec {
                res: resources,
                ctx: context,
                atlas_bg,
                aux_bg: &target.aux_bg,
                pipes: &out_pipes,
                out_view: &view,
                blit_idx: idx,
            },
        );
    }
    context.queue().submit(std::iter::once(encoder.finish()));
    resources.current_frame_submits = resources.current_frame_submits.saturating_add(1);
    resources.last_frame_submit_count = resources.current_frame_submits;
    resources.root_blur_src_bg = None;
}
