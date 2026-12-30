//! GPU command encoder submission for `WgpuFrameResources` recorded segments.

mod pass_encode;

use crate::gpu_context::GpuContext;
use crate::sdf_instance::{SdfQuadInstance, SurfaceFrameTransform};
use crate::wgpu_blur_exec::{BlurOutputSpec, prepare_blur_resources};
use crate::wgpu_frame_resources::{SegmentOp, WgpuFrameResources};
use crate::wgpu_pipeline::FormatPipelines;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SegmentSubmitPhase {
    Intermediate,
    Final,
}

#[derive(Clone, Copy)]
pub(crate) struct SubmitTarget<'a> {
    pub(crate) view: &'a wgpu::TextureView,
    pub(crate) view_cache_key: Option<u64>,
    pub(crate) format: wgpu::TextureFormat,
    pub(crate) vp_size: (u32, u32),
    pub(crate) sampleable: bool,
}

pub(crate) fn submit_recorded_segment(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    target: SubmitTarget<'_>,
    use_swapchain_scene: bool,
    phase: SegmentSubmitPhase,
) {
    submit_recorded_segment_with_pending_scroll(res, ctx, target, use_swapchain_scene, phase, None);
}

pub(crate) fn submit_recorded_segment_with_pending_scroll(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    target: SubmitTarget<'_>,
    use_swapchain_scene: bool,
    phase: SegmentSubmitPhase,
    pending_scroll: Option<(&wgpu::Texture, &[krui_scene::ScrollShiftHint])>,
) {
    let is_final_segment = phase == SegmentSubmitPhase::Final;
    let SubmitTarget {
        view: out_view,
        view_cache_key,
        format: out_format,
        vp_size: (vw, vh),
        sampleable: out_is_sampleable,
    } = target;
    let flush_scroll = (!res.pending_shifts_flushed)
        .then_some(pending_scroll)
        .flatten()
        .filter(|(_, shifts)| !shifts.is_empty());
    if res.segment.ops.is_empty()
        && flush_scroll.is_none()
        && !(is_final_segment && use_swapchain_scene)
    {
        return;
    }
    let final_blit_idx = (is_final_segment && use_swapchain_scene)
        .then(|| push_swapchain_blit_instance(res, vw, vh))
        .flatten();
    let atlas_bg = upload_atlas_and_geometry_buffers(res, ctx, (vw, vh));
    prepare_blur_resources(
        res,
        ctx,
        BlurOutputSpec {
            view: out_view,
            view_cache_key,
            size: (vw, vh),
            use_swapchain_scene,
            sampleable: out_is_sampleable,
        },
    );
    crate::wgpu_compositor_effects::ensure_stencil_target_if_needed(res, ctx, (vw, vh));

    let desc = wgpu::CommandEncoderDescriptor {
        label: Some("KRui Phase4 Compositor Encoder"),
    };
    let mut encoder = ctx.device().create_command_encoder(&desc);
    if let Some((tex, shifts)) = flush_scroll {
        res.shift_scratch.encode_scroll_shifts(
            &mut encoder,
            ctx.device(),
            (tex, (vw, vh), out_format),
            shifts,
        );
        res.pending_shifts_flushed = true;
    }
    encode_segment_ops_into_encoder(
        &mut encoder,
        (res, ctx),
        &atlas_bg,
        target,
        use_swapchain_scene,
        final_blit_idx,
    );
    ctx.queue().submit(std::iter::once(encoder.finish()));
    res.current_frame_submits = res.current_frame_submits.saturating_add(1);
    if view_cache_key.is_none() {
        res.root_blur_src_bg = None;
    }
}

/// Encodes all currently recorded ops (plus optional swapchain blit) into an existing encoder.
pub(crate) fn encode_segment_ops_into_encoder(
    encoder: &mut wgpu::CommandEncoder,
    (res, ctx): (&WgpuFrameResources, &GpuContext),
    atlas_bg: &wgpu::BindGroup,
    target: SubmitTarget<'_>,
    use_swapchain_scene: bool,
    final_blit_idx: Option<u32>,
) {
    let SubmitTarget {
        view: out_view,
        view_cache_key: _,
        format: out_format,
        vp_size: (vw, vh),
        sampleable: _,
    } = target;
    let needs_rgba_layer = use_swapchain_scene
        || res.segment.ops.iter().any(|op| match op {
            SegmentOp::DrawPass { target_id, .. }
            | SegmentOp::StencilClipComposite { target_id, .. } => *target_id != 0,
            SegmentOp::BlurChain { .. } => true,
        });
    let out_pipes = ctx.pipelines_for(out_format);
    let layer_pipes = if !needs_rgba_layer {
        None
    } else if out_format == wgpu::TextureFormat::Rgba8Unorm {
        Some(Arc::clone(&out_pipes))
    } else {
        Some(ctx.pipelines_for(wgpu::TextureFormat::Rgba8Unorm))
    };
    let seg_ctx = SegmentEncodeCtx {
        out_pipes: &out_pipes,
        layer_pipes: layer_pipes.as_deref(),
        atlas_bg,
        out_view,
        out_format,
        vp_size: (vw, vh),
        use_swapchain_scene,
    };
    for op_idx in 0..res.segment.ops.len() {
        encode_segment_op(encoder, res, ctx, &seg_ctx, op_idx);
    }
    if let Some(blit_idx) = final_blit_idx
        && let Some(sc) = res.swapchain_scene.as_ref()
    {
        encode_aux_blit_to_view(
            encoder,
            AuxBlitSpec {
                res,
                ctx,
                atlas_bg,
                aux_bg: &sc.aux_bg,
                pipes: &out_pipes,
                out_view,
                blit_idx,
            },
        );
    }
}

/// Named parameters for full-screen swapchain aux-texture blits.
pub(crate) struct AuxBlitSpec<'a> {
    pub(crate) res: &'a WgpuFrameResources,
    pub(crate) ctx: &'a GpuContext,
    pub(crate) atlas_bg: &'a wgpu::BindGroup,
    pub(crate) aux_bg: &'a wgpu::BindGroup,
    pub(crate) pipes: &'a FormatPipelines,
    pub(crate) out_view: &'a wgpu::TextureView,
    pub(crate) blit_idx: u32,
}

/// Blits an `aux_bg` texture full-screen into `out_view` using format `out_format`.
pub(crate) fn encode_aux_blit_to_view(encoder: &mut wgpu::CommandEncoder, spec: AuxBlitSpec<'_>) {
    let Some(sdf_buf) = spec.res.sdf_buf.as_ref() else {
        return;
    };
    let sdf_bytes =
        (spec.res.segment.effects_instances.len() * std::mem::size_of::<SdfQuadInstance>()) as u64;
    let pipe = spec.pipes.effects_pipeline(
        spec.ctx.device(),
        spec.ctx.effects_shader(),
        spec.ctx.pipeline_layout(),
    );
    let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("KRui Swapchain Blit"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: spec.out_view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    rpass.set_pipeline(pipe);
    rpass.set_bind_group(0, spec.atlas_bg, &[]);
    rpass.set_bind_group(1, spec.aux_bg, &[]);
    rpass.set_vertex_buffer(0, sdf_buf.slice(0..sdf_bytes));
    crate::hot_path_counters::record_render_pass();
    crate::hot_path_counters::record_draw_call();
    rpass.draw(0..6, spec.blit_idx..spec.blit_idx + 1);
}

pub(crate) fn prepare_segment_for_encoder(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    out: BlurOutputSpec<'_>,
) -> Arc<wgpu::BindGroup> {
    let atlas_bg = upload_atlas_and_geometry_buffers(res, ctx, out.size);
    prepare_blur_resources(res, ctx, out);
    crate::wgpu_compositor_effects::ensure_stencil_target_if_needed(res, ctx, out.size);
    atlas_bg
}

pub(crate) fn push_swapchain_blit_instance(
    res: &mut WgpuFrameResources,
    vw: u32,
    vh: u32,
) -> Option<u32> {
    let sf = SurfaceFrameTransform {
        surface_scale: 1.0,
        glyph_raster_scale: 1.0,
        phys_w: vw as f32,
        phys_h: vh as f32,
    };
    SdfQuadInstance::composite_layer(
        crate::sdf_instance_layers::CompositeLayerSpec {
            clip: None,
            clip_radius: 0.0,
            clip_radii_raw: [0.0; 4],
            local_clip: None,
            drawn_bounds: Some([0.0, 0.0, sf.phys_w, sf.phys_h]),
            opacity: 1.0,
            filter: krui_style::CssFilterEffect::IDENTITY,
        },
        sf,
    )
    .map(|inst| {
        let idx = res.segment.effects_instances.len() as u32;
        res.segment.effects_instances.push(inst);
        idx
    })
}

mod aux_blit;
use self::aux_blit::{SegmentEncodeCtx, encode_segment_op, upload_atlas_and_geometry_buffers};
