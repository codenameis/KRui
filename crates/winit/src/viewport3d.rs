//! Reusable offscreen 4× MSAA PBR 3D mesh viewport (`GpuMesh3dViewport`) backed by
//! [`krui_renderer::ExternalViewport`] and a caller-supplied WGSL shader.

use crate::session::EngineSession;
use krui_host_api::HostedApp;
use krui_renderer::{ExternalViewport, ExternalViewportConfig, GpuContext};
use krui_ui_types::ExternalTextureId;
use std::sync::Arc;

const MIN_VERTEX_STRIDE: u64 = 40;
const MIN_UNIFORM_BYTES: u64 = 16;
const MIN_BUFFER_BYTES: u64 = 64;

/// Configuration for creating a [`GpuMesh3dViewport`].
#[derive(Clone, Copy, Debug)]
pub struct GpuMesh3dConfig<'a> {
    /// WGSL shader source exporting `vs_main` and `fs_main`.
    pub wgsl_source: &'a str,
    /// Offscreen texture slot ID registered on KRui's shared [`GpuContext`].
    pub texture_id: ExternalTextureId,
    /// Initial physical pixel width (`>= 1`).
    pub width: u32,
    /// Initial physical pixel height (`>= 1`).
    pub height: u32,
    /// Interleaved vertex stride in bytes (`>= 40`: `pos3 + normal3 + params4`).
    pub vertex_stride: u64,
    /// Uniform buffer size in bytes (`>= 16`).
    pub uniform_bytes: u64,
    /// Requested MSAA sample count (`1` or `4`; auto-clamped to `1` on low-memory profiles).
    pub sample_count: u32,
}

/// Interleaved vertex/index payload slice for a single GPU mesh buffer pair.
#[derive(Clone, Copy, Debug)]
pub struct GpuMeshBufferSlice<'a> {
    /// Interleaved vertex bytes.
    pub verts: &'a [u8],
    /// Triangle indices into `verts`.
    pub indices: &'a [u32],
    /// Re-uploads `verts` when `true` (or when the GPU buffer grows).
    pub verts_dirty: bool,
    /// Re-uploads `indices` when `true` (or when the GPU buffer grows).
    pub indices_dirty: bool,
}

/// Per-frame geometry and uniform slices passed to [`GpuMesh3dViewport::render`].
#[derive(Clone, Copy, Debug)]
pub struct GpuMesh3dFrame<'a> {
    /// Opaque PBR geometry slice.
    pub opaque: GpuMeshBufferSlice<'a>,
    /// Translucent backdrop, wall, and floor-shadow geometry slice.
    pub alpha: GpuMeshBufferSlice<'a>,
    /// Scene uniform payload (`uniform_bytes` length).
    pub scene_uniform: &'a [u8],
    /// Optional floor projection pass uniform payload (`None` skips the floor pass).
    pub floor_uniform: Option<&'a [u8]>,
}

struct GrowableGpuBuffer {
    label: &'static str,
    usage: wgpu::BufferUsages,
    buffer: Option<wgpu::Buffer>,
    capacity: u64,
    count: u32,
}

impl GrowableGpuBuffer {
    fn new(label: &'static str, usage: wgpu::BufferUsages) -> Self {
        Self {
            label,
            usage,
            buffer: None,
            capacity: 0,
            count: 0,
        }
    }

    fn needs_upload(&self, bytes_len: usize, count: u32, force_write: bool) -> bool {
        if bytes_len == 0 || count == 0 {
            return false;
        }
        let needed = bytes_len as u64;
        self.buffer.is_none() || needed > self.capacity || force_write || self.count != count
    }

    fn upload_bytes(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bytes: &[u8],
        count: u32,
        force_write: bool,
    ) {
        if bytes.is_empty() || count == 0 || !bytes.len().is_multiple_of(4) {
            self.count = 0;
            return;
        }
        let needed = bytes.len() as u64;
        let grown = self.buffer.is_none() || needed > self.capacity;
        if grown {
            let next_cap = needed.max(MIN_BUFFER_BYTES).next_power_of_two();
            if let Some(old) = self.buffer.take() {
                old.destroy();
            }
            self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size: next_cap,
                usage: self.usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.capacity = next_cap;
        }
        if (grown || force_write || self.count != count)
            && let Some(buf) = &self.buffer
        {
            queue.write_buffer(buf, 0, bytes);
        }
        self.count = count;
    }

    fn destroy(&mut self) {
        if let Some(buf) = self.buffer.take() {
            buf.destroy();
        }
        self.capacity = 0;
        self.count = 0;
    }
}

/// Manages an offscreen MSAA PBR 3D viewport, reusable GPU mesh buffers, and uniform passes.
pub struct GpuMesh3dViewport {
    viewport: ExternalViewport,
    opaque_pipeline: wgpu::RenderPipeline,
    alpha_pipeline: wgpu::RenderPipeline,
    floor_pipeline: wgpu::RenderPipeline,
    scene_bind_group: wgpu::BindGroup,
    floor_bind_group: wgpu::BindGroup,
    scene_ubo: wgpu::Buffer,
    floor_ubo: wgpu::Buffer,
    opaque_vbuf: GrowableGpuBuffer,
    opaque_ibuf: GrowableGpuBuffer,
    alpha_vbuf: GrowableGpuBuffer,
    alpha_ibuf: GrowableGpuBuffer,
    index_bytes: Vec<u8>,
    vertex_stride: u64,
    uniform_bytes: u64,
}

impl GpuMesh3dViewport {
    /// Creates a [`GpuMesh3dViewport`] from an active [`EngineSession`] if `wgpu` is available.
    #[must_use]
    pub fn new_from_session<A: HostedApp>(
        session: &EngineSession<A>,
        config: GpuMesh3dConfig<'_>,
    ) -> Option<Self> {
        let gpu = session.gpu_context()?;
        Self::new(gpu, config)
    }

    /// Creates a [`GpuMesh3dViewport`] directly on a shared [`GpuContext`].
    #[must_use]
    pub fn new(gpu: Arc<GpuContext>, config: GpuMesh3dConfig<'_>) -> Option<Self> {
        if config.vertex_stride < MIN_VERTEX_STRIDE
            || !config.vertex_stride.is_multiple_of(4)
            || config.uniform_bytes < MIN_UNIFORM_BYTES
            || !config.uniform_bytes.is_multiple_of(4)
        {
            return None;
        }
        let vp_cfg = ExternalViewportConfig {
            width: config.width.max(1),
            height: config.height.max(1),
            color_format: wgpu::TextureFormat::Rgba8Unorm,
            sample_count: config.sample_count,
            depth_format: Some(wgpu::TextureFormat::Depth32Float),
        };
        let viewport = ExternalViewport::new(Arc::clone(&gpu), config.texture_id, vp_cfg);
        let device = gpu.device();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("KRui GpuMesh3d Shader"),
            source: wgpu::ShaderSource::Wgsl(config.wgsl_source.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("KRui GpuMesh3d UBO BGL"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let scene_ubo = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("KRui GpuMesh3d Scene UBO"),
            size: config.uniform_bytes,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let floor_ubo = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("KRui GpuMesh3d Floor UBO"),
            size: config.uniform_bytes,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let scene_bind_group = create_ubo_bind_group(device, &bgl, &scene_ubo, "Scene");
        let floor_bind_group = create_ubo_bind_group(device, &bgl, &floor_ubo, "Floor");
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("KRui GpuMesh3d Pipeline Layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let (opaque_pipeline, alpha_pipeline, floor_pipeline) = build_mesh_pipelines(
            device,
            &shader,
            &pipeline_layout,
            &viewport,
            config.vertex_stride,
        );
        Some(Self {
            viewport,
            opaque_pipeline,
            alpha_pipeline,
            floor_pipeline,
            scene_bind_group,
            floor_bind_group,
            scene_ubo,
            floor_ubo,
            opaque_vbuf: GrowableGpuBuffer::new(
                "KRui Mesh3d Opaque VBuf",
                wgpu::BufferUsages::VERTEX,
            ),
            opaque_ibuf: GrowableGpuBuffer::new(
                "KRui Mesh3d Opaque IBuf",
                wgpu::BufferUsages::INDEX,
            ),
            alpha_vbuf: GrowableGpuBuffer::new(
                "KRui Mesh3d Alpha VBuf",
                wgpu::BufferUsages::VERTEX,
            ),
            alpha_ibuf: GrowableGpuBuffer::new("KRui Mesh3d Alpha IBuf", wgpu::BufferUsages::INDEX),
            index_bytes: Vec::new(),
            vertex_stride: config.vertex_stride,
            uniform_bytes: config.uniform_bytes,
        })
    }

    /// Returns shared access to the underlying offscreen [`ExternalViewport`].
    #[must_use]
    pub const fn viewport(&self) -> &ExternalViewport {
        &self.viewport
    }

    /// Returns mutable access to the underlying offscreen [`ExternalViewport`].
    pub fn viewport_mut(&mut self) -> &mut ExternalViewport {
        &mut self.viewport
    }

    /// Uploads dirty mesh/uniform buffers and executes one MSAA render pass:
    /// translucent backdrop/walls/shadows -> optional floor projection -> opaque PBR geometry.
    pub fn render(&mut self, frame: GpuMesh3dFrame<'_>) {
        let device = self.viewport.gpu_context().device().clone();
        let queue = self.viewport.gpu_context().queue().clone();
        let stride = self.vertex_stride as usize;
        let alpha_vcount = (frame.alpha.verts.len() / stride) as u32;
        let alpha_vbytes = (alpha_vcount as usize) * stride;
        self.alpha_vbuf.upload_bytes(
            &device,
            &queue,
            &frame.alpha.verts[..alpha_vbytes],
            alpha_vcount,
            frame.alpha.verts_dirty,
        );
        let alpha_icount = frame.alpha.indices.len() as u32;
        if self.alpha_ibuf.needs_upload(
            frame.alpha.indices.len() * 4,
            alpha_icount,
            frame.alpha.indices_dirty,
        ) {
            encode_u32_indices(&mut self.index_bytes, frame.alpha.indices);
            self.alpha_ibuf.upload_bytes(
                &device,
                &queue,
                &self.index_bytes,
                alpha_icount,
                frame.alpha.indices_dirty,
            );
        } else if alpha_icount == 0 {
            self.alpha_ibuf.count = 0;
        }
        let opaque_vcount = (frame.opaque.verts.len() / stride) as u32;
        let opaque_vbytes = (opaque_vcount as usize) * stride;
        self.opaque_vbuf.upload_bytes(
            &device,
            &queue,
            &frame.opaque.verts[..opaque_vbytes],
            opaque_vcount,
            frame.opaque.verts_dirty,
        );
        let opaque_icount = frame.opaque.indices.len() as u32;
        if self.opaque_ibuf.needs_upload(
            frame.opaque.indices.len() * 4,
            opaque_icount,
            frame.opaque.indices_dirty,
        ) {
            encode_u32_indices(&mut self.index_bytes, frame.opaque.indices);
            self.opaque_ibuf.upload_bytes(
                &device,
                &queue,
                &self.index_bytes,
                opaque_icount,
                frame.opaque.indices_dirty,
            );
        } else if opaque_icount == 0 {
            self.opaque_ibuf.count = 0;
        }
        if frame.scene_uniform.len() as u64 == self.uniform_bytes {
            queue.write_buffer(&self.scene_ubo, 0, frame.scene_uniform);
        }
        let draw_floor = frame
            .floor_uniform
            .filter(|b| b.len() as u64 == self.uniform_bytes)
            .inspect(|bytes| {
                queue.write_buffer(&self.floor_ubo, 0, bytes);
            })
            .is_some();

        let buffers = PassDrawBuffers {
            alpha_pipeline: &self.alpha_pipeline,
            floor_pipeline: &self.floor_pipeline,
            opaque_pipeline: &self.opaque_pipeline,
            scene_bg: &self.scene_bind_group,
            floor_bg: &self.floor_bind_group,
            alpha_vbuf: self.alpha_vbuf.buffer.as_ref(),
            alpha_vcount: self.alpha_vbuf.count,
            alpha_ibuf: self.alpha_ibuf.buffer.as_ref(),
            alpha_icount: self.alpha_ibuf.count,
            opaque_vbuf: self.opaque_vbuf.buffer.as_ref(),
            opaque_vcount: self.opaque_vbuf.count,
            opaque_ibuf: self.opaque_ibuf.buffer.as_ref(),
            opaque_icount: self.opaque_ibuf.count,
            draw_floor,
        };
        self.viewport
            .render("KRui GpuMesh3d Pass", |_dev, _q, encoder, targets| {
                record_mesh_pass(encoder, targets, &buffers);
            });
    }
}

struct PassDrawBuffers<'a> {
    alpha_pipeline: &'a wgpu::RenderPipeline,
    floor_pipeline: &'a wgpu::RenderPipeline,
    opaque_pipeline: &'a wgpu::RenderPipeline,
    scene_bg: &'a wgpu::BindGroup,
    floor_bg: &'a wgpu::BindGroup,
    alpha_vbuf: Option<&'a wgpu::Buffer>,
    alpha_vcount: u32,
    alpha_ibuf: Option<&'a wgpu::Buffer>,
    alpha_icount: u32,
    opaque_vbuf: Option<&'a wgpu::Buffer>,
    opaque_vcount: u32,
    opaque_ibuf: Option<&'a wgpu::Buffer>,
    opaque_icount: u32,
    draw_floor: bool,
}

fn record_mesh_pass(
    encoder: &mut wgpu::CommandEncoder,
    targets: krui_renderer::ExternalViewportTargets<'_>,
    b: &PassDrawBuffers<'_>,
) {
    let color_store = if targets.resolve_target.is_some() {
        wgpu::StoreOp::Discard
    } else {
        wgpu::StoreOp::Store
    };
    let depth_att = targets
        .depth_view
        .map(|view| wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        });
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("KRui GpuMesh3d MSAA Pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: targets.color_view,
            depth_slice: None,
            resolve_target: targets.resolve_target,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: color_store,
            },
        })],
        depth_stencil_attachment: depth_att,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    if let (Some(vb), Some(ib)) = (b.alpha_vbuf, b.alpha_ibuf)
        && b.alpha_vcount > 0
        && b.alpha_icount > 0
    {
        pass.set_pipeline(b.alpha_pipeline);
        pass.set_bind_group(0, b.scene_bg, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..b.alpha_icount, 0, 0..1);
    }
    if b.draw_floor
        && let (Some(vb), Some(ib)) = (b.opaque_vbuf, b.opaque_ibuf)
        && b.opaque_vcount > 0
        && b.opaque_icount > 0
    {
        pass.set_pipeline(b.floor_pipeline);
        pass.set_bind_group(0, b.floor_bg, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..b.opaque_icount, 0, 0..1);
    }
    if let (Some(vb), Some(ib)) = (b.opaque_vbuf, b.opaque_ibuf)
        && b.opaque_vcount > 0
        && b.opaque_icount > 0
    {
        pass.set_pipeline(b.opaque_pipeline);
        pass.set_bind_group(0, b.scene_bg, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..b.opaque_icount, 0, 0..1);
    }
}

impl Drop for GpuMesh3dViewport {
    fn drop(&mut self) {
        self.opaque_vbuf.destroy();
        self.opaque_ibuf.destroy();
        self.alpha_vbuf.destroy();
        self.alpha_ibuf.destroy();
        self.scene_ubo.destroy();
        self.floor_ubo.destroy();
    }
}

fn encode_u32_indices(out: &mut Vec<u8>, indices: &[u32]) {
    out.clear();
    out.reserve(indices.len().saturating_mul(4));
    for &idx in indices {
        out.extend_from_slice(&idx.to_le_bytes());
    }
}

fn create_ubo_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
    tag: &str,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(tag),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    })
}

struct MeshPipelineSpec<'a> {
    label: &'static str,
    shader: &'a wgpu::ShaderModule,
    layout: &'a wgpu::PipelineLayout,
    color_format: wgpu::TextureFormat,
    depth_format: wgpu::TextureFormat,
    sample_count: u32,
    vertex_stride: u64,
    depth_write: bool,
    depth_compare: wgpu::CompareFunction,
    blend: Option<wgpu::BlendState>,
}

fn build_mesh_pipelines(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    viewport: &ExternalViewport,
    vertex_stride: u64,
) -> (
    wgpu::RenderPipeline,
    wgpu::RenderPipeline,
    wgpu::RenderPipeline,
) {
    let color_format = viewport.color_format();
    let sample_count = viewport.sample_count();
    let depth_format = viewport
        .depth_format()
        .unwrap_or(wgpu::TextureFormat::Depth32Float);
    let opaque = create_mesh_pipeline(
        device,
        &MeshPipelineSpec {
            label: "KRui GpuMesh3d Opaque",
            shader,
            layout,
            color_format,
            depth_format,
            sample_count,
            vertex_stride,
            depth_write: true,
            depth_compare: wgpu::CompareFunction::Less,
            blend: None,
        },
    );
    let alpha = create_mesh_pipeline(
        device,
        &MeshPipelineSpec {
            label: "KRui GpuMesh3d Alpha",
            shader,
            layout,
            color_format,
            depth_format,
            sample_count,
            vertex_stride,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::LessEqual,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
        },
    );
    let floor = create_mesh_pipeline(
        device,
        &MeshPipelineSpec {
            label: "KRui GpuMesh3d Floor",
            shader,
            layout,
            color_format,
            depth_format,
            sample_count,
            vertex_stride,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::LessEqual,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
        },
    );
    (opaque, alpha, floor)
}

fn create_mesh_pipeline(
    device: &wgpu::Device,
    spec: &MeshPipelineSpec<'_>,
) -> wgpu::RenderPipeline {
    const ATTRS: [wgpu::VertexAttribute; 3] = [
        wgpu::VertexAttribute {
            offset: 0,
            shader_location: 0,
            format: wgpu::VertexFormat::Float32x3,
        },
        wgpu::VertexAttribute {
            offset: 12,
            shader_location: 1,
            format: wgpu::VertexFormat::Float32x3,
        },
        wgpu::VertexAttribute {
            offset: 24,
            shader_location: 2,
            format: wgpu::VertexFormat::Float32x4,
        },
    ];
    let vbuf_layout = wgpu::VertexBufferLayout {
        array_stride: spec.vertex_stride,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRS,
    };
    let color_targets = [Some(wgpu::ColorTargetState {
        format: spec.color_format,
        blend: spec.blend,
        write_mask: wgpu::ColorWrites::ALL,
    })];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(spec.label),
        layout: Some(spec.layout),
        vertex: wgpu::VertexState {
            module: spec.shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(vbuf_layout)],
        },
        fragment: Some(wgpu::FragmentState {
            module: spec.shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &color_targets,
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: spec.depth_format,
            depth_write_enabled: Some(spec.depth_write),
            depth_compare: Some(spec.depth_compare),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: spec.sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_scene::{
        GpuApiBackend, GpuPowerPreference, MemoryBudgetProfile, RendererRuntimeConfig,
    };
    use krui_style::LayoutRect;
    use krui_ui_types::Timestamp;

    const MIN_TEST_WGSL: &str = r#"
struct U { color: vec4<f32>, };
@group(0) @binding(0) var<uniform> u: U;
struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) params: vec4<f32>,
};
@vertex fn vs_main(in: VsIn) -> @builtin(position) vec4<f32> {
    return vec4<f32>(in.pos, 1.0);
}
@fragment fn fs_main() -> @location(0) vec4<f32> {
    return u.color;
}
"#;

    #[test]
    fn gpu_mesh3d_viewport_renders_and_grows_buffers_on_adapter() {
        let gpu = GpuContext::try_new_with_config(RendererRuntimeConfig {
            power_preference: GpuPowerPreference::default(),
            api_backend: GpuApiBackend::Auto,
            memory_budget: MemoryBudgetProfile::Desktop,
            ..RendererRuntimeConfig::default()
        })
        .expect("wgpu adapter required");
        let mut vp = GpuMesh3dViewport::new(
            gpu,
            GpuMesh3dConfig {
                wgsl_source: MIN_TEST_WGSL,
                texture_id: ExternalTextureId(9901),
                width: 64,
                height: 64,
                vertex_stride: 40,
                uniform_bytes: 16,
                sample_count: 4,
            },
        )
        .expect("viewport creation");
        assert_eq!(vp.viewport().size(), (64, 64));
        let mut verts = Vec::with_capacity(120);
        for p in [[-0.5_f32, -0.5, 0.2], [0.5, -0.5, 0.2], [0.0, 0.5, 0.2]] {
            for f in [p[0], p[1], p[2], 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0] {
                verts.extend_from_slice(&f.to_le_bytes());
            }
        }
        let ubo: [u8; 16] = [0, 0, 128, 63, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 63];
        vp.render(GpuMesh3dFrame {
            opaque: GpuMeshBufferSlice {
                verts: &verts,
                indices: &[0, 1, 2],
                verts_dirty: true,
                indices_dirty: true,
            },
            alpha: GpuMeshBufferSlice {
                verts: &[],
                indices: &[],
                verts_dirty: false,
                indices_dirty: false,
            },
            scene_uniform: &ubo,
            floor_uniform: None,
        });
        assert_eq!(vp.opaque_ibuf.count, 3);
        let synced = vp.viewport_mut().sync_layout(
            LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 128.0,
                height: 96.0,
            },
            1.0,
            Timestamp::from_millis(200),
        );
        assert!(synced.is_some());
        assert_eq!(vp.viewport().size(), (128, 96));
    }
}
