//! GPU command encoder submission for `WgpuFrameResources` recorded segments.

use crate::gpu_context::GpuContext;
use crate::sdf_instance::{SdfQuadInstance, SurfaceFrameTransform};
use crate::tessellate::GpuVertex;
use crate::wgpu_blur_exec::{encode_blur_step, prepare_blur_resources};
use crate::wgpu_compositor::frame_resources::{
    AuxBinding, PassDrawItem, SegmentOp, WgpuFrameResources,
};
use crate::wgpu_pipeline::{create_sdf_and_canvas_buffers, FormatPipelines};
use krui_style::Color;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SegmentSubmitPhase {
    Intermediate,
    Final,
}

#[derive(Clone, Copy)]
pub(crate) struct SubmitTarget<'a> {
    pub(crate) view: &'a wgpu::TextureView,
    pub(crate) format: wgpu::TextureFormat,
    pub(crate) vp_size: (u32, u32),
}

pub(crate) fn submit_recorded_segment(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    target: SubmitTarget<'_>,
    use_swapchain_scene: bool,
    phase: SegmentSubmitPhase,
) {
    submit_recorded_segment_with_scissor(res, ctx, target, use_swapchain_scene, phase, None);
}

pub(crate) fn submit_recorded_segment_with_scissor(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    target: SubmitTarget<'_>,
    use_swapchain_scene: bool,
    phase: SegmentSubmitPhase,
    root_scissor: Option<[u32; 4]>,
) {
    let is_final_segment = phase == SegmentSubmitPhase::Final;
    let SubmitTarget {
        view: out_view,
        format: out_format,
        vp_size: (vw, vh),
    } = target;
    if res.segment.ops.is_empty() && !(is_final_segment && use_swapchain_scene) {
        return;
    }
    let final_blit_idx = (is_final_segment && use_swapchain_scene)
        .then(|| push_swapchain_blit_instance(res, vw, vh))
        .flatten();
    let atlas_bg = upload_atlas_and_geometry_buffers(res, ctx);
    prepare_blur_resources(res, ctx, out_view, (vw, vh), use_swapchain_scene);
    crate::wgpu_compositor_wave4::ensure_stencil_target_if_needed(res, ctx, (vw, vh));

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
    let desc = wgpu::CommandEncoderDescriptor {
        label: Some("KRui Phase4 Compositor Encoder"),
    };
    let mut encoder = ctx.device().create_command_encoder(&desc);
    for op_idx in 0..res.segment.ops.len() {
        encode_segment_op(
            &mut encoder,
            res,
            ctx,
            (&out_pipes, layer_pipes.as_deref(), &atlas_bg),
            out_view,
            out_format,
            (vw, vh),
            use_swapchain_scene,
            root_scissor,
            op_idx,
        );
    }
    if let Some(blit_idx) = final_blit_idx {
        if let Some(sc) = res.swapchain_scene.as_ref() {
            encode_aux_blit_to_view(
                &mut encoder,
                (res, ctx),
                (&atlas_bg, &sc.aux_bg),
                &out_pipes,
                out_view,
                blit_idx,
            );
        }
    }
    ctx.queue().submit(std::iter::once(encoder.finish()));
    res.root_blur_src_bg = None;
}

/// Blits an `aux_bg` texture full-screen into `out_view` using format `out_format`.
pub(crate) fn blit_aux_to_view(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    aux_bg: &wgpu::BindGroup,
    out_view: &wgpu::TextureView,
    out_format: wgpu::TextureFormat,
    (vw, vh): (u32, u32),
) {
    res.segment.clear();
    let Some(blit_idx) = push_swapchain_blit_instance(res, vw, vh) else {
        return;
    };
    let atlas_bg = upload_atlas_and_geometry_buffers(res, ctx);
    let out_pipes = ctx.pipelines_for(out_format);
    let mut encoder = ctx
        .device()
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("KRui Persistent Target Present Blit"),
        });
    encode_aux_blit_to_view(
        &mut encoder,
        (res, ctx),
        (&atlas_bg, aux_bg),
        &out_pipes,
        out_view,
        blit_idx,
    );
    ctx.queue().submit(std::iter::once(encoder.finish()));
}

fn push_swapchain_blit_instance(res: &mut WgpuFrameResources, vw: u32, vh: u32) -> Option<u32> {
    let sf = SurfaceFrameTransform {
        surface_scale: 1.0,
        glyph_raster_scale: 1.0,
        phys_w: vw as f32,
        phys_h: vh as f32,
    };
    SdfQuadInstance::composite_layer(
        None,
        0.0,
        [0.0; 4],
        None,
        Some([0.0, 0.0, sf.phys_w, sf.phys_h]),
        1.0,
        krui_style::CssFilterEffect::IDENTITY,
        sf,
    )
    .map(|inst| {
        let idx = res.segment.instances.len() as u32;
        res.segment.instances.push(inst);
        idx
    })
}

fn upload_atlas_and_geometry_buffers(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
) -> Arc<wgpu::BindGroup> {
    let atlas_bg = {
        let mut guard = crate::gpu_context::lock_unpoisoned(&ctx.atlas);
        guard.sync_and_upload(ctx.device(), ctx.queue(), &ctx.atlas_bgl)
    };
    let need_sdf = res.segment.instances.len();
    let need_v = res.segment.canvas_verts.len();
    let need_i = res.segment.canvas_indices.len();
    if need_sdf > res.sdf_cap || need_v > res.canvas_v_cap || need_i > res.canvas_i_cap {
        res.sdf_buf.destroy();
        res.canvas_vbuf.destroy();
        res.canvas_ibuf.destroy();
        res.sdf_cap = res.sdf_cap.max(need_sdf.next_power_of_two()).max(64);
        res.canvas_v_cap = res.canvas_v_cap.max(need_v.next_power_of_two()).max(64);
        res.canvas_i_cap = res.canvas_i_cap.max(need_i.next_power_of_two()).max(64);
        let (s, v, i) = create_sdf_and_canvas_buffers(
            ctx.device(),
            res.sdf_cap,
            res.canvas_v_cap,
            res.canvas_i_cap,
        );
        res.sdf_buf = s;
        res.canvas_vbuf = v;
        res.canvas_ibuf = i;
    }
    if !res.segment.instances.is_empty() {
        ctx.queue().write_buffer(
            &res.sdf_buf,
            0,
            bytemuck::cast_slice(&res.segment.instances),
        );
    }
    if !res.segment.canvas_verts.is_empty() && !res.segment.canvas_indices.is_empty() {
        ctx.queue().write_buffer(
            &res.canvas_vbuf,
            0,
            bytemuck::cast_slice(&res.segment.canvas_verts),
        );
        ctx.queue().write_buffer(
            &res.canvas_ibuf,
            0,
            bytemuck::cast_slice(&res.segment.canvas_indices),
        );
    }
    atlas_bg
}

fn resolve_segment_target<'a>(
    res: &'a WgpuFrameResources,
    out_view: &'a wgpu::TextureView,
    out_format: wgpu::TextureFormat,
    (out_pipes, layer_pipes): (&'a FormatPipelines, Option<&'a FormatPipelines>),
    target_id: usize,
    use_swapchain_scene: bool,
) -> Option<(&'a wgpu::TextureView, &'a FormatPipelines, bool)> {
    let direct_root = target_id == 0 && !use_swapchain_scene;
    let view = if direct_root {
        out_view
    } else if target_id == 0 {
        &res.swapchain_scene.as_ref()?.view
    } else {
        &res.layer_pool.layers.get(target_id - 1)?.view
    };
    let pipes = if direct_root {
        out_pipes
    } else {
        layer_pipes.unwrap_or(out_pipes)
    };
    Some((view, pipes, direct_root && out_format.has_srgb_suffix()))
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal render-pass encoder delegates explicit segment state without wrapper structs"
)]
fn encode_segment_op(
    encoder: &mut wgpu::CommandEncoder,
    res: &WgpuFrameResources,
    ctx: &GpuContext,
    (out_pipes, layer_pipes, atlas_bg): (
        &FormatPipelines,
        Option<&FormatPipelines>,
        &wgpu::BindGroup,
    ),
    out_view: &wgpu::TextureView,
    out_format: wgpu::TextureFormat,
    (vw, vh): (u32, u32),
    use_swapchain_scene: bool,
    root_scissor: Option<[u32; 4]>,
    op_idx: usize,
) {
    let pipes = (out_pipes, layer_pipes);
    match &res.segment.ops[op_idx] {
        SegmentOp::DrawPass {
            target_id,
            load_clear,
            items,
        } => {
            let Some((view, pass_pipes, target_srgb)) = resolve_segment_target(
                res,
                out_view,
                out_format,
                pipes,
                *target_id,
                use_swapchain_scene,
            ) else {
                return;
            };
            let pass_scissor = root_scissor.filter(|_| *target_id == 0 && !use_swapchain_scene);
            encode_draw_pass(
                encoder,
                res,
                ctx,
                (pass_pipes, atlas_bg),
                view,
                *load_clear,
                target_srgb,
                items,
                (vw, vh),
                pass_scissor,
            );
        }
        SegmentOp::BlurChain { steps } => {
            let Some(chain) = res.blur_targets.chain.as_ref() else {
                return;
            };
            for step in steps {
                encode_blur_step(encoder, res, ctx, chain, step, use_swapchain_scene);
            }
        }
        SegmentOp::StencilClipComposite {
            target_id,
            load_clear,
            mask_index_range,
            mask_base_vertex,
            sdf_inst_idx,
            aux,
        } => encode_stencil_clip_op(
            encoder,
            res,
            ctx,
            (out_pipes, layer_pipes, atlas_bg),
            out_view,
            out_format,
            (vw, vh),
            use_swapchain_scene,
            root_scissor,
            (
                *target_id,
                *load_clear,
                mask_index_range.clone(),
                *mask_base_vertex,
                *sdf_inst_idx,
                *aux,
            ),
        ),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal render-pass helper forwards explicit stencil composite parameters"
)]
fn encode_stencil_clip_op(
    encoder: &mut wgpu::CommandEncoder,
    res: &WgpuFrameResources,
    ctx: &GpuContext,
    (out_pipes, layer_pipes, atlas_bg): (
        &FormatPipelines,
        Option<&FormatPipelines>,
        &wgpu::BindGroup,
    ),
    out_view: &wgpu::TextureView,
    out_format: wgpu::TextureFormat,
    (vw, vh): (u32, u32),
    use_swapchain_scene: bool,
    root_scissor: Option<[u32; 4]>,
    (target_id, load_clear, mask_index_range, mask_base_vertex, sdf_inst_idx, aux): (
        usize,
        Option<krui_style::Color>,
        std::ops::Range<u32>,
        i32,
        u32,
        AuxBinding,
    ),
) {
    let Some((view, pass_pipes, target_srgb)) = resolve_segment_target(
        res,
        out_view,
        out_format,
        (out_pipes, layer_pipes),
        target_id,
        use_swapchain_scene,
    ) else {
        return;
    };
    let pass_scissor = root_scissor.filter(|_| target_id == 0 && !use_swapchain_scene);
    let aux_bg = resolve_aux_bg(res, ctx, aux);
    crate::wgpu_compositor_wave4::encode_stencil_clip_composite(
        encoder,
        res,
        ctx,
        pass_pipes,
        view,
        (
            load_clear,
            mask_index_range,
            mask_base_vertex,
            sdf_inst_idx,
            atlas_bg,
            aux_bg,
        ),
        (target_srgb, vw, vh),
        pass_scissor,
        premul_clear_color,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn encode_draw_pass(
    encoder: &mut wgpu::CommandEncoder,
    res: &WgpuFrameResources,
    ctx: &GpuContext,
    (pipes, atlas_bg): (&FormatPipelines, &wgpu::BindGroup),
    view: &wgpu::TextureView,
    load_clear: Option<Color>,
    target_is_srgb: bool,
    items: &[PassDrawItem],
    (vw, vh): (u32, u32),
    pass_scissor: Option<[u32; 4]>,
) {
    let load = match load_clear {
        Some(c) => wgpu::LoadOp::Clear(premul_clear_color(c, target_is_srgb)),
        None => wgpu::LoadOp::Load,
    };
    let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("KRui DrawPass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let sizes = (
        (res.segment.instances.len() * std::mem::size_of::<SdfQuadInstance>()) as u64,
        (res.segment.canvas_verts.len() * std::mem::size_of::<GpuVertex>()) as u64,
        (res.segment.canvas_indices.len() * std::mem::size_of::<u32>()) as u64,
    );
    rpass.set_viewport(0.0, 0.0, vw as f32, vh as f32, 0.0, 1.0);
    for item in items {
        encode_pass_draw_item(
            &mut rpass,
            item,
            res,
            ctx,
            (pipes, atlas_bg),
            sizes,
            (vw, vh),
            pass_scissor,
        );
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal GPU draw item encoder takes explicit pass, buffers, and scissor bounds"
)]
fn encode_pass_draw_item<'a>(
    rpass: &mut wgpu::RenderPass<'a>,
    item: &PassDrawItem,
    res: &'a WgpuFrameResources,
    ctx: &'a GpuContext,
    (pipes, atlas_bg): (&'a FormatPipelines, &'a wgpu::BindGroup),
    (sdf_bytes, v_bytes, i_bytes): (u64, u64, u64),
    (vw, vh): (u32, u32),
    pass_scissor: Option<[u32; 4]>,
) {
    match item {
        PassDrawItem::SdfBatch {
            range,
            aux,
            needs_effects,
        } => {
            let [sx, sy, sw, sh] = pass_scissor.unwrap_or([0, 0, vw, vh]);
            let aux_bg = resolve_aux_bg(res, ctx, *aux);
            let pipe = if *needs_effects {
                pipes.effects_pipeline(ctx.device(), ctx.effects_shader(), ctx.pipeline_layout())
            } else {
                &pipes.lean_pipeline
            };
            rpass.set_pipeline(pipe);
            rpass.set_bind_group(0, atlas_bg, &[]);
            rpass.set_bind_group(1, aux_bg, &[]);
            rpass.set_vertex_buffer(0, res.sdf_buf.slice(0..sdf_bytes));
            rpass.set_scissor_rect(sx, sy, sw, sh);
            rpass.draw(0..6, range.clone());
        }
        PassDrawItem::Canvas {
            index_range,
            base_vertex,
            scissor,
        } => {
            let Some([sx, sy, sw, sh]) =
                intersect_scissors(clamp_scissor(*scissor, vw, vh), pass_scissor)
            else {
                return;
            };
            let canvas_pipe =
                pipes.canvas_pipeline(ctx.device(), ctx.shader(), ctx.pipeline_layout());
            rpass.set_pipeline(canvas_pipe);
            rpass.set_bind_group(0, atlas_bg, &[]);
            rpass.set_bind_group(1, &ctx.dummy_aux_bg, &[]);
            rpass.set_vertex_buffer(0, res.canvas_vbuf.slice(0..v_bytes));
            rpass.set_index_buffer(res.canvas_ibuf.slice(0..i_bytes), wgpu::IndexFormat::Uint32);
            rpass.set_scissor_rect(sx, sy, sw, sh);
            rpass.draw_indexed(index_range.clone(), *base_vertex, 0..1);
        }
    }
}

fn encode_aux_blit_to_view(
    encoder: &mut wgpu::CommandEncoder,
    (res, ctx): (&WgpuFrameResources, &GpuContext),
    (atlas_bg, aux_bg): (&wgpu::BindGroup, &wgpu::BindGroup),
    pipes: &FormatPipelines,
    out_view: &wgpu::TextureView,
    blit_idx: u32,
) {
    let sdf_bytes = (res.segment.instances.len() * std::mem::size_of::<SdfQuadInstance>()) as u64;
    let pipe = pipes.effects_pipeline(ctx.device(), ctx.effects_shader(), ctx.pipeline_layout());
    let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("KRui Swapchain Blit"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: out_view,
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
    rpass.set_bind_group(0, atlas_bg, &[]);
    rpass.set_bind_group(1, aux_bg, &[]);
    rpass.set_vertex_buffer(0, res.sdf_buf.slice(0..sdf_bytes));
    rpass.draw(0..6, blit_idx..blit_idx + 1);
}

fn resolve_aux_bg<'a>(
    res: &'a WgpuFrameResources,
    ctx: &'a GpuContext,
    aux: AuxBinding,
) -> &'a wgpu::BindGroup {
    match aux {
        AuxBinding::Dummy => &ctx.dummy_aux_bg,
        AuxBinding::BlurredHalfB => res
            .blur_targets
            .chain
            .as_ref()
            .map_or(&ctx.dummy_aux_bg, |c| &c.half_b_aux_bg),
        AuxBinding::Layer(idx) => &res.layer_pool.layers[idx].aux_bg,
        AuxBinding::Custom(idx) => &res.segment.aux_bind_groups[idx],
    }
}

fn clamp_scissor(scissor: Option<[u32; 4]>, vw: u32, vh: u32) -> Option<[u32; 4]> {
    let [sx, sy, sw, sh] = scissor.unwrap_or([0, 0, vw, vh]);
    let x0 = sx.min(vw.saturating_sub(1));
    let y0 = sy.min(vh.saturating_sub(1));
    let w = sw.min(vw.saturating_sub(x0));
    let h = sh.min(vh.saturating_sub(y0));
    (w > 0 && h > 0).then_some([x0, y0, w, h])
}

fn intersect_scissors(a: Option<[u32; 4]>, b: Option<[u32; 4]>) -> Option<[u32; 4]> {
    let a = a?;
    let Some(b) = b else {
        return Some(a);
    };
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = a[0].saturating_add(a[2]).min(b[0].saturating_add(b[2]));
    let y1 = a[1].saturating_add(a[3]).min(b[1].saturating_add(b[3]));
    let w = x1.saturating_sub(x0);
    let h = y1.saturating_sub(y0);
    (w > 0 && h > 0).then_some([x0, y0, w, h])
}

fn srgb_ch_to_linear_f64(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn premul_clear_color(c: Color, target_is_srgb: bool) -> wgpu::Color {
    let arr = c.to_f32_array();
    let (mut r, mut g, mut b, a) = (arr[0] as f64, arr[1] as f64, arr[2] as f64, arr[3] as f64);
    if target_is_srgb {
        r = srgb_ch_to_linear_f64(r);
        g = srgb_ch_to_linear_f64(g);
        b = srgb_ch_to_linear_f64(b);
    }
    wgpu::Color {
        r: r * a,
        g: g * a,
        b: b * a,
        a,
    }
}
