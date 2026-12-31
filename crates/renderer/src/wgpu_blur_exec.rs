//! DualKawase blur target preparation and render-pass encoding for `WgpuFrameResources`.

use crate::blur_pass::{AllocatedBlurChain, BlurSourceKind, BlurStep, BlurTargetKind};
use crate::gpu_context::GpuContext;
use crate::wgpu_frame_resources::WgpuFrameResources;

#[derive(Clone, Copy)]
pub(crate) struct BlurOutputSpec<'a> {
    pub(crate) view: &'a wgpu::TextureView,
    pub(crate) view_cache_key: Option<u64>,
    pub(crate) size: (u32, u32),
    pub(crate) use_swapchain_scene: bool,
    pub(crate) sampleable: bool,
}

pub(crate) fn prepare_blur_resources(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    out: BlurOutputSpec<'_>,
) {
    let BlurOutputSpec {
        view: out_view,
        view_cache_key,
        size: (vw, vh),
        use_swapchain_scene,
        sampleable: out_is_sampleable,
    } = out;
    if res.segment.blur_count == 0 {
        return;
    }
    res.mark_blur_used();
    if res
        .blur_targets
        .needs_rebuild((vw, vh), res.segment.blur_count)
    {
        res.root_blur_src_bg = None;
        if let Some(sc) = &mut res.swapchain_scene {
            sc.blur_src_bg = None;
        }
        for layer in &mut res.layer_pool.layers {
            layer.blur_src_bg = None;
        }
    }
    let blur = ctx.blur();
    let chain = res.blur_targets.ensure(
        ctx.device(),
        blur,
        &ctx.aux_bgl,
        (vw, vh),
        res.segment.blur_count,
    );
    ctx.queue()
        .write_buffer(&chain.uniform_buf, 0, &res.segment.blur_uniform_bytes);
    let epoch = chain.uniform_buf_epoch;
    if use_swapchain_scene {
        if let Some(sc) = &mut res.swapchain_scene
            && sc.blur_src_bg.as_ref().map(|(e, _)| *e) != Some(epoch)
        {
            let bg = blur.create_source_bind_group(ctx.device(), &sc.view, &chain.uniform_buf);
            sc.blur_src_bg = Some((epoch, bg));
        }
    } else if out_is_sampleable {
        let want_key = view_cache_key.map(|vk| (epoch, vk));
        if want_key.is_none() || res.root_blur_src_bg.as_ref().map(|(k, _)| *k) != want_key {
            let bg = blur.create_source_bind_group(ctx.device(), out_view, &chain.uniform_buf);
            res.root_blur_src_bg = Some(((epoch, view_cache_key.unwrap_or(0)), bg));
        }
    } else {
        res.root_blur_src_bg = None;
    }
    for layer in &mut res.layer_pool.layers {
        if layer.blur_src_bg.as_ref().map(|(e, _)| *e) != Some(epoch) {
            let bg = blur.create_source_bind_group(ctx.device(), &layer.view, &chain.uniform_buf);
            layer.blur_src_bg = Some((epoch, bg));
        }
    }
}

pub(crate) fn encode_blur_step(
    encoder: &mut wgpu::CommandEncoder,
    res: &WgpuFrameResources,
    ctx: &GpuContext,
    chain: &AllocatedBlurChain,
    step: &BlurStep,
    use_swapchain_scene: bool,
) -> bool {
    let (dst_view, (dw, dh)) = match step.dst {
        BlurTargetKind::HalfA => (
            &chain.half_a_view,
            (
                (chain.full_size.0 / 2).max(1),
                (chain.full_size.1 / 2).max(1),
            ),
        ),
        BlurTargetKind::HalfB => (
            &chain.half_b_view,
            (
                (chain.full_size.0 / 2).max(1),
                (chain.full_size.1 / 2).max(1),
            ),
        ),
        BlurTargetKind::Quarter => (
            &chain.quarter_view,
            (
                (chain.full_size.0 / 4).max(1),
                (chain.full_size.1 / 4).max(1),
            ),
        ),
    };
    let sx = (step.uv_rect[0] * dw as f32).floor().max(0.0) as u32;
    let sy = (step.uv_rect[1] * dh as f32).floor().max(0.0) as u32;
    let ex = (step.uv_rect[2] * dw as f32).ceil().min(dw as f32) as u32;
    let ey = (step.uv_rect[3] * dh as f32).ceil().min(dh as f32) as u32;
    let Some(src_bg) = resolve_blur_source_bg(res, chain, step.src, use_swapchain_scene) else {
        return false;
    };
    let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("KRui DualKawase Pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: dst_view,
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
    crate::hot_path_counters::record_render_pass();
    if ex > sx && ey > sy {
        let blur = ctx.blur();
        let pipe = if step.is_upsample {
            &blur.upsample_pipeline
        } else {
            &blur.downsample_pipeline
        };
        rpass.set_pipeline(pipe);
        rpass.set_bind_group(0, src_bg, &[step.dynamic_offset]);
        rpass.set_scissor_rect(sx, sy, ex - sx, ey - sy);
        crate::hot_path_counters::record_draw_call();
        rpass.draw(0..3, 0..1);
    }
    true
}

fn resolve_blur_source_bg<'a>(
    res: &'a WgpuFrameResources,
    chain: &'a AllocatedBlurChain,
    src: BlurSourceKind,
    use_swapchain_scene: bool,
) -> Option<&'a wgpu::BindGroup> {
    match src {
        BlurSourceKind::ActiveTarget(0) => {
            if use_swapchain_scene {
                Some(&res.swapchain_scene.as_ref()?.blur_src_bg.as_ref()?.1)
            } else {
                Some(&res.root_blur_src_bg.as_ref()?.1)
            }
        }
        BlurSourceKind::ActiveTarget(tid) => {
            Some(&res.layer_pool.layers.get(tid - 1)?.blur_src_bg.as_ref()?.1)
        }
        BlurSourceKind::HalfA => Some(&chain.half_a_src_bg),
        BlurSourceKind::HalfB => Some(&chain.half_b_src_bg),
        BlurSourceKind::Quarter => Some(&chain.quarter_src_bg),
    }
}
