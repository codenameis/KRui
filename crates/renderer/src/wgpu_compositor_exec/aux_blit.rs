//! Atlas/geometry buffer upload and per-op segment command encoding helpers.

use super::pass_encode::{encode_draw_pass, premul_clear_color, resolve_aux_bg};
use crate::gpu_context::GpuContext;
use crate::lean_instance::FrameUniform;
use crate::wgpu_blur_exec::encode_blur_step;
use crate::wgpu_compositor::frame_resources::{AuxBinding, SegmentOp, WgpuFrameResources};
use crate::wgpu_pipeline::{
    create_canvas_buffers, create_lean_buffer, create_sdf_buffer, FormatPipelines,
};
use krui_style::Color;
use std::sync::Arc;

pub(super) fn upload_atlas_and_geometry_buffers(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    (vw, vh): (u32, u32),
) -> Arc<wgpu::BindGroup> {
    let (mask_dim, color_dim) = ctx.atlas_dims();
    let fu = FrameUniform::new(vw as f32, vh as f32, mask_dim, color_dim);
    if res.last_frame_uniform != Some(fu) {
        ctx.queue()
            .write_buffer(&res.frame_uniform_buf, 0, bytemuck::bytes_of(&fu));
        res.last_frame_uniform = Some(fu);
    }
    let atlas_bg = {
        let mut guard = crate::gpu_context::lock_unpoisoned(&ctx.atlas);
        guard.sync_and_upload(ctx.device(), ctx.queue(), &ctx.atlas_bgl)
    };
    let need_lean = res.segment.lean_instances.len();
    if need_lean > res.lean_cap {
        res.lean_buf.destroy();
        res.lean_cap = res.lean_cap.max(need_lean.next_power_of_two()).max(64);
        res.lean_buf = create_lean_buffer(ctx.device(), res.lean_cap);
    }
    if need_lean > 0 {
        ctx.queue().write_buffer(
            &res.lean_buf,
            0,
            bytemuck::cast_slice(&res.segment.lean_instances),
        );
    }
    let need_sdf = res.segment.effects_instances.len();
    if need_sdf > 0 {
        if res.sdf_buf.is_none() || need_sdf > res.sdf_cap {
            if let Some(old) = res.sdf_buf.take() {
                old.destroy();
            }
            res.sdf_cap = res.sdf_cap.max(need_sdf.next_power_of_two()).max(64);
            res.sdf_buf = Some(create_sdf_buffer(ctx.device(), res.sdf_cap));
        }
        if let Some(sdf_buf) = res.sdf_buf.as_ref() {
            ctx.queue().write_buffer(
                sdf_buf,
                0,
                bytemuck::cast_slice(&res.segment.effects_instances),
            );
        }
    }
    let need_v = res.segment.canvas_verts.len();
    let need_i = res.segment.canvas_indices.len();
    if need_v > 0 && need_i > 0 {
        if res.canvas_vbuf.is_none()
            || res.canvas_ibuf.is_none()
            || need_v > res.canvas_v_cap
            || need_i > res.canvas_i_cap
        {
            if let Some(old) = res.canvas_vbuf.take() {
                old.destroy();
            }
            if let Some(old) = res.canvas_ibuf.take() {
                old.destroy();
            }
            res.canvas_v_cap = res.canvas_v_cap.max(need_v.next_power_of_two()).max(64);
            res.canvas_i_cap = res.canvas_i_cap.max(need_i.next_power_of_two()).max(64);
            let (v, i) = create_canvas_buffers(ctx.device(), res.canvas_v_cap, res.canvas_i_cap);
            res.canvas_vbuf = Some(v);
            res.canvas_ibuf = Some(i);
        }
        if let (Some(vbuf), Some(ibuf)) = (res.canvas_vbuf.as_ref(), res.canvas_ibuf.as_ref()) {
            ctx.queue()
                .write_buffer(vbuf, 0, bytemuck::cast_slice(&res.segment.canvas_verts));
            ctx.queue()
                .write_buffer(ibuf, 0, bytemuck::cast_slice(&res.segment.canvas_indices));
        }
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

pub(super) struct SegmentEncodeCtx<'a> {
    pub(super) out_pipes: &'a FormatPipelines,
    pub(super) layer_pipes: Option<&'a FormatPipelines>,
    pub(super) atlas_bg: &'a wgpu::BindGroup,
    pub(super) out_view: &'a wgpu::TextureView,
    pub(super) out_format: wgpu::TextureFormat,
    pub(super) vp_size: (u32, u32),
    pub(super) use_swapchain_scene: bool,
}

struct StencilOpSpec {
    target_id: usize,
    load_clear: Option<krui_style::Color>,
    mask_index_range: std::ops::Range<u32>,
    mask_base_vertex: i32,
    sdf_inst_idx: u32,
    aux: AuxBinding,
    root_scissor: Option<[u32; 4]>,
}

pub(super) struct DrawPassCtx<'a> {
    pub(super) pipes: &'a FormatPipelines,
    pub(super) atlas_bg: &'a wgpu::BindGroup,
    pub(super) view: &'a wgpu::TextureView,
    pub(super) load_clear: Option<Color>,
    pub(super) target_is_srgb: bool,
    pub(super) vp_size: (u32, u32),
    pub(super) pass_scissor: Option<[u32; 4]>,
}

#[derive(Clone, Copy)]
pub(super) struct PassBufferSizes {
    pub(super) lean_bytes: u64,
    pub(super) sdf_bytes: u64,
    pub(super) v_bytes: u64,
    pub(super) i_bytes: u64,
}

pub(super) fn encode_segment_op(
    encoder: &mut wgpu::CommandEncoder,
    res: &WgpuFrameResources,
    ctx: &GpuContext,
    seg_ctx: &SegmentEncodeCtx<'_>,
    op_idx: usize,
) {
    let pipes = (seg_ctx.out_pipes, seg_ctx.layer_pipes);
    match &res.segment.ops[op_idx] {
        SegmentOp::DrawPass {
            target_id,
            load_clear,
            pass_scissor,
            items,
        } => {
            let Some((view, pass_pipes, target_srgb)) = resolve_segment_target(
                res,
                seg_ctx.out_view,
                seg_ctx.out_format,
                pipes,
                *target_id,
                seg_ctx.use_swapchain_scene,
            ) else {
                return;
            };
            let eff_scissor =
                pass_scissor.filter(|_| *target_id == 0 && !seg_ctx.use_swapchain_scene);
            encode_draw_pass(
                encoder,
                res,
                ctx,
                DrawPassCtx {
                    pipes: pass_pipes,
                    atlas_bg: seg_ctx.atlas_bg,
                    view,
                    load_clear: *load_clear,
                    target_is_srgb: target_srgb,
                    vp_size: seg_ctx.vp_size,
                    pass_scissor: eff_scissor,
                },
                items,
            );
        }
        SegmentOp::BlurChain { steps } => {
            let Some(chain) = res.blur_targets.chain.as_ref() else {
                return;
            };
            for step in steps {
                if !encode_blur_step(encoder, res, ctx, chain, step, seg_ctx.use_swapchain_scene) {
                    break;
                }
            }
        }
        SegmentOp::StencilClipComposite {
            target_id,
            load_clear,
            pass_scissor,
            mask_index_range,
            mask_base_vertex,
            sdf_inst_idx,
            aux,
        } => encode_stencil_clip_op(
            encoder,
            res,
            ctx,
            seg_ctx,
            StencilOpSpec {
                target_id: *target_id,
                load_clear: *load_clear,
                mask_index_range: mask_index_range.clone(),
                mask_base_vertex: *mask_base_vertex,
                sdf_inst_idx: *sdf_inst_idx,
                aux: *aux,
                root_scissor: *pass_scissor,
            },
        ),
    }
}

fn encode_stencil_clip_op(
    encoder: &mut wgpu::CommandEncoder,
    res: &WgpuFrameResources,
    ctx: &GpuContext,
    seg_ctx: &SegmentEncodeCtx<'_>,
    op: StencilOpSpec,
) {
    let Some((view, pass_pipes, target_srgb)) = resolve_segment_target(
        res,
        seg_ctx.out_view,
        seg_ctx.out_format,
        (seg_ctx.out_pipes, seg_ctx.layer_pipes),
        op.target_id,
        seg_ctx.use_swapchain_scene,
    ) else {
        return;
    };
    let pass_scissor = op
        .root_scissor
        .filter(|_| op.target_id == 0 && !seg_ctx.use_swapchain_scene);
    let aux_bg = resolve_aux_bg(res, ctx, op.aux);
    let (vw, vh) = seg_ctx.vp_size;
    crate::wgpu_compositor_wave4::encode_stencil_clip_composite(
        encoder,
        res,
        ctx,
        crate::wgpu_compositor_wave4::StencilCompositeSpec {
            pipes: pass_pipes,
            view,
            load_clear: op.load_clear,
            mask_idx_range: op.mask_index_range,
            mask_base_v: op.mask_base_vertex,
            sdf_idx: op.sdf_inst_idx,
            atlas_bg: seg_ctx.atlas_bg,
            aux_bg,
            target_is_srgb: target_srgb,
            vp_size: (vw, vh),
            scissor: pass_scissor,
        },
        premul_clear_color,
    );
}
