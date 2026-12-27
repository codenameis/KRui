//! Render-pass item encoding, aux bind-group resolution, scissor clamping, and premultiplied clear.

use crate::gpu_context::GpuContext;
use crate::lean_instance::LeanQuadInstance;
use crate::sdf_instance::SdfQuadInstance;
use crate::tessellate_vertex::GpuVertex;
use crate::wgpu_frame_resources::{clamp_scissor, AuxBinding, PassDrawItem, WgpuFrameResources};
use crate::wgpu_pipeline::FormatPipelines;
use krui_style::Color;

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
struct PassBufferSizes {
    lean_bytes: u64,
    sdf_bytes: u64,
    v_bytes: u64,
    i_bytes: u64,
}

pub(super) fn encode_draw_pass(
    encoder: &mut wgpu::CommandEncoder,
    res: &WgpuFrameResources,
    ctx: &GpuContext,
    pass: DrawPassCtx<'_>,
    items: &[PassDrawItem],
) {
    let load = match pass.load_clear {
        Some(c) => wgpu::LoadOp::Clear(premul_clear_color(c, pass.target_is_srgb)),
        None => wgpu::LoadOp::Load,
    };
    let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("KRui DrawPass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: pass.view,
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
    let sizes = PassBufferSizes {
        lean_bytes: (res.segment.lean_instances.len() * std::mem::size_of::<LeanQuadInstance>())
            as u64,
        sdf_bytes: (res.segment.effects_instances.len() * std::mem::size_of::<SdfQuadInstance>())
            as u64,
        v_bytes: (res.segment.canvas_verts.len() * std::mem::size_of::<GpuVertex>()) as u64,
        i_bytes: (res.segment.canvas_indices.len() * std::mem::size_of::<u32>()) as u64,
    };
    let (vw, vh) = pass.vp_size;
    rpass.set_viewport(0.0, 0.0, vw as f32, vh as f32, 0.0, 1.0);
    for item in items {
        encode_pass_draw_item(&mut rpass, item, res, ctx, (&pass, sizes));
    }
}

fn encode_pass_draw_item<'a>(
    rpass: &mut wgpu::RenderPass<'a>,
    item: &PassDrawItem,
    res: &'a WgpuFrameResources,
    ctx: &'a GpuContext,
    (pass, sizes): (&DrawPassCtx<'a>, PassBufferSizes),
) {
    let (pipes, atlas_bg) = (pass.pipes, pass.atlas_bg);
    let PassBufferSizes {
        lean_bytes,
        sdf_bytes,
        v_bytes,
        i_bytes,
    } = sizes;
    let ((vw, vh), pass_scissor) = (pass.vp_size, pass.pass_scissor);
    match item {
        PassDrawItem::LeanBatch { range } => {
            let Some([sx, sy, sw, sh]) = clamp_scissor(pass_scissor, vw, vh) else {
                return;
            };
            rpass.set_pipeline(&pipes.lean_pipeline);
            rpass.set_bind_group(0, atlas_bg, &[]);
            rpass.set_bind_group(1, &res.frame_uniform_bg, &[]);
            rpass.set_vertex_buffer(0, res.lean_buf.slice(0..lean_bytes));
            rpass.set_scissor_rect(sx, sy, sw, sh);
            rpass.draw(0..6, range.clone());
        }
        PassDrawItem::SdfBatch { range, aux } => {
            let Some(sdf_buf) = res.sdf_buf.as_ref() else {
                return;
            };
            let Some([sx, sy, sw, sh]) = clamp_scissor(pass_scissor, vw, vh) else {
                return;
            };
            let aux_bg = resolve_aux_bg(res, ctx, *aux);
            let pipe =
                pipes.effects_pipeline(ctx.device(), ctx.effects_shader(), ctx.pipeline_layout());
            rpass.set_pipeline(pipe);
            rpass.set_bind_group(0, atlas_bg, &[]);
            rpass.set_bind_group(1, aux_bg, &[]);
            rpass.set_vertex_buffer(0, sdf_buf.slice(0..sdf_bytes));
            rpass.set_scissor_rect(sx, sy, sw, sh);
            rpass.draw(0..6, range.clone());
        }
        PassDrawItem::Canvas {
            index_range,
            base_vertex,
            scissor,
        } => {
            let (Some(vbuf), Some(ibuf)) = (res.canvas_vbuf.as_ref(), res.canvas_ibuf.as_ref())
            else {
                return;
            };
            let Some(root_clip) = clamp_scissor(pass_scissor, vw, vh) else {
                return;
            };
            let Some(item_clip) = clamp_scissor(*scissor, vw, vh) else {
                return;
            };
            let Some([sx, sy, sw, sh]) = intersect_scissors(item_clip, root_clip) else {
                return;
            };
            let canvas_pipe =
                pipes.canvas_pipeline(ctx.device(), ctx.shader(), ctx.pipeline_layout());
            rpass.set_pipeline(canvas_pipe);
            rpass.set_bind_group(0, atlas_bg, &[]);
            rpass.set_bind_group(1, &ctx.dummy_aux_bg, &[]);
            rpass.set_vertex_buffer(0, vbuf.slice(0..v_bytes));
            rpass.set_index_buffer(ibuf.slice(0..i_bytes), wgpu::IndexFormat::Uint32);
            rpass.set_scissor_rect(sx, sy, sw, sh);
            rpass.draw_indexed(index_range.clone(), *base_vertex, 0..1);
        }
    }
}

pub(super) fn resolve_aux_bg<'a>(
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

fn intersect_scissors(a: [u32; 4], b: [u32; 4]) -> Option<[u32; 4]> {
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

pub(super) fn premul_clear_color(c: Color, target_is_srgb: bool) -> wgpu::Color {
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

#[cfg(test)]
mod tests {
    use super::{clamp_scissor, intersect_scissors};

    #[test]
    fn clamp_scissor_rejects_out_of_bounds_and_clamps_partial() {
        assert_eq!(clamp_scissor(Some([250, 0, 20, 20]), 200, 150), None);
        assert_eq!(clamp_scissor(Some([0, 150, 20, 20]), 200, 150), None);
        assert_eq!(
            clamp_scissor(Some([190, 140, 30, 30]), 200, 150),
            Some([190, 140, 10, 10])
        );
        assert_eq!(clamp_scissor(None, 200, 150), Some([0, 0, 200, 150]));
        assert_eq!(clamp_scissor(None, 0, 150), None);
        assert_eq!(clamp_scissor(Some([200, 0, 10, 10]), 200, 150), None);
        assert_eq!(intersect_scissors([10, 10, 50, 50], [80, 10, 20, 20]), None);
        assert_eq!(
            intersect_scissors([10, 10, 50, 50], [30, 20, 40, 20]),
            Some([30, 20, 30, 20])
        );
    }
}
