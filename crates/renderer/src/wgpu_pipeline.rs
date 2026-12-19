//! `wgpu` bind group layouts, dual-array glyph atlas GPU textures, and compiled SDF + Canvas pipelines.

use crate::dual_atlas::DUAL_ATLAS_SIZE;
use crate::sdf_instance::{SdfQuadInstance, SDF_INSTANCE_ATTRIBUTES};
use crate::tessellate::GpuVertex;
use std::sync::OnceLock;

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

const LEAN_INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 12] = [
    wgpu::VertexAttribute {
        offset: 0,
        shader_location: 0,
        format: wgpu::VertexFormat::Float32x4,
    },
    wgpu::VertexAttribute {
        offset: 16,
        shader_location: 1,
        format: wgpu::VertexFormat::Float32x4,
    },
    wgpu::VertexAttribute {
        offset: 32,
        shader_location: 2,
        format: wgpu::VertexFormat::Float32x4,
    },
    wgpu::VertexAttribute {
        offset: 48,
        shader_location: 3,
        format: wgpu::VertexFormat::Float32x4,
    },
    wgpu::VertexAttribute {
        offset: 64,
        shader_location: 4,
        format: wgpu::VertexFormat::Float32x4,
    },
    wgpu::VertexAttribute {
        offset: 80,
        shader_location: 5,
        format: wgpu::VertexFormat::Float32x4,
    },
    wgpu::VertexAttribute {
        offset: 96,
        shader_location: 6,
        format: wgpu::VertexFormat::Float32x4,
    },
    wgpu::VertexAttribute {
        offset: 144,
        shader_location: 9,
        format: wgpu::VertexFormat::Float32x4,
    },
    wgpu::VertexAttribute {
        offset: 176,
        shader_location: 11,
        format: wgpu::VertexFormat::Float32x4,
    },
    wgpu::VertexAttribute {
        offset: 192,
        shader_location: 12,
        format: wgpu::VertexFormat::Uint32x4,
    },
    wgpu::VertexAttribute {
        offset: 208,
        shader_location: 13,
        format: wgpu::VertexFormat::Float32x4,
    },
    wgpu::VertexAttribute {
        offset: 224,
        shader_location: 14,
        format: wgpu::VertexFormat::Float32x4,
    },
];

/// Compiled lean core SDF, lazy full-effects SDF, `<canvas>`, and Wave 4 hardware stencil pipelines.
///
/// Only `lean_pipeline` compiles eagerly at startup; full uber-shader `effects_pipeline`,
/// `<canvas>`, and stencil-clip pipelines compile lazily on first use via `OnceLock`.
pub(crate) struct FormatPipelines {
    target_format: wgpu::TextureFormat,
    pub lean_pipeline: wgpu::RenderPipeline,
    effects_pipeline: OnceLock<wgpu::RenderPipeline>,
    canvas_pipeline: OnceLock<wgpu::RenderPipeline>,
    stencil_pipelines: OnceLock<(wgpu::RenderPipeline, wgpu::RenderPipeline)>,
}

impl FormatPipelines {
    pub(crate) fn effects_pipeline(
        &self,
        device: &wgpu::Device,
        effects_shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
    ) -> &wgpu::RenderPipeline {
        self.effects_pipeline.get_or_init(|| {
            let sdf_fs = if self.target_format.has_srgb_suffix() {
                "fs_main_srgb"
            } else {
                "fs_main"
            };
            create_premul_pipeline(
                device,
                effects_shader,
                layout,
                self.target_format,
                "vs_main",
                sdf_fs,
                sdf_vbuf_layout(),
                None,
                wgpu::ColorWrites::ALL,
            )
        })
    }
    pub(crate) fn canvas_pipeline(
        &self,
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
    ) -> &wgpu::RenderPipeline {
        self.canvas_pipeline.get_or_init(|| {
            let canvas_fs = if self.target_format.has_srgb_suffix() {
                "fs_canvas_srgb"
            } else {
                "fs_canvas"
            };
            create_premul_pipeline(
                device,
                shader,
                layout,
                self.target_format,
                "vs_canvas",
                canvas_fs,
                canvas_vbuf_layout(),
                None,
                wgpu::ColorWrites::ALL,
            )
        })
    }

    pub(crate) fn stencil_pipelines(
        &self,
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
    ) -> &(wgpu::RenderPipeline, wgpu::RenderPipeline) {
        self.stencil_pipelines.get_or_init(|| {
            let (sdf_fs, canvas_fs) = if self.target_format.has_srgb_suffix() {
                ("fs_main_srgb", "fs_canvas_srgb")
            } else {
                ("fs_main", "fs_canvas")
            };
            let face = |compare, pass_op| wgpu::StencilFaceState {
                compare,
                fail_op: wgpu::StencilOperation::Keep,
                depth_fail_op: wgpu::StencilOperation::Keep,
                pass_op,
            };
            let ds_write = depth_stencil_state(
                face(
                    wgpu::CompareFunction::Always,
                    wgpu::StencilOperation::Replace,
                ),
                0xFF,
            );
            let ds_test = depth_stencil_state(
                face(wgpu::CompareFunction::Equal, wgpu::StencilOperation::Keep),
                0x00,
            );
            (
                create_premul_pipeline(
                    device,
                    shader,
                    layout,
                    self.target_format,
                    "vs_canvas",
                    canvas_fs,
                    canvas_vbuf_layout(),
                    Some(ds_write),
                    wgpu::ColorWrites::empty(),
                ),
                create_premul_pipeline(
                    device,
                    shader,
                    layout,
                    self.target_format,
                    "vs_main",
                    sdf_fs,
                    sdf_vbuf_layout(),
                    Some(ds_test),
                    wgpu::ColorWrites::ALL,
                ),
            )
        })
    }
}

pub(crate) fn create_atlas_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("KRui DualAtlas BindGroupLayout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    multisampled: false,
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    multisampled: false,
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

pub(crate) fn create_aux_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("KRui Aux Texture BindGroupLayout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                multisampled: false,
                view_dimension: wgpu::TextureViewDimension::D2,
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
            },
            count: None,
        }],
    })
}

pub(crate) fn create_mask_atlas_texture(device: &wgpu::Device, layers: u32) -> wgpu::Texture {
    create_array_texture(
        device,
        "KRui R8 Mask Atlas Array",
        layers.max(1),
        wgpu::TextureFormat::R8Unorm,
    )
}

pub(crate) fn create_color_atlas_texture(device: &wgpu::Device, layers: u32) -> wgpu::Texture {
    if layers == 0 {
        return device.create_texture(&wgpu::TextureDescriptor {
            label: Some("KRui RGBA8 Color Atlas Dummy 1x1x1"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
    }
    create_array_texture(
        device,
        "KRui RGBA8 Color Atlas Array",
        layers,
        wgpu::TextureFormat::Rgba8Unorm,
    )
}

pub(crate) fn create_dual_atlas_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("KRui Trilinear Clamp Sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    })
}

pub(crate) struct AtlasTextureViewSpec<'a> {
    pub(crate) texture: &'a wgpu::Texture,
    pub(crate) layers: u32,
}

pub(crate) fn create_dual_atlas_bind_group(
    device: &wgpu::Device,
    atlas_bgl: &wgpu::BindGroupLayout,
    mask: AtlasTextureViewSpec<'_>,
    color: AtlasTextureViewSpec<'_>,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let mask_view = mask.texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        base_array_layer: 0,
        array_layer_count: Some(mask.layers.max(1)),
        ..Default::default()
    });
    let color_view = color.texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        base_array_layer: 0,
        array_layer_count: Some(color.layers.max(1)),
        ..Default::default()
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("KRui DualAtlas BindGroup"),
        layout: atlas_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&mask_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&color_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn create_array_texture(
    device: &wgpu::Device,
    label: &str,
    layers: u32,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: DUAL_ATLAS_SIZE,
            height: DUAL_ATLAS_SIZE,
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

pub(crate) fn create_dummy_aux_bind_group(
    device: &wgpu::Device,
    aux_bgl: &wgpu::BindGroupLayout,
) -> (wgpu::Texture, wgpu::BindGroup) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("KRui Dummy 1x1 Aux Texture"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("KRui Dummy Aux BindGroup"),
        layout: aux_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        }],
    });
    (tex, bg)
}

fn lean_vbuf_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<SdfQuadInstance>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &LEAN_INSTANCE_ATTRIBUTES,
    }
}

fn sdf_vbuf_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<SdfQuadInstance>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &SDF_INSTANCE_ATTRIBUTES,
    }
}

fn canvas_vbuf_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<GpuVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &CANVAS_VERTEX_ATTRIBUTES,
    }
}

pub(crate) fn compile_format_pipelines(
    device: &wgpu::Device,
    lean_shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    target_format: wgpu::TextureFormat,
) -> FormatPipelines {
    let lean_fs = if target_format.has_srgb_suffix() {
        "fs_lean_srgb"
    } else {
        "fs_lean"
    };
    FormatPipelines {
        target_format,
        lean_pipeline: create_premul_pipeline(
            device,
            lean_shader,
            layout,
            target_format,
            "vs_lean",
            lean_fs,
            lean_vbuf_layout(),
            None,
            wgpu::ColorWrites::ALL,
        ),
        effects_pipeline: OnceLock::new(),
        canvas_pipeline: OnceLock::new(),
        stencil_pipelines: OnceLock::new(),
    }
}

fn depth_stencil_state(face: wgpu::StencilFaceState, write_mask: u32) -> wgpu::DepthStencilState {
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

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
fn create_premul_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    target_format: wgpu::TextureFormat,
    vs_entry: &str,
    fs_entry: &str,
    buf_layout: wgpu::VertexBufferLayout<'_>,
    depth_stencil: Option<wgpu::DepthStencilState>,
    write_mask: wgpu::ColorWrites,
) -> wgpu::RenderPipeline {
    let color_targets = [Some(wgpu::ColorTargetState {
        format: target_format,
        blend: (write_mask != wgpu::ColorWrites::empty())
            .then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        write_mask,
    })];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vs_entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vs_entry),
            compilation_options: Default::default(),
            buffers: &[Some(buf_layout)],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs_entry),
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

pub(crate) fn create_sdf_and_canvas_buffers(
    device: &wgpu::Device,
    sdf_cap: usize,
    v_cap: usize,
    i_cap: usize,
) -> (wgpu::Buffer, wgpu::Buffer, wgpu::Buffer) {
    let sdf_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("KRui SDF Instance Buffer"),
        size: (sdf_cap.max(64) * std::mem::size_of::<SdfQuadInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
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
    (sdf_buf, vbuf, ibuf)
}
