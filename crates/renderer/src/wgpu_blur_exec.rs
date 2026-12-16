//! DualKawase blur target preparation and render-pass encoding for `WgpuFrameResources`.

use crate::blur_pass::{AllocatedBlurChain, BlurSourceKind, BlurStep, BlurTargetKind};
use crate::gpu_context::GpuContext;
use crate::wgpu_compositor::WgpuFrameResources;

pub(crate) fn prepare_blur_resources(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    out_view: &wgpu::TextureView,
    (vw, vh): (u32, u32),
    use_swapchain_scene: bool,
) {
    if res.segment.blur_count == 0 {
        return;
    }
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
    let chain = res.blur_targets.ensure(
        ctx.device(),
        &ctx.blur,
        &ctx.aux_bgl,
        (vw, vh),
        res.segment.blur_count,
    );
    ctx.queue()
        .write_buffer(&chain.uniform_buf, 0, &res.segment.blur_uniform_bytes);
    let epoch = chain.uniform_buf_epoch;
    if use_swapchain_scene {
        if let Some(sc) = &mut res.swapchain_scene {
            if sc.blur_src_bg.as_ref().map(|(e, _)| *e) != Some(epoch) {
                let bg =
                    ctx.blur
                        .create_source_bind_group(ctx.device(), &sc.view, &chain.uniform_buf);
                sc.blur_src_bg = Some((epoch, bg));
            }
        }
    } else {
        let bg = ctx
            .blur
            .create_source_bind_group(ctx.device(), out_view, &chain.uniform_buf);
        res.root_blur_src_bg = Some((epoch, bg));
    }
    for layer in &mut res.layer_pool.layers {
        if layer.blur_src_bg.as_ref().map(|(e, _)| *e) != Some(epoch) {
            let bg =
                ctx.blur
                    .create_source_bind_group(ctx.device(), &layer.view, &chain.uniform_buf);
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
) {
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
    let src_bg = resolve_blur_source_bg(res, chain, step.src, use_swapchain_scene);
    let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("KRui DualKawase Pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: dst_view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    });
    if ex > sx && ey > sy {
        let pipe = if step.is_upsample {
            &ctx.blur.upsample_pipeline
        } else {
            &ctx.blur.downsample_pipeline
        };
        rpass.set_pipeline(pipe);
        rpass.set_bind_group(0, src_bg, &[step.dynamic_offset]);
        rpass.set_scissor_rect(sx, sy, ex - sx, ey - sy);
        rpass.draw(0..3, 0..1);
    }
}

#[expect(
    clippy::expect_used,
    reason = "Blur bind groups are populated during prepare_blur_resources"
)]
fn resolve_blur_source_bg<'a>(
    res: &'a WgpuFrameResources,
    chain: &'a AllocatedBlurChain,
    src: BlurSourceKind,
    use_swapchain_scene: bool,
) -> &'a wgpu::BindGroup {
    match src {
        BlurSourceKind::ActiveTarget(0) => {
            if use_swapchain_scene {
                &res.swapchain_scene
                    .as_ref()
                    .expect("swapchain scene")
                    .blur_src_bg
                    .as_ref()
                    .expect("sc blur bg")
                    .1
            } else {
                &res.root_blur_src_bg.as_ref().expect("root blur bg").1
            }
        }
        BlurSourceKind::ActiveTarget(tid) => {
            &res.layer_pool.layers[tid - 1]
                .blur_src_bg
                .as_ref()
                .expect("layer blur bg")
                .1
        }
        BlurSourceKind::HalfA => &chain.half_a_src_bg,
        BlurSourceKind::HalfB => &chain.half_b_src_bg,
        BlurSourceKind::Quarter => &chain.quarter_src_bg,
    }
}
