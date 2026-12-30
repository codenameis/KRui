//! Render-pass item encoding, aux bind-group resolution, scissor clamping, and premultiplied clear.

use crate::gpu_context::GpuContext;
use crate::lean_instance::LeanQuadInstance;
use crate::sdf_instance::SdfQuadInstance;
use crate::tessellate_vertex::GpuVertex;
use crate::wgpu_frame_resources::{AuxBinding, PassDrawItem, WgpuFrameResources, clamp_scissor};
use crate::wgpu_pipeline::FormatPipelines;
use krui_style::Color;

pub(super) struct DrawPassCtx<'a> {
    pub(super) pipes: &'a FormatPipelines,
    pub(super) atlas_bg: &'a wgpu::BindGroup,
    pub(super) view: &'a wgpu::TextureView,
    pub(super) load_clear: Option<Color>,
    pub(super) target_is_srgb: bool,
    pub(super) vp_size: (u32, u32),
    pub(super) ignore_item_scissor: bool,
}

#[derive(Clone, Copy)]
struct PassBufferSizes {
    lean_bytes: u64,
    sdf_bytes: u64,
    v_bytes: u64,
    i_bytes: u64,
}

#[derive(Default)]
struct PassStateCache {
    pipeline: Option<usize>,
    bg1: Option<usize>,
    vbuf: Option<(usize, u64)>,
    ibuf_bound: bool,
    scissor: Option<[u32; 4]>,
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
    crate::hot_path_counters::record_render_pass();
    let (vw, vh) = pass.vp_size;
    rpass.set_viewport(0.0, 0.0, vw as f32, vh as f32, 0.0, 1.0);
    rpass.set_bind_group(0, pass.atlas_bg, &[]);
    let mut state = PassStateCache::default();
    for item in items {
        encode_pass_draw_item(&mut rpass, item, res, ctx, (&pass, sizes, &mut state));
    }
}

fn bind_pipeline_cached<'a>(
    rpass: &mut wgpu::RenderPass<'a>,
    state: &mut PassStateCache,
    pipe: &'a wgpu::RenderPipeline,
) {
    let key = std::ptr::from_ref(pipe) as usize;
    if state.pipeline != Some(key) {
        rpass.set_pipeline(pipe);
        state.pipeline = Some(key);
        crate::hot_path_counters::record_state_bind();
    } else {
        crate::hot_path_counters::record_state_bind_hit();
    }
}

fn bind_bg1_cached<'a>(
    rpass: &mut wgpu::RenderPass<'a>,
    state: &mut PassStateCache,
    bg: &'a wgpu::BindGroup,
) {
    let key = std::ptr::from_ref(bg) as usize;
    if state.bg1 != Some(key) {
        rpass.set_bind_group(1, bg, &[]);
        state.bg1 = Some(key);
        crate::hot_path_counters::record_state_bind();
    } else {
        crate::hot_path_counters::record_state_bind_hit();
    }
}

fn bind_vbuf_cached<'a>(
    rpass: &mut wgpu::RenderPass<'a>,
    state: &mut PassStateCache,
    buf: &'a wgpu::Buffer,
    len_bytes: u64,
) {
    let key = (std::ptr::from_ref(buf) as usize, len_bytes);
    if state.vbuf != Some(key) {
        rpass.set_vertex_buffer(0, buf.slice(0..len_bytes));
        state.vbuf = Some(key);
        crate::hot_path_counters::record_state_bind();
    } else {
        crate::hot_path_counters::record_state_bind_hit();
    }
}

fn bind_scissor_cached(
    rpass: &mut wgpu::RenderPass<'_>,
    state: &mut PassStateCache,
    rect: [u32; 4],
) {
    if state.scissor != Some(rect) {
        rpass.set_scissor_rect(rect[0], rect[1], rect[2], rect[3]);
        state.scissor = Some(rect);
    }
}

fn encode_pass_draw_item<'a>(
    rpass: &mut wgpu::RenderPass<'a>,
    item: &PassDrawItem,
    res: &'a WgpuFrameResources,
    ctx: &'a GpuContext,
    (pass, sizes, state): (&DrawPassCtx<'a>, PassBufferSizes, &mut PassStateCache),
) {
    let pipes = pass.pipes;
    let PassBufferSizes {
        lean_bytes,
        sdf_bytes,
        v_bytes,
        i_bytes,
    } = sizes;
    let (vw, vh) = pass.vp_size;
    match item {
        PassDrawItem::LeanBatch { range, scissor } => {
            let eff = scissor.filter(|_| !pass.ignore_item_scissor);
            let Some(sc) = clamp_scissor(eff, vw, vh) else {
                return;
            };
            bind_pipeline_cached(rpass, state, &pipes.lean_pipeline);
            bind_bg1_cached(rpass, state, &res.frame_uniform_bg);
            bind_vbuf_cached(rpass, state, &res.lean_buf, lean_bytes);
            bind_scissor_cached(rpass, state, sc);
            crate::hot_path_counters::record_draw_call();
            rpass.draw(0..6, range.clone());
        }
        PassDrawItem::SdfBatch {
            range,
            aux,
            scissor,
        } => {
            let Some(sdf_buf) = res.sdf_buf.as_ref() else {
                return;
            };
            let eff = scissor.filter(|_| !pass.ignore_item_scissor);
            let Some(sc) = clamp_scissor(eff, vw, vh) else {
                return;
            };
            let aux_bg = resolve_aux_bg(res, ctx, *aux);
            let pipe =
                pipes.effects_pipeline(ctx.device(), ctx.effects_shader(), ctx.pipeline_layout());
            bind_pipeline_cached(rpass, state, pipe);
            bind_bg1_cached(rpass, state, aux_bg);
            bind_vbuf_cached(rpass, state, sdf_buf, sdf_bytes);
            bind_scissor_cached(rpass, state, sc);
            crate::hot_path_counters::record_draw_call();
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
            let Some(sc) = clamp_scissor(*scissor, vw, vh) else {
                return;
            };
            let canvas_pipe =
                pipes.canvas_pipeline(ctx.device(), ctx.shader(), ctx.pipeline_layout());
            bind_pipeline_cached(rpass, state, canvas_pipe);
            bind_bg1_cached(rpass, state, &ctx.dummy_aux_bg);
            bind_vbuf_cached(rpass, state, vbuf, v_bytes);
            if !state.ibuf_bound {
                rpass.set_index_buffer(ibuf.slice(0..i_bytes), wgpu::IndexFormat::Uint32);
                state.ibuf_bound = true;
            }
            bind_scissor_cached(rpass, state, sc);
            crate::hot_path_counters::record_draw_call();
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
    use super::clamp_scissor;
    use crate::wgpu_frame_resources::intersect_scissors;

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
