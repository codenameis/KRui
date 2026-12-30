//! Vertex buffer layouts, premultiplied pipeline builder, and target/buffer allocators for `wgpu_pipeline`.

use crate::lean_instance::{LEAN_INSTANCE_ATTRIBUTES, LeanQuadInstance};
use crate::sdf_instance::{SDF_INSTANCE_ATTRIBUTES, SdfQuadInstance};
use crate::tessellate_vertex::GpuVertex;

const CANVAS_VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 3] = [
    wgpu::VertexAttribute {
        offset: 0,
        shader_location: 0,
        format: wgpu::VertexFormat::Float32x2,
    },
    wgpu::VertexAttribute {
        offset: 8,
        shader_location: 1,
        format: wgpu::VertexFormat::Float32x2,
    },
    wgpu::VertexAttribute {
        offset: 16,
        shader_location: 2,
        format: wgpu::VertexFormat::Float32x4,
    },
];

pub(super) fn lean_vbuf_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<LeanQuadInstance>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &LEAN_INSTANCE_ATTRIBUTES,
    }
}

pub(super) fn sdf_vbuf_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<SdfQuadInstance>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &SDF_INSTANCE_ATTRIBUTES,
    }
}

pub(super) fn canvas_vbuf_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<GpuVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &CANVAS_VERTEX_ATTRIBUTES,
    }
}

pub(super) fn depth_stencil_state(
    face: wgpu::StencilFaceState,
    write_mask: u32,
) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: wgpu::TextureFormat::Depth24PlusStencil8,
        depth_write_enabled: Some(false),
        depth_compare: Some(wgpu::CompareFunction::Always),
        stencil: wgpu::StencilState {
            front: face,
            back: face,
            read_mask: 0xFF,
            write_mask,
        },
        bias: wgpu::DepthBiasState::default(),
    }
}

pub(super) struct PremulPipelineSpec<'a> {
    pub(super) shader: &'a wgpu::ShaderModule,
    pub(super) layout: &'a wgpu::PipelineLayout,
    pub(super) target_format: wgpu::TextureFormat,
    pub(super) vs_entry: &'a str,
    pub(super) fs_entry: Option<&'a str>,
    pub(super) buf_layout: wgpu::VertexBufferLayout<'a>,
    pub(super) depth_stencil: Option<wgpu::DepthStencilState>,
    pub(super) write_mask: wgpu::ColorWrites,
}

pub(super) fn create_premul_pipeline(
    device: &wgpu::Device,
    spec: PremulPipelineSpec<'_>,
) -> wgpu::RenderPipeline {
    let PremulPipelineSpec {
        shader,
        layout,
        target_format,
        vs_entry,
        fs_entry,
        buf_layout,
        depth_stencil,
        write_mask,
    } = spec;
    let color_targets = [Some(wgpu::ColorTargetState {
        format: target_format,
        blend: (write_mask != wgpu::ColorWrites::empty())
            .then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        write_mask,
    })];
    crate::hot_path_counters::record_pipeline_created();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vs_entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vs_entry),
            compilation_options: Default::default(),
            buffers: &[Some(buf_layout)],
        },
        fragment: fs_entry.map(|entry| wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &color_targets,
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

pub(crate) fn create_sampleable_target(
    device: &wgpu::Device,
    aux_bgl: &wgpu::BindGroupLayout,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    extra_usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::BindGroup) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("KRui Sampleable Color Target"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | extra_usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let aux_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("KRui Target Aux BindGroup"),
        layout: aux_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        }],
    });
    (tex, view, aux_bg)
}

pub(crate) fn create_lean_buffer(device: &wgpu::Device, lean_cap: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("KRui Lean Instance Buffer"),
        size: (lean_cap.max(64) * std::mem::size_of::<LeanQuadInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(crate) fn create_sdf_buffer(device: &wgpu::Device, sdf_cap: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("KRui SDF Effects Instance Buffer"),
        size: (sdf_cap.max(64) * std::mem::size_of::<SdfQuadInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(crate) fn create_canvas_buffers(
    device: &wgpu::Device,
    v_cap: usize,
    i_cap: usize,
) -> (wgpu::Buffer, wgpu::Buffer) {
    let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("KRui Canvas Vertex Buffer"),
        size: (v_cap.max(64) * std::mem::size_of::<GpuVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let ibuf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("KRui Canvas Index Buffer"),
        size: (i_cap.max(64) * std::mem::size_of::<u32>()) as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    (vbuf, ibuf)
}
