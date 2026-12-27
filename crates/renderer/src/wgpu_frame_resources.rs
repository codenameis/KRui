//! Reusable GPU compositor frame buffers, segment ops, recording environments, and pool utilities.

use crate::blur_pass::{BlurChainTargets, BlurStep, LayerTargetPool, OffscreenLayerTarget};
use crate::canvas_cache::CanvasMeshCache;
use crate::gpu_context::GpuContext;
use crate::gradient_lut_cache::GradientLutCache;
use crate::lean_instance::{FrameUniform, LeanQuadInstance};
use crate::sdf_instance::{SdfQuadInstance, SurfaceFrameTransform};
use crate::tessellate_vertex::GpuVertex;
use crate::wgpu_pipeline::{create_frame_uniform_buffer_and_bg, create_lean_buffer};
use crate::wgpu_scroll_shift::ShiftScratch;
use krui_scene::{
    ActiveBackendKind, FrameRenderStats, GpuResourceLimits, PaintScene, ResolvedClipPath,
};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color, CssFilterEffect, Mat4};
use std::ops::Range;
use std::sync::Arc;

pub(crate) use crate::MAX_LAYER_POOL_DEPTH;

const INITIAL_LEAN_CAP: usize = 1024;

pub(crate) fn idle_layer_pool_cap(ctx: &GpuContext) -> usize {
    if ctx.memory_budget().is_low_memory {
        0
    } else {
        1
    }
}

pub(crate) fn clamp_scissor(scissor: Option<[u32; 4]>, vw: u32, vh: u32) -> Option<[u32; 4]> {
    let [sx, sy, sw, sh] = scissor.unwrap_or([0, 0, vw, vh]);
    if vw == 0 || vh == 0 || sx >= vw || sy >= vh || sw == 0 || sh == 0 {
        return None;
    }
    let w = sw.min(vw - sx);
    let h = sh.min(vh - sy);
    (w > 0 && h > 0).then_some([sx, sy, w, h])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootLoadOp {
    Clear,
    Preserve,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuxBinding {
    Dummy,
    BlurredHalfB,
    Layer(usize),
    Custom(usize),
}

pub(crate) enum PassDrawItem {
    LeanBatch {
        range: Range<u32>,
    },
    SdfBatch {
        range: Range<u32>,
        aux: AuxBinding,
    },
    Canvas {
        index_range: Range<u32>,
        base_vertex: i32,
        scissor: Option<[u32; 4]>,
    },
}

pub(crate) enum SegmentOp {
    DrawPass {
        target_id: usize,
        load_clear: Option<Color>,
        pass_scissor: Option<[u32; 4]>,
        items: Vec<PassDrawItem>,
    },
    BlurChain {
        steps: Vec<BlurStep>,
    },
    StencilClipComposite {
        target_id: usize,
        load_clear: Option<Color>,
        pass_scissor: Option<[u32; 4]>,
        mask_index_range: Range<u32>,
        mask_base_vertex: i32,
        sdf_inst_idx: u32,
        aux: AuxBinding,
    },
}

#[derive(Default)]
pub(crate) struct EncoderSegment {
    pub lean_instances: Vec<LeanQuadInstance>,
    pub effects_instances: Vec<SdfQuadInstance>,
    pub canvas_verts: Vec<GpuVertex>,
    pub canvas_indices: Vec<u32>,
    pub blur_uniform_bytes: Vec<u8>,
    pub blur_count: usize,
    pub aux_bind_groups: Vec<Arc<wgpu::BindGroup>>,
    pub ops: Vec<SegmentOp>,
}

impl EncoderSegment {
    pub(crate) fn clear(&mut self) {
        self.lean_instances.clear();
        self.effects_instances.clear();
        self.canvas_verts.clear();
        self.canvas_indices.clear();
        self.blur_uniform_bytes.clear();
        self.blur_count = 0;
        self.aux_bind_groups.clear();
        self.ops.clear();
    }

    pub(crate) fn intern_aux_bg(&mut self, bg: Arc<wgpu::BindGroup>) -> usize {
        if let Some(pos) = self
            .aux_bind_groups
            .iter()
            .position(|existing| Arc::ptr_eq(existing, &bg))
        {
            return pos;
        }
        let idx = self.aux_bind_groups.len();
        self.aux_bind_groups.push(bg);
        idx
    }

    pub(crate) fn ensure_draw_pass(
        &mut self,
        target_id: usize,
        initialized: &mut [bool],
        root_clear: Option<Color>,
        pass_scissor: Option<[u32; 4]>,
    ) -> Option<&mut Vec<PassDrawItem>> {
        let eff_scissor = pass_scissor.filter(|_| target_id == 0);
        let needs_new = !matches!(
            self.ops.last(),
            Some(SegmentOp::DrawPass {
                target_id: tid,
                pass_scissor: prev_s,
                ..
            }) if *tid == target_id && *prev_s == eff_scissor
        );
        if needs_new {
            let clear = if !initialized[target_id] {
                initialized[target_id] = true;
                if target_id == 0 {
                    root_clear
                } else {
                    Some(Color::TRANSPARENT)
                }
            } else {
                None
            };
            self.ops.push(SegmentOp::DrawPass {
                target_id,
                load_clear: clear,
                pass_scissor: eff_scissor,
                items: Vec::with_capacity(4),
            });
        }
        match self.ops.last_mut() {
            Some(SegmentOp::DrawPass { items, .. }) => Some(items),
            _ => None,
        }
    }

    pub(crate) fn push_lean(
        &mut self,
        target_id: usize,
        initialized: &mut [bool],
        root_clear: Option<Color>,
        pass_scissor: Option<[u32; 4]>,
        inst: LeanQuadInstance,
    ) {
        let idx = self.lean_instances.len() as u32;
        self.lean_instances.push(inst);
        let Some(items) = self.ensure_draw_pass(target_id, initialized, root_clear, pass_scissor)
        else {
            return;
        };
        if let Some(PassDrawItem::LeanBatch { range }) = items.last_mut() {
            if range.end == idx {
                range.end = idx + 1;
                return;
            }
        }
        items.push(PassDrawItem::LeanBatch {
            range: idx..idx + 1,
        });
    }

    pub(crate) fn push_sdf(
        &mut self,
        target_id: usize,
        initialized: &mut [bool],
        (root_clear, pass_scissor): (Option<Color>, Option<[u32; 4]>),
        inst: SdfQuadInstance,
        aux: AuxBinding,
    ) {
        let idx = self.effects_instances.len() as u32;
        self.effects_instances.push(inst);
        let Some(items) = self.ensure_draw_pass(target_id, initialized, root_clear, pass_scissor)
        else {
            return;
        };
        if let Some(PassDrawItem::SdfBatch { range, aux: prev }) = items.last_mut() {
            if *prev == aux && range.end == idx {
                range.end = idx + 1;
                return;
            }
        }
        items.push(PassDrawItem::SdfBatch {
            range: idx..idx + 1,
            aux,
        });
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum LayerSlotKind {
    Offscreen(usize),
    Overflow { prev_inline_opacity: f32 },
}

pub(crate) struct ActiveLayer {
    pub kind: LayerSlotKind,
    pub clip: Option<LayoutRect>,
    pub clip_radius: f32,
    pub clip_radii: [f32; 4],
    pub local_clip: Option<(LayoutRect, [f32; 4], Affine2)>,
    pub clip_path: Option<ResolvedClipPath>,
    pub perspective: Option<(LayoutRect, Mat4)>,
    pub opacity: f32,
    pub filter: CssFilterEffect,
    pub drawn_bounds: Option<[f32; 4]>,
}

pub(crate) struct RecordCounters {
    pub clamped: usize,
    pub verts: usize,
    pub indices: usize,
    pub bypass_budget: bool,
}

impl RecordCounters {
    pub fn try_reserve(&mut self, v: usize, i: usize, limits: &GpuResourceLimits) -> bool {
        if self.bypass_budget {
            return true;
        }
        if self.verts.saturating_add(v) > limits.max_vertices_per_frame
            || self.indices.saturating_add(i) > limits.max_indices_per_frame
        {
            self.clamped += 1;
            false
        } else {
            self.verts = self.verts.saturating_add(v);
            self.indices = self.indices.saturating_add(i);
            true
        }
    }
}

pub(crate) struct RecordEnv<'a> {
    pub ctx: &'a GpuContext,
    pub clear_color: Option<Color>,
    pub sf: SurfaceFrameTransform,
    pub vp_size: (u32, u32),
    pub out_view: &'a wgpu::TextureView,
    pub out_format: wgpu::TextureFormat,
    pub out_is_sampleable: bool,
    pub use_swapchain_scene: bool,
    pub root_scissor: Option<[u32; 4]>,
    pub pending_scroll: Option<(&'a wgpu::Texture, &'a [krui_scene::ScrollShiftHint])>,
    pub limits: GpuResourceLimits,
}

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
