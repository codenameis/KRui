//! Reusable per-surface GPU buffer pool, record environment builder, and layer bound tracking.

use super::{ActiveLayer, EncoderSegment, LayerSlotKind, RecordCounters, RecordEnv};
use crate::blur_pass::{BlurChainTargets, LayerTargetPool, OffscreenLayerTarget};
use crate::canvas_cache::CanvasMeshCache;
use crate::gpu_context::GpuContext;
use crate::gradient_lut_cache::GradientLutCache;
use crate::lean_instance::FrameUniform;
use crate::sdf_instance::SurfaceFrameTransform;
use crate::wgpu_pipeline::{create_frame_uniform_buffer_and_bg, create_lean_buffer};
use crate::wgpu_scroll_shift::ShiftScratch;
use krui_core::{ActiveBackendKind, FrameRenderStats, GpuResourceLimits, PaintScene};
use krui_style::Color;

const INITIAL_LEAN_CAP: usize = 1024;

/// Reusable per-surface GPU buffers, `<canvas>` LRU cache, blur chain, and `PushLayer` pool.
pub(crate) struct WgpuFrameResources {
    pub lean_buf: wgpu::Buffer,
    pub lean_cap: usize,
    pub sdf_buf: Option<wgpu::Buffer>,
    pub sdf_cap: usize,
    pub canvas_vbuf: Option<wgpu::Buffer>,
    pub canvas_v_cap: usize,
    pub canvas_ibuf: Option<wgpu::Buffer>,
    pub canvas_i_cap: usize,
    pub frame_uniform_buf: wgpu::Buffer,
    pub frame_uniform_bg: wgpu::BindGroup,
    pub last_frame_uniform: Option<FrameUniform>,
    pub canvas_cache: CanvasMeshCache,
    pub gradient_luts: GradientLutCache,
    pub blur_targets: BlurChainTargets,
    pub layer_pool: LayerTargetPool,
    pub stencil_target: Option<((u32, u32), wgpu::Texture, wgpu::TextureView)>,
    pub root_blur_src_bg: Option<(u64, wgpu::BindGroup)>,
    pub swapchain_scene: Option<OffscreenLayerTarget>,
    pub(crate) segment: EncoderSegment,
    pub(crate) shift_scratch: ShiftScratch,
    pub(crate) current_frame_submits: u32,
    pub(crate) last_frame_submit_count: u32,
    pub(crate) pending_shifts_flushed: bool,
}

impl WgpuFrameResources {
    pub fn new(device: &wgpu::Device, frame_bgl: &wgpu::BindGroupLayout) -> Self {
        let lean_buf = create_lean_buffer(device, INITIAL_LEAN_CAP);
        let (frame_uniform_buf, frame_uniform_bg) =
            create_frame_uniform_buffer_and_bg(device, frame_bgl);
        Self {
            lean_buf,
            lean_cap: INITIAL_LEAN_CAP,
            sdf_buf: None,
            sdf_cap: 0,
            canvas_vbuf: None,
            canvas_v_cap: 0,
            canvas_ibuf: None,
            canvas_i_cap: 0,
            frame_uniform_buf,
            frame_uniform_bg,
            last_frame_uniform: None,
            canvas_cache: CanvasMeshCache::new(),
            gradient_luts: GradientLutCache::default(),
            blur_targets: BlurChainTargets::default(),
            layer_pool: LayerTargetPool::default(),
            stencil_target: None,
            root_blur_src_bg: None,
            swapchain_scene: None,
            segment: EncoderSegment::default(),
            shift_scratch: ShiftScratch::default(),
            current_frame_submits: 0,
            last_frame_submit_count: 0,
            pending_shifts_flushed: false,
        }
    }

    pub fn invalidate_root_blur_bg(&mut self) {
        self.root_blur_src_bg = None;
    }

    pub fn trim_idle_resources(&mut self, device: &wgpu::Device) {
        self.layer_pool.clear();
        self.blur_targets.destroy_idle();
        self.shift_scratch.clear();
        self.canvas_cache.clear();
        if let Some(sc) = self.swapchain_scene.take() {
            sc.destroy();
        }
        if let Some((_, old_tex, old_view)) = self.stencil_target.take() {
            drop(old_view);
            old_tex.destroy();
        }
        if let Some(buf) = self.sdf_buf.take() {
            buf.destroy();
        }
        self.sdf_cap = 0;
        if let Some(buf) = self.canvas_vbuf.take() {
            buf.destroy();
        }
        self.canvas_v_cap = 0;
        if let Some(buf) = self.canvas_ibuf.take() {
            buf.destroy();
        }
        self.canvas_i_cap = 0;
        self.invalidate_root_blur_bg();
        self.segment.clear();
        if self.segment.lean_instances.capacity() > 4096 {
            self.segment.lean_instances.shrink_to(1024);
        }
        if self.segment.effects_instances.capacity() > 512 {
            self.segment.effects_instances.shrink_to(64);
        }
        crate::gpu_context::poll_device_maintenance(device);
    }
}

pub(crate) struct RecordEnvSpec<'a> {
    pub(crate) clear_color: Option<Color>,
    pub(crate) out_view: &'a wgpu::TextureView,
    pub(crate) out_format: wgpu::TextureFormat,
    pub(crate) out_is_sampleable: bool,
    pub(crate) vp_size: (u32, u32),
    pub(crate) surface_scale: f32,
    pub(crate) use_swapchain_scene: bool,
    pub(crate) limits: GpuResourceLimits,
}

pub(crate) fn make_record_env<'a>(
    ctx: &'a GpuContext,
    scene: &PaintScene,
    spec: RecordEnvSpec<'a>,
) -> RecordEnv<'a> {
    let RecordEnvSpec {
        clear_color,
        out_view,
        out_format,
        out_is_sampleable,
        vp_size: (vw, vh),
        surface_scale,
        use_swapchain_scene,
        limits,
    } = spec;
    RecordEnv {
        ctx,
        clear_color,
        sf: SurfaceFrameTransform {
            surface_scale,
            glyph_raster_scale: crate::radii::sanitize_scale(scene.scale_factor),
            phys_w: vw as f32,
            phys_h: vh as f32,
        },
        vp_size: (vw, vh),
        out_view,
        out_format,
        out_is_sampleable,
        use_swapchain_scene,
        root_scissor: None,
        pending_scroll: None,
        limits,
    }
}

pub(crate) fn build_wgpu_frame_stats(
    max_cmds: usize,
    skipped: usize,
    stats: &RecordCounters,
) -> FrameRenderStats {
    FrameRenderStats {
        backend_kind: ActiveBackendKind::Wgpu,
        draw_primitives_submitted: max_cmds.saturating_sub(stats.clamped.saturating_sub(skipped)),
        draw_primitives_clamped: stats.clamped,
        vertices_generated: stats.verts,
        indices_generated: stats.indices,
    }
}

fn union_bounds(dst: &mut Option<[f32; 4]>, b: [f32; 4]) {
    *dst = Some(match *dst {
        Some(prev) => [
            prev[0].min(b[0]),
            prev[1].min(b[1]),
            prev[2].max(b[2]),
            prev[3].max(b[3]),
        ],
        None => b,
    });
}

pub(crate) fn accumulate_active_layer_bounds(
    layer_stack: &mut [ActiveLayer],
    segment: &EncoderSegment,
    (start_lean, start_sdf, start_cv): (usize, usize, usize),
    env: &RecordEnv<'_>,
) {
    let Some(layer) = layer_stack
        .iter_mut()
        .rev()
        .find(|l| matches!(l.kind, LayerSlotKind::Offscreen(_)))
    else {
        return;
    };
    for inst in &segment.lean_instances[start_lean..] {
        union_bounds(
            &mut layer.drawn_bounds,
            inst.expanded_bounds(env.sf.phys_w, env.sf.phys_h),
        );
    }
    for inst in &segment.effects_instances[start_sdf..] {
        union_bounds(&mut layer.drawn_bounds, inst.screen_bounds);
    }
    for v in &segment.canvas_verts[start_cv..] {
        let px = (v.position[0] * 0.5 + 0.5) * env.sf.phys_w;
        let py = (0.5 - v.position[1] * 0.5) * env.sf.phys_h;
        union_bounds(&mut layer.drawn_bounds, [px, py, px + 1.0, py + 1.0]);
    }
}
