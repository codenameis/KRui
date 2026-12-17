//! WebGPU / WebGL2 buffer, surface, MSAA render target, and pipeline helpers for `web_charts3d`.

use krui::charts::{CHART_3D_UNIFORM_BYTES, CHART_3D_VERTEX_STRIDE, CHART_3D_WGSL};
use krui::Size;

pub(super) struct GrowableBuf {
    pub(super) buf: wgpu::Buffer,
    cap: u64,
    usage: wgpu::BufferUsages,
    label: &'static str,
}

impl GrowableBuf {
    pub(super) fn new(
        device: &wgpu::Device,
        label: &'static str,
        usage: wgpu::BufferUsages,
        cap: u64,
    ) -> Self {
        let size = cap.max(64);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        });
        Self {
            buf,
            cap: size,
            usage,
            label,
        }
    }

    pub(super) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let needed = bytes.len() as u64;
        if needed > self.cap {
            let next_cap = needed.next_multiple_of(4096).max(self.cap * 2);
            self.buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size: next_cap,
                usage: self.usage,
                mapped_at_creation: false,
            });
            self.cap = next_cap;
        }
        queue.write_buffer(&self.buf, 0, bytes);
    }
}

pub(super) struct WebChartPipelineSet {
    pub(super) main_uniform_buf: wgpu::Buffer,
    pub(super) floor_uniform_buf: wgpu::Buffer,
    pub(super) main_bind_group: wgpu::BindGroup,
    pub(super) floor_bind_group: wgpu::BindGroup,
    pub(super) alpha_pipeline: wgpu::RenderPipeline,
    pub(super) opaque_pipeline: wgpu::RenderPipeline,
}

pub(super) fn canvas_logical_and_physical(
    canvas: &web_sys::HtmlCanvasElement,
) -> (Size, (u32, u32)) {
    let rect = canvas.get_bounding_client_rect();
    let lw = (rect.width() as f32).max(64.0);
    let lh = (rect.height() as f32).max(64.0);
    let dpr =
        web_sys::window().map_or(1.0_f32, |w| (w.device_pixel_ratio() as f32).clamp(1.0, 4.0));
    let pw = (lw * dpr).round().max(1.0) as u32;
    let ph = (lh * dpr).round().max(1.0) as u32;
    (Size::new(lw, lh), (pw, ph))
}

pub(super) fn configure_surface(
    surface: &wgpu::Surface<'static>,
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    pw: u32,
    ph: u32,
) -> Option<wgpu::SurfaceConfiguration> {
    let caps = surface.get_capabilities(adapter);
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| !f.has_srgb_suffix())
        .or_else(|| caps.formats.first().copied())?;
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        color_space: wgpu::SurfaceColorSpace::Auto,
        width: pw.max(1),
        height: ph.max(1),
        present_mode: wgpu::PresentMode::AutoVsync,
        alpha_mode: caps
            .alpha_modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto),
        view_formats: vec![],
        desired_maximum_frame_latency: 2,
    };
    surface.configure(device, &config);
    Some(config)
}

pub(super) fn create_render_targets(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    sample_count: u32,
    width: u32,
    height: u32,
) -> (Option<wgpu::TextureView>, wgpu::TextureView) {
    let size = wgpu::Extent3d {
        width: width.max(1),
        height: height.max(1),
        depth_or_array_layers: 1,
    };
    let msaa_view = (sample_count > 1).then(|| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("WebCharts3d MSAA Target"),
                size,
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&wgpu::TextureViewDescriptor::default())
    });
    let depth_view = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("WebCharts3d Depth Target"),
            size,
            mip_level_count: 1,
            sample_count,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth24Plus,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&wgpu::TextureViewDescriptor::default());
    (msaa_view, depth_view)
}

pub(super) fn create_shader_resources(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    sample_count: u32,
) -> WebChartPipelineSet {
    let make_ubo = |label: &str| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: CHART_3D_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let main_uniform_buf = make_ubo("WebCharts3d Main Uniforms");
    let floor_uniform_buf = make_ubo("WebCharts3d Floor Uniforms");
    let bg_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("WebCharts3d Uniform Layout"),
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
    let make_bg = |label: &str, buf: &wgpu::Buffer| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &bg_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buf.as_entire_binding(),
            }],
        })
    };
    let main_bind_group = make_bg("WebCharts3d Main BindGroup", &main_uniform_buf);
    let floor_bind_group = make_bg("WebCharts3d Floor BindGroup", &floor_uniform_buf);
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("WebCharts3d PBR Shader"),
        source: wgpu::ShaderSource::Wgsl(CHART_3D_WGSL.into()),
    });
    let p_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("WebCharts3d Pipeline Layout"),
        bind_group_layouts: &[Some(&bg_layout)],
        immediate_size: 0,
    });
    let alpha_pipeline = build_pipeline(device, &shader, &p_layout, format, sample_count, false);
    let opaque_pipeline = build_pipeline(device, &shader, &p_layout, format, sample_count, true);
    WebChartPipelineSet {
        main_uniform_buf,
        floor_uniform_buf,
        main_bind_group,
        floor_bind_group,
        alpha_pipeline,
        opaque_pipeline,
    }
}

const WEB_CHART3D_VERT_ATTRS: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
    0 => Float32x3,
    1 => Float32x3,
    2 => Float32x4
];

fn build_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    sample_count: u32,
    opaque: bool,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if opaque {
            "WebCharts3d Opaque Pipeline"
        } else {
            "WebCharts3d Alpha Pipeline"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: CHART_3D_VERTEX_STRIDE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &WEB_CHART3D_VERT_ATTRS,
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: if opaque {
                    None
                } else {
                    Some(wgpu::BlendState::ALPHA_BLENDING)
                },
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(pipeline_depth_stencil(opaque)),
        multisample: wgpu::MultisampleState {
            count: sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        multiview_mask: None,
        cache: None,
    })
}

fn pipeline_depth_stencil(opaque: bool) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: wgpu::TextureFormat::Depth24Plus,
        depth_write_enabled: Some(opaque),
        depth_compare: Some(if opaque {
            wgpu::CompareFunction::Less
        } else {
            wgpu::CompareFunction::Always
        }),
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState::default(),
    }
}
