//! WebGPU 4× MSAA / WebGL2 hardware 3D chart surface renderer state.

mod pipeline;

use krui::charts::{
    pack_chart3d_uniforms, rebuild_chart3d_data_into, rebuild_chart3d_walls_into, Camera3d,
    Chart3dController, Chart3dKind, Chart3dMeshScratch, Chart3dSpec,
};
use krui::Size;
use pipeline::{
    canvas_logical_and_physical, configure_surface, create_render_targets, create_shader_resources,
    GrowableBuf, WebChartPipelineSet,
};
use wasm_bindgen::closure::Closure;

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

pub(super) struct WebCharts3dGpuState {
    pub(super) canvas: web_sys::HtmlCanvasElement,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    sample_count: u32,
    cached_logical: Size,
    msaa_view: Option<wgpu::TextureView>,
    depth_view: wgpu::TextureView,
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
    last_wall_key: Option<WallCacheKey>,
    last_data_key: Option<DataCacheKey>,
    last_render_key: Option<RenderCacheKey>,
    pub(super) observer: Option<web_sys::ResizeObserver>,
    pub(super) _observer_cb: Option<Closure<dyn FnMut(js_sys::Array)>>,
}

impl Drop for WebCharts3dGpuState {
    fn drop(&mut self) {
        if let Some(obs) = self.observer.take() {
            obs.disconnect();
        }
        if let Some(parent) = self.canvas.parent_node() {
            let _ = parent.remove_child(&self.canvas);
        }
    }
}

pub(super) async fn init_wgpu_state(
    canvas: web_sys::HtmlCanvasElement,
) -> Option<(WebCharts3dGpuState, &'static str)> {
    let (logical, (pw, ph)) = canvas_logical_and_physical(&canvas);
    canvas.set_width(pw);
    canvas.set_height(ph);

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::GL,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let surface = instance
        .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
        .ok()?;
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        })
        .await
        .ok()?;
    let backend_label = match adapter.get_info().backend {
        wgpu::Backend::BrowserWebGpu => "WebGPU 4× MSAA",
        wgpu::Backend::Gl => "WebGL2 AA",
        _ => "wgpu Web",
    };
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("KRui WebCharts3d Device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                .using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::Performance,
            ..Default::default()
        })
        .await
        .ok()?;
    let config = configure_surface(&surface, &adapter, &device, pw, ph)?;
    let sample_count = select_sample_count(&adapter, config.format);
    let state = build_state(
        canvas,
        surface,
        (device, queue),
        config,
        sample_count,
        logical,
    );
    Some((state, backend_label))
}

fn select_sample_count(adapter: &wgpu::Adapter, format: wgpu::TextureFormat) -> u32 {
    if adapter.get_info().backend == wgpu::Backend::BrowserWebGpu
        && adapter
            .get_texture_format_features(format)
            .flags
            .sample_count_supported(4)
    {
        4
    } else {
        1
    }
}

fn build_state(
    canvas: web_sys::HtmlCanvasElement,
    surface: wgpu::Surface<'static>,
    dev_queue: (wgpu::Device, wgpu::Queue),
    config: wgpu::SurfaceConfiguration,
    sample_count: u32,
    cached_logical: Size,
) -> WebCharts3dGpuState {
    let (device, queue) = dev_queue;
    let (msaa_view, depth_view) = create_render_targets(
        &device,
        config.format,
        sample_count,
        config.width,
        config.height,
    );
    let WebChartPipelineSet {
        main_uniform_buf,
        floor_uniform_buf,
        main_bind_group,
        floor_bind_group,
        alpha_pipeline,
        opaque_pipeline,
    } = create_shader_resources(&device, config.format, sample_count);
    let vb = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
    let ib = wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST;
    WebCharts3dGpuState {
        wall_v: GrowableBuf::new(&device, "WebCharts3d WallV", vb, 16_384),
        wall_i: GrowableBuf::new(&device, "WebCharts3d WallI", ib, 8_192),
        floor_v: GrowableBuf::new(&device, "WebCharts3d FloorV", vb, 65_536),
        floor_i: GrowableBuf::new(&device, "WebCharts3d FloorI", ib, 16_384),
        opaque_v: GrowableBuf::new(&device, "WebCharts3d OpaqueV", vb, 524_288),
        opaque_i: GrowableBuf::new(&device, "WebCharts3d OpaqueI", ib, 262_144),
        canvas,
        surface,
        device,
        queue,
        config,
        sample_count,
        cached_logical,
        msaa_view,
        depth_view,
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
        last_wall_key: None,
        last_data_key: None,
        last_render_key: None,
        observer: None,
        _observer_cb: None,
    }
}

impl WebCharts3dGpuState {
    pub(super) fn resize_to_canvas(&mut self) -> Size {
        let (logical, (pw, ph)) = canvas_logical_and_physical(&self.canvas);
        self.cached_logical = logical;
        if pw == self.config.width && ph == self.config.height {
            return logical;
        }
        self.canvas.set_width(pw);
        self.canvas.set_height(ph);
        self.config.width = pw.max(1);
        self.config.height = ph.max(1);
        self.surface.configure(&self.device, &self.config);
        let (msaa_view, depth_view) = create_render_targets(
            &self.device,
            self.config.format,
            self.sample_count,
            self.config.width,
            self.config.height,
        );
        self.msaa_view = msaa_view;
        self.depth_view = depth_view;
        logical
    }

    pub(super) fn sync_and_render(&mut self, ctrl: &Chart3dController) {
        let logical = self.cached_logical;
        let (pw, ph) = (self.config.width, self.config.height);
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
        let spec_bits = pack_chart3d_spec_bits(&spec, is_surface_floor);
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
        if self.last_render_key == Some(render_key) {
            return;
        }

        let Some(frame) = self.acquire_surface_frame() else {
            return;
        };
        self.last_render_key = Some(render_key);
        let u_main = pack_chart3d_uniforms(&cam, logical, &spec, is_dark, false);
        self.queue.write_buffer(&self.main_uniform_buf, 0, &u_main);
        if is_surface_floor {
            let u_floor = pack_chart3d_uniforms(&cam, logical, &spec, is_dark, true);
            self.queue
                .write_buffer(&self.floor_uniform_buf, 0, &u_floor);
        }
        let frame_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        self.draw_pass(
            &frame_view,
            Self::clear_color_for_theme(is_dark),
            is_surface_floor,
        );
        self.queue.present(frame);
    }

    fn acquire_surface_frame(&self) -> Option<wgpu::SurfaceTexture> {
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => Some(f),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                match self.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(f)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(f) => Some(f),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn upload_walls(&mut self, wall_key: WallCacheKey, back_signs: (f32, f32)) {
        rebuild_chart3d_walls_into(&mut self.scratch, back_signs);
        self.wall_v.upload(
            &self.device,
            &self.queue,
            bytemuck::cast_slice(&self.scratch.wall_verts),
        );
        self.wall_i.upload(
            &self.device,
            &self.queue,
            bytemuck::cast_slice(&self.scratch.wall_indices),
        );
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
        self.opaque_v.upload(
            &self.device,
            &self.queue,
            bytemuck::cast_slice(&self.scratch.opaque_verts),
        );
        self.floor_v.upload(
            &self.device,
            &self.queue,
            bytemuck::cast_slice(&self.scratch.floor_verts),
        );
        if self.scratch.indices_dirty {
            self.opaque_i.upload(
                &self.device,
                &self.queue,
                bytemuck::cast_slice(&self.scratch.opaque_indices),
            );
            self.floor_i.upload(
                &self.device,
                &self.queue,
                bytemuck::cast_slice(&self.scratch.floor_indices),
            );
        }
        self.opaque_count = self.scratch.opaque_indices.len() as u32;
        self.floor_count = self.scratch.floor_indices.len() as u32;
        self.last_data_key = Some(data_key);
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

    fn draw_pass(
        &self,
        frame_view: &wgpu::TextureView,
        clear: wgpu::Color,
        is_surface_floor: bool,
    ) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("WebCharts3d Encoder"),
            });
        let (view, resolve_target) = match &self.msaa_view {
            Some(msaa) => (msaa, Some(frame_view)),
            None => (frame_view, None),
        };
        let color_store = if resolve_target.is_some() {
            wgpu::StoreOp::Discard
        } else {
            wgpu::StoreOp::Store
        };

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("WebCharts3d Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: color_store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.encode_pass_draws(&mut pass, is_surface_floor);
        }
        self.queue.submit(Some(encoder.finish()));
    }

    fn encode_pass_draws(&self, pass: &mut wgpu::RenderPass<'_>, is_surface_floor: bool) {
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
    }
}

fn pack_chart3d_spec_bits(spec: &Chart3dSpec, is_surface_floor: bool) -> u8 {
    ((spec.kind == Chart3dKind::Bar3d) as u8)
        | ((spec.contours.is_visible() as u8) << 1)
        | ((spec.wireframe.is_visible() as u8) << 2)
        | ((is_surface_floor as u8) << 3)
        | (((spec.color_map as u8) & 0x0f) << 4)
}
