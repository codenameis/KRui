//! `wgpu` bind group layouts, dual-array glyph atlas GPU textures, and compiled SDF + Canvas pipelines.

mod layouts;
use layouts::{
    PremulPipelineSpec, canvas_vbuf_layout, create_premul_pipeline, depth_stencil_state,
    lean_vbuf_layout, sdf_vbuf_layout,
};
pub(crate) use layouts::{
    create_canvas_buffers, create_lean_buffer, create_sampleable_target, create_sdf_buffer,
};

use crate::lean_instance::FrameUniform;
use std::num::NonZeroU64;
use std::sync::OnceLock;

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
                PremulPipelineSpec {
                    shader: effects_shader,
                    layout,
                    target_format: self.target_format,
                    vs_entry: "vs_main",
                    fs_entry: sdf_fs,
                    buf_layout: sdf_vbuf_layout(),
                    depth_stencil: None,
                    write_mask: wgpu::ColorWrites::ALL,
                },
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
                PremulPipelineSpec {
                    shader,
                    layout,
                    target_format: self.target_format,
                    vs_entry: "vs_canvas",
                    fs_entry: canvas_fs,
                    buf_layout: canvas_vbuf_layout(),
                    depth_stencil: None,
                    write_mask: wgpu::ColorWrites::ALL,
                },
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
                    PremulPipelineSpec {
                        shader,
                        layout,
                        target_format: self.target_format,
                        vs_entry: "vs_canvas",
                        fs_entry: canvas_fs,
                        buf_layout: canvas_vbuf_layout(),
                        depth_stencil: Some(ds_write),
                        write_mask: wgpu::ColorWrites::empty(),
                    },
                ),
                create_premul_pipeline(
                    device,
                    PremulPipelineSpec {
                        shader,
                        layout,
                        target_format: self.target_format,
                        vs_entry: "vs_main",
                        fs_entry: sdf_fs,
                        buf_layout: sdf_vbuf_layout(),
                        depth_stencil: Some(ds_test),
                        write_mask: wgpu::ColorWrites::ALL,
                    },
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

pub(crate) fn create_frame_uniform_bind_group_layout(
    device: &wgpu::Device,
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("KRui Lean FrameUniform BindGroupLayout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(std::mem::size_of::<FrameUniform>() as u64),
            },
            count: None,
        }],
    })
}

pub(crate) fn create_frame_uniform_buffer_and_bg(
    device: &wgpu::Device,
    frame_bgl: &wgpu::BindGroupLayout,
) -> (wgpu::Buffer, wgpu::BindGroup) {
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("KRui Lean FrameUniform Buffer"),
        size: std::mem::size_of::<FrameUniform>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("KRui Lean FrameUniform BindGroup"),
        layout: frame_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buf.as_entire_binding(),
        }],
    });
    (buf, bg)
}

pub(crate) fn create_mask_atlas_texture(
    device: &wgpu::Device,
    layers: u32,
    dim: u32,
) -> wgpu::Texture {
    create_array_texture(
        device,
        "KRui R8 Mask Atlas Array",
        layers.max(1),
        dim,
        wgpu::TextureFormat::R8Unorm,
    )
}

pub(crate) fn create_color_atlas_texture(
    device: &wgpu::Device,
    layers: u32,
    dim: u32,
) -> wgpu::Texture {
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
        dim,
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
    dim: u32,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: dim,
            height: dim,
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

pub(crate) fn compile_format_pipelines(
    device: &wgpu::Device,
    lean_layout: &wgpu::PipelineLayout,
    target_format: wgpu::TextureFormat,
) -> FormatPipelines {
    let lean_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("KRui Lean Core SDF Shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shader_lean.wgsl").into()),
    });
    let lean_fs = if target_format.has_srgb_suffix() {
        "fs_lean_srgb"
    } else {
        "fs_lean"
    };
    FormatPipelines {
        target_format,
        lean_pipeline: create_premul_pipeline(
            device,
            PremulPipelineSpec {
                shader: &lean_shader,
                layout: lean_layout,
                target_format,
                vs_entry: "vs_lean",
                fs_entry: lean_fs,
                buf_layout: lean_vbuf_layout(),
                depth_stencil: None,
                write_mask: wgpu::ColorWrites::ALL,
            },
        ),
        effects_pipeline: OnceLock::new(),
        canvas_pipeline: OnceLock::new(),
        stencil_pipelines: OnceLock::new(),
    }
}
