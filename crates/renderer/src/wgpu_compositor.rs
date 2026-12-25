//! Compositor frame resources, segment recording, and `PushLayer`/`PopLayer` stack.

pub(crate) mod frame_resources;

use crate::blur_pass::OffscreenLayerTarget;
use crate::gpu_context::GpuContext;
use crate::wgpu_compositor_exec::{submit_recorded_segment, SegmentSubmitPhase, SubmitTarget};
use crate::wgpu_pipeline::create_sampleable_target;
pub use frame_resources::RootLoadOp;
pub(crate) use frame_resources::WgpuFrameResources;
use frame_resources::{
    build_wgpu_frame_stats, make_record_env, RecordCounters, RecordEnvSpec, MAX_LAYER_POOL_DEPTH,
};
use krui_core::{DrawPrimitive, FrameRenderStats, GpuResourceLimits, PaintScene};

pub(crate) fn idle_layer_pool_cap(ctx: &GpuContext) -> usize {
    if ctx.memory_budget().is_low_memory {
        0
    } else {
        1
    }
}

/// Target surface descriptor passed to [`WgpuFrameResources::composite_scene`].
pub struct CompositeTarget<'a> {
    pub out_view: &'a wgpu::TextureView,
    pub out_format: wgpu::TextureFormat,
    pub out_is_sampleable: bool,
    pub vp_size: (u32, u32),
    pub surface_scale: f32,
    pub limits: GpuResourceLimits,
}

pub(crate) struct SceneTargetPrep {
    pub(crate) out_format: wgpu::TextureFormat,
    pub(crate) out_is_sampleable: bool,
    pub(crate) root_load: RootLoadOp,
    pub(crate) vp_size: (u32, u32),
    pub(crate) surface_scale: f32,
}

impl WgpuFrameResources {
    pub fn composite_scene(
        &mut self,
        ctx: &GpuContext,
        scene: &PaintScene,
        target: CompositeTarget<'_>,
    ) -> FrameRenderStats {
        self.composite_scene_with_load(ctx, scene, target, RootLoadOp::Clear)
    }

    pub fn composite_scene_with_load(
        &mut self,
        ctx: &GpuContext,
        scene: &PaintScene,
        target: CompositeTarget<'_>,
        root_load: RootLoadOp,
    ) -> FrameRenderStats {
        let CompositeTarget {
            out_view,
            out_format,
            out_is_sampleable,
            vp_size,
            surface_scale,
            limits,
        } = target;
        let clear_root = root_load == RootLoadOp::Clear;
        let limits = limits.normalized();
        ctx.begin_image_frame();
        let (max_cmds, max_depth, use_sc) = self.prepare_scene_targets(
            ctx,
            scene,
            SceneTargetPrep {
                out_format,
                out_is_sampleable,
                root_load,
                vp_size,
                surface_scale,
            },
            &limits,
        );
        let root_clear = (clear_root || use_sc).then_some(scene.clear_color);
        let env = make_record_env(
            ctx,
            scene,
            RecordEnvSpec {
                clear_color: root_clear,
                out_view,
                out_format,
                out_is_sampleable,
                vp_size,
                surface_scale,
                use_swapchain_scene: use_sc,
                limits,
            },
        );
        let skipped = scene.primitives.len().saturating_sub(max_cmds);
        let mut initialized_buf = [false; 1 + MAX_LAYER_POOL_DEPTH];
        let initialized = &mut initialized_buf[..=max_depth];
        let mut stats = RecordCounters {
            clamped: skipped,
            verts: 0,
            indices: 0,
        };
        self.segment.clear();
        self.current_frame_submits = 0;
        self.record_primitives(&scene.primitives[..max_cmds], &env, initialized, &mut stats);
        if !initialized[0] && root_clear.is_some() {
            let _ = self
                .segment
                .ensure_draw_pass(0, initialized, root_clear, None);
        }
        submit_recorded_segment(
            self,
            ctx,
            SubmitTarget {
                view: out_view,
                format: out_format,
                vp_size,
                sampleable: out_is_sampleable,
            },
            use_sc,
            SegmentSubmitPhase::Final,
        );
        self.last_frame_submit_count = self.current_frame_submits;
        self.layer_pool.trim_idle(idle_layer_pool_cap(ctx));
        build_wgpu_frame_stats(max_cmds, skipped, &stats)
    }

    pub(crate) fn prepare_scene_targets(
        &mut self,
        ctx: &GpuContext,
        scene: &PaintScene,
        prep: SceneTargetPrep,
        limits: &GpuResourceLimits,
    ) -> (usize, usize, bool) {
        let SceneTargetPrep {
            out_format,
            out_is_sampleable,
            root_load,
            vp_size: (vw, vh),
            surface_scale,
        } = prep;
        let clear_root = root_load == RootLoadOp::Clear;
        crate::gpu_context::lock_unpoisoned(&ctx.atlas)
            .packer
            .advance_epoch();
        let max_cmds = scene
            .primitives
            .len()
            .min(limits.max_draw_commands_per_frame);
        let prims = &scene.primitives[..max_cmds];
        let max_depth = (max_layer_nesting(prims)
            + usize::from(scene_has_rounded_canvas_clip(prims, surface_scale)))
        .min(MAX_LAYER_POOL_DEPTH);
        self.layer_pool.ensure_count(
            ctx.device(),
            &ctx.aux_bgl,
            max_depth,
            (vw, vh),
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let use_swapchain_scene = clear_root
            && scene_uses_backdrop_blur(prims)
            && (!out_is_sampleable || out_format.has_srgb_suffix());
        if use_swapchain_scene {
            ensure_swapchain_scene(
                &mut self.swapchain_scene,
                ctx,
                (vw, vh),
                wgpu::TextureFormat::Rgba8Unorm,
            );
        }
        (max_cmds, max_depth, use_swapchain_scene)
    }
}

pub(crate) fn scene_uses_backdrop_blur(prims: &[DrawPrimitive]) -> bool {
    prims.iter().any(|p| {
        matches!(
            p,
            DrawPrimitive::StyledBox { backdrop_blur_px, opacity, .. }
                if *backdrop_blur_px > 0.5 && *opacity > 0.0
        )
    })
}

pub(crate) fn scene_uses_stencil_clip(prims: &[DrawPrimitive]) -> bool {
    prims.iter().any(|p| {
        matches!(
            p,
            DrawPrimitive::PushLayer {
                clip_path: Some(_),
                ..
            }
        )
    })
}

fn scene_has_rounded_canvas_clip(prims: &[DrawPrimitive], surface_scale: f32) -> bool {
    prims.iter().any(|p| {
        matches!(
            p,
            DrawPrimitive::CanvasBatch { clip: Some(_), clip_radius, clip_radii, opacity, .. }
                if (clip_radii.iter().copied().fold(*clip_radius, f32::max) * surface_scale) > 0.5
                    && *opacity > 0.0
        )
    })
}

fn max_layer_nesting(prims: &[DrawPrimitive]) -> usize {
    let (mut cur, mut max_d) = (0_usize, 0_usize);
    for p in prims {
        match p {
            DrawPrimitive::PushLayer { .. } => {
                cur += 1;
                max_d = max_d.max(cur);
            }
            DrawPrimitive::PopLayer => cur = cur.saturating_sub(1),
            _ => {}
        }
    }
    max_d.min(MAX_LAYER_POOL_DEPTH)
}

fn ensure_swapchain_scene(
    slot: &mut Option<OffscreenLayerTarget>,
    ctx: &GpuContext,
    size: (u32, u32),
    format: wgpu::TextureFormat,
) {
    if slot
        .as_ref()
        .is_none_or(|s| s.size != size || s.format != format)
    {
        if let Some(old) = slot.take() {
            old.destroy();
            crate::gpu_context::poll_device_maintenance(ctx.device());
        }
        let (tex, view, aux_bg) = create_sampleable_target(
            ctx.device(),
            &ctx.aux_bgl,
            size.0,
            size.1,
            format,
            wgpu::TextureUsages::empty(),
        );
        *slot = Some(OffscreenLayerTarget {
            size,
            format,
            _tex: tex,
            view,
            aux_bg,
            blur_src_bg: None,
        });
    }
}
