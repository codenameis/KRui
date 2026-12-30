//! Dual-Kawase multi-pass GPU backdrop blur pipeline and pooled offscreen `PushLayer` targets.

mod layer_pool;

use crate::wgpu_pipeline::create_sampleable_target;
pub(crate) use layer_pool::{LayerTargetPool, OffscreenLayerTarget, next_offscreen_target_key};
use std::num::NonZeroU64;

/// Device-shared Dual-Kawase downsample + upsample pipelines (`blur.wgsl`).
pub(crate) struct BlurPipelineShared {
    pub bgl: wgpu::BindGroupLayout,
    pub sampler: wgpu::Sampler,
    pub downsample_pipeline: wgpu::RenderPipeline,
    pub upsample_pipeline: wgpu::RenderPipeline,
    pub uniform_align: u32,
}

impl BlurPipelineShared {
    pub fn new(device: &wgpu::Device) -> Self {
        let uniform_align = device.limits().min_uniform_buffer_offset_alignment.max(256);
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("KRui DualKawase BindGroupLayout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: NonZeroU64::new(16),
                    },
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("KRui DualKawase Linear Sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("KRui DualKawase Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("blur.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("KRui DualKawase PipelineLayout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let downsample_pipeline = compile_blur_pass(device, &shader, &layout, "fs_downsample");
        let upsample_pipeline = compile_blur_pass(device, &shader, &layout, "fs_upsample");
        Self {
            bgl,
            sampler,
            downsample_pipeline,
            upsample_pipeline,
            uniform_align,
        }
    }

    pub fn create_source_bind_group(
        &self,
        device: &wgpu::Device,
        src_view: &wgpu::TextureView,
        uniform_buf: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("KRui DualKawase Source BindGroup"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: uniform_buf,
                        offset: 0,
                        size: NonZeroU64::new(16),
                    }),
                },
            ],
        })
    }
}

fn compile_blur_pass(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    fs_entry: &str,
) -> wgpu::RenderPipeline {
    crate::hot_path_counters::record_pipeline_created();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(fs_entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_blur"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs_entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// Single blur render pass step inside a Dual-Kawase pyramid execution.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BlurStep {
    pub is_upsample: bool,
    pub src: BlurSourceKind,
    pub dst: BlurTargetKind,
    pub dynamic_offset: u32,
    pub uv_rect: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlurSourceKind {
    ActiveTarget(usize),
    HalfA,
    HalfB,
    Quarter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlurTargetKind {
    HalfA,
    HalfB,
    Quarter,
}

pub(crate) struct AllocatedBlurChain {
    pub full_size: (u32, u32),
    pub _half_a_tex: wgpu::Texture,
    pub half_a_view: wgpu::TextureView,
    pub half_a_src_bg: wgpu::BindGroup,
    pub _half_b_tex: wgpu::Texture,
    pub half_b_view: wgpu::TextureView,
    pub half_b_src_bg: wgpu::BindGroup,
    pub half_b_aux_bg: wgpu::BindGroup,
    pub _quarter_tex: wgpu::Texture,
    pub quarter_view: wgpu::TextureView,
    pub quarter_src_bg: wgpu::BindGroup,
    pub uniform_buf: wgpu::Buffer,
    pub uniform_slot_cap: usize,
    pub uniform_buf_epoch: u64,
}

impl AllocatedBlurChain {
    pub(crate) fn destroy(self) {
        let Self {
            _half_a_tex,
            half_a_view,
            half_a_src_bg,
            _half_b_tex,
            half_b_view,
            half_b_src_bg,
            half_b_aux_bg,
            _quarter_tex,
            quarter_view,
            quarter_src_bg,
            uniform_buf,
            ..
        } = self;
        drop(half_a_src_bg);
        drop(half_b_src_bg);
        drop(half_b_aux_bg);
        drop(quarter_src_bg);
        drop(half_a_view);
        drop(half_b_view);
        drop(quarter_view);
        _half_a_tex.destroy();
        _half_b_tex.destroy();
        _quarter_tex.destroy();
        uniform_buf.destroy();
    }
}

/// Lazily allocated Dual-Kawase ping-pong render targets (`0` bytes allocated on non-blur themes).
#[derive(Default)]
pub(crate) struct BlurChainTargets {
    pub chain: Option<AllocatedBlurChain>,
    epoch_counter: u64,
}

impl BlurChainTargets {
    pub fn needs_rebuild(&self, (vw, vh): (u32, u32), required_slots: usize) -> bool {
        let slots = required_slots.max(16).next_power_of_two();
        match &self.chain {
            Some(c) => c.full_size != (vw, vh) || c.uniform_slot_cap < slots,
            None => true,
        }
    }

    pub fn ensure(
        &mut self,
        device: &wgpu::Device,
        shared: &BlurPipelineShared,
        aux_bgl: &wgpu::BindGroupLayout,
        (vw, vh): (u32, u32),
        required_slots: usize,
    ) -> &AllocatedBlurChain {
        let slots = required_slots.max(16).next_power_of_two();
        let reuse_textures = self.chain.as_ref().is_some_and(|c| c.full_size == (vw, vh));
        if !reuse_textures {
            if let Some(old) = self.chain.take() {
                old.destroy();
                drop(device.poll(wgpu::PollType::Poll));
            }
            self.epoch_counter = self.epoch_counter.wrapping_add(1);
            let epoch = self.epoch_counter;
            return self.chain.get_or_insert_with(|| {
                allocate_blur_chain(device, shared, aux_bgl, (vw, vh), slots, epoch)
            });
        }
        if self
            .chain
            .as_ref()
            .is_some_and(|c| c.uniform_slot_cap < slots)
        {
            self.epoch_counter = self.epoch_counter.wrapping_add(1);
            let epoch = self.epoch_counter;
            if let Some(chain) = &mut self.chain {
                let new_uniform = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("KRui DualKawase Dynamic Uniforms"),
                    size: (slots as u64) * (shared.uniform_align as u64),
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let ha_bg =
                    shared.create_source_bind_group(device, &chain.half_a_view, &new_uniform);
                let hb_bg =
                    shared.create_source_bind_group(device, &chain.half_b_view, &new_uniform);
                let q_bg =
                    shared.create_source_bind_group(device, &chain.quarter_view, &new_uniform);
                let old_buf = std::mem::replace(&mut chain.uniform_buf, new_uniform);
                chain.half_a_src_bg = ha_bg;
                chain.half_b_src_bg = hb_bg;
                chain.quarter_src_bg = q_bg;
                chain.uniform_slot_cap = slots;
                chain.uniform_buf_epoch = epoch;
                old_buf.destroy();
            }
        }
        let fallback_epoch = self.epoch_counter;
        self.chain.get_or_insert_with(|| {
            allocate_blur_chain(device, shared, aux_bgl, (vw, vh), slots, fallback_epoch)
        })
    }

    pub fn destroy_idle(&mut self) {
        if let Some(old) = self.chain.take() {
            old.destroy();
        }
    }
}

fn allocate_blur_chain(
    device: &wgpu::Device,
    shared: &BlurPipelineShared,
    aux_bgl: &wgpu::BindGroupLayout,
    (vw, vh): (u32, u32),
    slots: usize,
    epoch: u64,
) -> AllocatedBlurChain {
    let half = ((vw / 2).max(1), (vh / 2).max(1));
    let quarter = ((vw / 4).max(1), (vh / 4).max(1));
    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("KRui DualKawase Dynamic Uniforms"),
        size: (slots as u64) * (shared.uniform_align as u64),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mk = |w, h| {
        create_sampleable_target(
            device,
            aux_bgl,
            w,
            h,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::empty(),
        )
    };
    let (ha_t, ha_v, _) = mk(half.0, half.1);
    let (hb_t, hb_v, hb_aux) = mk(half.0, half.1);
    let (q_t, q_v, _) = mk(quarter.0, quarter.1);
    let ha_bg = shared.create_source_bind_group(device, &ha_v, &uniform_buf);
    let hb_bg = shared.create_source_bind_group(device, &hb_v, &uniform_buf);
    let q_bg = shared.create_source_bind_group(device, &q_v, &uniform_buf);
    AllocatedBlurChain {
        full_size: (vw, vh),
        _half_a_tex: ha_t,
        half_a_view: ha_v,
        half_a_src_bg: ha_bg,
        _half_b_tex: hb_t,
        half_b_view: hb_v,
        half_b_src_bg: hb_bg,
        half_b_aux_bg: hb_aux,
        _quarter_tex: q_t,
        quarter_view: q_v,
        quarter_src_bg: q_bg,
        uniform_buf,
        uniform_slot_cap: slots,
        uniform_buf_epoch: epoch,
    }
}

struct KawasePlanner<'a> {
    steps: &'a mut Vec<BlurStep>,
    buf: &'a mut Vec<u8>,
    align: u32,
    uv_rect: [f32; 4],
}

impl KawasePlanner<'_> {
    fn down(&mut self, src: BlurSourceKind, dst: BlurTargetKind, texel: (f32, f32), scale: f32) {
        self.push(false, src, dst, texel, scale);
    }

    fn up(&mut self, src: BlurSourceKind, dst: BlurTargetKind, texel: (f32, f32), scale: f32) {
        self.push(true, src, dst, texel, scale);
    }

    fn push(
        &mut self,
        is_upsample: bool,
        src: BlurSourceKind,
        dst: BlurTargetKind,
        texel: (f32, f32),
        scale: f32,
    ) {
        let dynamic_offset = push_blur_uniform(self.buf, self.align, texel.0, texel.1, scale);
        self.steps.push(BlurStep {
            is_upsample,
            src,
            dst,
            dynamic_offset,
            uv_rect: self.uv_rect,
        });
    }
}

#[derive(Clone, Copy)]
pub(crate) struct DualKawasePlanRequest {
    pub(crate) src_target_id: usize,
    pub(crate) vp_size: (u32, u32),
    pub(crate) box_bounds: [f32; 4],
    pub(crate) blur_phys_px: f32,
    pub(crate) uniform_align: u32,
}

/// Appends the Dual-Kawase downsample + upsample steps for `req.blur_phys_px` into `steps` and `uniform_bytes`.
pub(crate) fn plan_dual_kawase_steps(
    req: DualKawasePlanRequest,
    uniform_bytes: &mut Vec<u8>,
    steps: &mut Vec<BlurStep>,
) {
    let DualKawasePlanRequest {
        src_target_id,
        vp_size: (vw, vh),
        box_bounds,
        blur_phys_px,
        uniform_align,
    } = req;
    use BlurSourceKind as S;
    use BlurTargetKind as T;
    let full_tex = (1.0 / vw as f32, 1.0 / vh as f32);
    let half_tex = (1.0 / (vw / 2).max(1) as f32, 1.0 / (vh / 2).max(1) as f32);
    let quarter_tex = (1.0 / (vw / 4).max(1) as f32, 1.0 / (vh / 4).max(1) as f32);
    let r = if blur_phys_px.is_finite() {
        blur_phys_px.clamp(0.5, 64.0)
    } else {
        0.5
    };
    let s1 = (r / 8.0).clamp(0.65, 2.5);
    let pad = crate::damage_expand::dual_kawase_blur_pad_px(blur_phys_px, 1.0)
        + dual_kawase_pyramid_reach_px(r, s1)
        + 2.0;
    let uv_rect = if box_bounds.iter().all(|b| b.is_finite()) {
        [
            ((box_bounds[0] - pad) * full_tex.0).clamp(0.0, 1.0),
            ((box_bounds[1] - pad) * full_tex.1).clamp(0.0, 1.0),
            ((box_bounds[2] + pad) * full_tex.0).clamp(0.0, 1.0),
            ((box_bounds[3] + pad) * full_tex.1).clamp(0.0, 1.0),
        ]
    } else {
        [0.0, 0.0, 1.0, 1.0]
    };
    let mut p = KawasePlanner {
        steps,
        buf: uniform_bytes,
        align: uniform_align,
        uv_rect,
    };
    p.down(S::ActiveTarget(src_target_id), T::HalfA, full_tex, s1);
    if r <= 5.0 {
        p.up(S::HalfA, T::HalfB, half_tex, s1);
        return;
    }
    p.down(S::HalfA, T::Quarter, half_tex, s1);
    if r > 18.0 {
        let s2 = ((r - 12.0) / 10.0).clamp(1.0, 2.8);
        p.up(S::Quarter, T::HalfB, quarter_tex, s2);
        p.down(S::HalfB, T::Quarter, half_tex, s2);
    }
    p.up(S::Quarter, T::HalfB, quarter_tex, s1);
}

fn dual_kawase_pyramid_reach_px(r: f32, s1: f32) -> f32 {
    if r <= 5.0 {
        6.0 * s1
    } else if r <= 18.0 {
        14.0 * s1
    } else {
        let s2 = ((r - 12.0) / 10.0).clamp(1.0, 2.8);
        14.0 * s1 + 12.0 * s2
    }
}

fn push_blur_uniform(buf: &mut Vec<u8>, align: u32, tx: f32, ty: f32, scale: f32) -> u32 {
    let offset = buf.len() as u32;
    let stride = align.max(16) as usize;
    buf.resize(buf.len() + stride, 0);
    let slot = &mut buf[offset as usize..offset as usize + 16];
    slot[0..4].copy_from_slice(&tx.to_le_bytes());
    slot[4..8].copy_from_slice(&ty.to_le_bytes());
    slot[8..12].copy_from_slice(&scale.to_le_bytes());
    slot[12..16].copy_from_slice(&0.0_f32.to_le_bytes());
    offset
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_dual_kawase_expands_uv_rect_by_pyramid_reach() {
        for r in [4.0_f32, 10.0, 64.0] {
            let mut buf = Vec::new();
            let mut steps = Vec::new();
            plan_dual_kawase_steps(
                DualKawasePlanRequest {
                    src_target_id: 1,
                    vp_size: (1000, 1000),
                    box_bounds: [400.0, 400.0, 500.0, 500.0],
                    blur_phys_px: r,
                    uniform_align: 256,
                },
                &mut buf,
                &mut steps,
            );
            let s1 = (r / 8.0).clamp(0.65, 2.5);
            let expected_pad = crate::damage_expand::dual_kawase_blur_pad_px(r, 1.0)
                + dual_kawase_pyramid_reach_px(r, s1)
                + 2.0;
            let expected_u0 = ((400.0 - expected_pad) / 1000.0).clamp(0.0, 1.0);
            let base_u0 = ((400.0 - crate::damage_expand::dual_kawase_blur_pad_px(r, 1.0))
                / 1000.0)
                .clamp(0.0, 1.0);
            assert!(!steps.is_empty());
            assert!(steps[0].uv_rect[0] < base_u0);
            assert!((steps[0].uv_rect[0] - expected_u0).abs() < 1e-6);
        }
    }
}
