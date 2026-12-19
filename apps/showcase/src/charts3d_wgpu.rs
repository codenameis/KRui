//! Desktop `RawWgpuViewport` 4× MSAA hardware 3D chart host (`CHARTS_3D_TEX_ID`).

use krui::charts::{
    pack_chart3d_uniforms, rebuild_chart3d_data_into, rebuild_chart3d_walls_into, Camera3d,
    Chart3dController, Chart3dKind, Chart3dMeshScratch, Chart3dSpec, CHART_3D_UNIFORM_BYTES,
    CHART_3D_VERTEX_STRIDE, CHART_3D_WGSL,
};
use krui::{ExternalTextureId, GpuContext, NodeId, Size, ViewTree};
use krui_engine_host::{RawWgpuViewport, RawWgpuViewportConfig};
use std::sync::Arc;

/// Reserved external texture slot mounted on `#charts-3d-gpu-slot`.
pub const CHARTS_3D_TEX_ID: ExternalTextureId = ExternalTextureId(803);

type WallCacheKey = (u32, u32);
type DataCacheKey = (u64, u64, u64);
type RenderCacheKey = (
    WallCacheKey,
    DataCacheKey,
    u32,
    u32,
    u32,
    u32,
    u32,
    bool,
    u8,
);

struct GrowableBuf {
    buf: wgpu::Buffer,
    cap: u64,
    usage: wgpu::BufferUsages,
    label: &'static str,
}

impl GrowableBuf {
    fn new(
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

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8]) {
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

/// Hardware 4× MSAA `wgpu` 3D chart renderer bound zero-copy to KRui [`ExternalTextureId`].
pub struct Charts3dWgpuHost {
    viewport: RawWgpuViewport,
    alpha_pipeline: wgpu::RenderPipeline,
    opaque_pipeline: wgpu::RenderPipeline,
    main_uniform_buf: wgpu::Buffer,
    floor_uniform_buf: wgpu::Buffer,
    main_bind_group: wgpu::BindGroup,
    floor_bind_group: wgpu::BindGroup,
    wall_v: GrowableBuf,
    wall_i: GrowableBuf,
    floor_v: GrowableBuf,
    floor_i: GrowableBuf,
    opaque_v: GrowableBuf,
    opaque_i: GrowableBuf,
    wall_count: u32,
    floor_count: u32,
    opaque_count: u32,
    scratch: Chart3dMeshScratch,
    bound_node: Option<NodeId>,
    bound_phys: Option<(NodeId, u32, u32)>,
    last_wall_key: Option<WallCacheKey>,
    last_data_key: Option<DataCacheKey>,
    last_render_key: Option<RenderCacheKey>,
}

impl Charts3dWgpuHost {
    /// Compiles shared 4× MSAA pipelines and allocates reusable GPU buffers on `gpu`.
    pub fn new(gpu: Arc<GpuContext>) -> Self {
        let sample_count = if gpu.memory_budget().is_low_memory {
            1
        } else {
            4
        };
        let viewport = RawWgpuViewport::new(
            gpu.clone(),
            CHARTS_3D_TEX_ID,
            RawWgpuViewportConfig {
                width: 640,
                height: 440,
                color_format: wgpu::TextureFormat::Rgba8Unorm,
                sample_count,
                depth_format: Some(wgpu::TextureFormat::Depth32Float),
            },
        );
        let device = gpu.device();
        let (main_uniform_buf, floor_uniform_buf, main_bind_group, floor_bind_group, p_layout) =
            create_uniform_resources(device);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Charts3d PBR Shader"),
            source: wgpu::ShaderSource::Wgsl(CHART_3D_WGSL.into()),
        });
        let alpha_pipeline = build_pipeline(device, &shader, &p_layout, sample_count, false);
        let opaque_pipeline = build_pipeline(device, &shader, &p_layout, sample_count, true);

        let vb = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
        let ib = wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST;
        Self {
            wall_v: GrowableBuf::new(device, "Charts3d WallV", vb, 4_096),
            wall_i: GrowableBuf::new(device, "Charts3d WallI", ib, 2_048),
            floor_v: GrowableBuf::new(device, "Charts3d FloorV", vb, 16_384),
            floor_i: GrowableBuf::new(device, "Charts3d FloorI", ib, 8_192),
            opaque_v: GrowableBuf::new(device, "Charts3d OpaqueV", vb, 65_536),
            opaque_i: GrowableBuf::new(device, "Charts3d OpaqueI", ib, 32_768),
            viewport,
            alpha_pipeline,
            opaque_pipeline,
            main_uniform_buf,
            floor_uniform_buf,
            main_bind_group,
            floor_bind_group,
            wall_count: 0,
            floor_count: 0,
            opaque_count: 0,
            scratch: Chart3dMeshScratch::default(),
            bound_node: None,
            bound_phys: None,
            last_wall_key: None,
            last_data_key: None,
            last_render_key: None,
        }
    }

    pub fn ensure_bound(&mut self, tree: &mut ViewTree, slot_node: NodeId) -> bool {
        if self.bound_node == Some(slot_node) {
            return false;
        }
        let (pw, ph) = self.viewport.size();
        tree.mount_external_texture(slot_node, CHARTS_3D_TEX_ID, pw.max(1), ph.max(1));
        self.bound_node = Some(slot_node);
        true
    }

    pub fn sync_and_render(
        &mut self,
        tree: &mut ViewTree,
        slot_node: NodeId,
        scale_factor: f32,
        ctrl: &Chart3dController,
    ) {
        let Some((pw, ph, logical)) = self.sync_viewport_node(tree, slot_node, scale_factor) else {
            return;
        };

        let cam: Camera3d = ctrl.camera.get_untracked();
        let rev = ctrl.scene_revision.get_untracked();
        let is_dark = ctrl.theme.with_untracked(|t| t.is_dark);
        let spec: Chart3dSpec = ctrl.spec.with_untracked(Clone::clone);
        let (bx, bz) = cam.back_wall_signs();
        let wall_key = (bx.to_bits(), bz.to_bits());
        if self.last_wall_key != Some(wall_key) {
            self.upload_walls(wall_key, (bx, bz));
        }

        let y_bounds = ctrl.y_bounds();
        let data_key = (rev, y_bounds.0.to_bits(), y_bounds.1.to_bits());
        if self.last_data_key != Some(data_key) {
            self.upload_data(data_key, ctrl, &spec, y_bounds);
        }

        let is_surface_floor =
            spec.kind == Chart3dKind::Surface && spec.floor_projection.is_visible();
        let spec_bits = ((spec.kind == Chart3dKind::Bar3d) as u8)
            | ((spec.contours.is_visible() as u8) << 1)
            | ((spec.wireframe.is_visible() as u8) << 2)
            | ((is_surface_floor as u8) << 3)
            | (((spec.color_map as u8) & 0x0f) << 4);
        let render_key = (
            wall_key,
            data_key,
            cam.yaw_deg.to_bits(),
            cam.pitch_deg.to_bits(),
            cam.distance.to_bits(),
            pw,
            ph,
            is_dark,
            spec_bits,
        );
        let has_pending_resize = self.viewport.has_pending_resize();
        if !has_pending_resize && self.last_render_key == Some(render_key) {
            return;
        }
        self.last_render_key = (!has_pending_resize).then_some(render_key);

        let u_main = pack_chart3d_uniforms(&cam, logical, &spec, is_dark, false);
        let queue = self.viewport.queue();
        queue.write_buffer(&self.main_uniform_buf, 0, &u_main);
        if is_surface_floor {
            let u_floor = pack_chart3d_uniforms(&cam, logical, &spec, is_dark, true);
            queue.write_buffer(&self.floor_uniform_buf, 0, &u_floor);
        }
        self.draw_cached_pass(clear_color_for_theme(is_dark), is_surface_floor);
    }

    fn sync_viewport_node(
        &mut self,
        tree: &mut ViewTree,
        slot_node: NodeId,
        scale_factor: f32,
    ) -> Option<(u32, u32, Size)> {
        let rect = tree.node_layout(slot_node)?;
        let scale = scale_factor.clamp(1.0, 4.0);
        let pw = (rect.width * scale).round().max(1.0) as u32;
        let ph = (rect.height * scale).round().max(1.0) as u32;
        if self.viewport.has_pending_resize() || self.bound_phys != Some((slot_node, pw, ph)) {
            let _ = self.viewport.sync_with_node(tree, slot_node, scale);
            self.bound_phys = (!self.viewport.has_pending_resize()).then_some((slot_node, pw, ph));
            self.bound_node = Some(slot_node);
        }
        Some((pw, ph, Size::new(rect.width.max(1.0), rect.height.max(1.0))))
    }

    fn upload_walls(&mut self, wall_key: WallCacheKey, back_signs: (f32, f32)) {
        rebuild_chart3d_walls_into(&mut self.scratch, back_signs);
        let dev = self.viewport.device();
        let q = self.viewport.queue();
        self.wall_v
            .upload(dev, q, bytemuck::cast_slice(&self.scratch.wall_verts));
        self.wall_i
            .upload(dev, q, bytemuck::cast_slice(&self.scratch.wall_indices));
        self.wall_count = self.scratch.wall_indices.len() as u32;
        self.last_wall_key = Some(wall_key);
    }

    fn upload_data(
        &mut self,
        data_key: DataCacheKey,
        ctrl: &Chart3dController,
        spec: &Chart3dSpec,
        y_bounds: (f64, f64),
    ) {
        ctrl.dataset
            .with_untracked(|ds| rebuild_chart3d_data_into(&mut self.scratch, spec, ds, y_bounds));
        let dev = self.viewport.device();
        let q = self.viewport.queue();
        self.opaque_v
            .upload(dev, q, bytemuck::cast_slice(&self.scratch.opaque_verts));
        self.floor_v
            .upload(dev, q, bytemuck::cast_slice(&self.scratch.floor_verts));
        if self.scratch.indices_dirty {
            self.opaque_i
                .upload(dev, q, bytemuck::cast_slice(&self.scratch.opaque_indices));
            self.floor_i
                .upload(dev, q, bytemuck::cast_slice(&self.scratch.floor_indices));
        }
        self.opaque_count = self.scratch.opaque_indices.len() as u32;
        self.floor_count = self.scratch.floor_indices.len() as u32;
        self.last_data_key = Some(data_key);
    }

    fn draw_cached_pass(&self, clear: wgpu::Color, is_surface_floor: bool) {
        self.viewport
            .render_pass("Charts3d 4xMSAA Pass", clear, Some(1.0), |pass| {
                pass.set_bind_group(0, &self.main_bind_group, &[]);
                pass.set_pipeline(&self.alpha_pipeline);
                if self.wall_count > 0 {
                    pass.set_vertex_buffer(0, self.wall_v.buf.slice(..));
                    pass.set_index_buffer(self.wall_i.buf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..self.wall_count, 0, 0..1);
                }
                if self.floor_count > 0 {
                    pass.set_vertex_buffer(0, self.floor_v.buf.slice(..));
                    pass.set_index_buffer(self.floor_i.buf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..self.floor_count, 0, 0..1);
                }
                if is_surface_floor && self.opaque_count > 0 {
                    pass.set_bind_group(0, &self.floor_bind_group, &[]);
                    pass.set_vertex_buffer(0, self.opaque_v.buf.slice(..));
                    pass.set_index_buffer(self.opaque_i.buf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..self.opaque_count, 0, 0..1);
                    pass.set_bind_group(0, &self.main_bind_group, &[]);
                }
                if self.opaque_count > 0 {
                    pass.set_pipeline(&self.opaque_pipeline);
                    pass.set_vertex_buffer(0, self.opaque_v.buf.slice(..));
                    pass.set_index_buffer(self.opaque_i.buf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..self.opaque_count, 0, 0..1);
                }
            });
    }
}

fn clear_color_for_theme(is_dark: bool) -> wgpu::Color {
    if is_dark {
        wgpu::Color {
            r: 0.03,
            g: 0.05,
            b: 0.08,
            a: 1.0,
        }
    } else {
        wgpu::Color {
            r: 0.94,
            g: 0.95,
            b: 0.97,
            a: 1.0,
        }
    }
}

fn create_uniform_resources(
    device: &wgpu::Device,
) -> (
    wgpu::Buffer,
    wgpu::Buffer,
    wgpu::BindGroup,
    wgpu::BindGroup,
    wgpu::PipelineLayout,
) {
    let make_ubo = |label: &str| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: CHART_3D_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let main_ubo = make_ubo("Charts3d Main Uniforms");
    let floor_ubo = make_ubo("Charts3d Floor Uniforms");
    let bg_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Charts3d Uniform Layout"),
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
    let main_bg = make_bg("Charts3d Main BindGroup", &main_ubo);
    let floor_bg = make_bg("Charts3d Floor BindGroup", &floor_ubo);
    let p_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Charts3d Pipeline Layout"),
        bind_group_layouts: &[Some(&bg_layout)],
        immediate_size: 0,
    });
    (main_ubo, floor_ubo, main_bg, floor_bg, p_layout)
}

const CHART3D_VERT_ATTRS: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
    0 => Float32x3,
    1 => Float32x3,
    2 => Float32x4
];

fn build_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    sample_count: u32,
    opaque: bool,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if opaque {
            "Charts3d Opaque Pipeline"
        } else {
            "Charts3d Alpha Pipeline"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: CHART_3D_VERTEX_STRIDE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &CHART3D_VERT_ATTRS,
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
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
        depth_stencil: Some(chart3d_depth_stencil(opaque)),
        multisample: wgpu::MultisampleState {
            count: sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        multiview_mask: None,
        cache: None,
    })
}

fn chart3d_depth_stencil(opaque: bool) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: wgpu::TextureFormat::Depth32Float,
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
