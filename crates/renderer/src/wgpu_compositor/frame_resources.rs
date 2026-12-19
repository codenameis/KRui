//! Reusable GPU compositor frame buffers, segment ops, and recording environments.

use crate::blur_pass::{BlurChainTargets, BlurStep, LayerTargetPool, OffscreenLayerTarget};
use crate::canvas_cache::CanvasMeshCache;
use crate::gpu_context::GpuContext;
use crate::gradient_lut_cache::GradientLutCache;
use crate::sdf_instance::{SdfQuadInstance, SurfaceFrameTransform};
use crate::tessellate::vertex::GpuVertex;
use crate::wgpu_pipeline::create_sdf_and_canvas_buffers;
use crate::wgpu_scroll_shift::ShiftScratch;
use krui_core::{
    ActiveBackendKind, FrameRenderStats, GpuResourceLimits, PaintScene, ResolvedClipPath,
};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, CssFilterEffect, Mat4};
use std::ops::Range;
use std::sync::Arc;

const INITIAL_SDF_CAP: usize = 1024;
const INITIAL_CANVAS_V_CAP: usize = 2048;
const INITIAL_CANVAS_I_CAP: usize = 6144;
pub(crate) use crate::MAX_LAYER_POOL_DEPTH;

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
    SdfBatch {
        range: Range<u32>,
        aux: AuxBinding,
        needs_effects: bool,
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
        items: Vec<PassDrawItem>,
    },
    BlurChain {
        steps: Vec<BlurStep>,
    },
    StencilClipComposite {
        target_id: usize,
        load_clear: Option<Color>,
        mask_index_range: Range<u32>,
        mask_base_vertex: i32,
        sdf_inst_idx: u32,
        aux: AuxBinding,
    },
}

#[derive(Default)]
pub(crate) struct EncoderSegment {
    pub instances: Vec<SdfQuadInstance>,
    pub canvas_verts: Vec<GpuVertex>,
    pub canvas_indices: Vec<u32>,
    pub blur_uniform_bytes: Vec<u8>,
    pub blur_count: usize,
    pub aux_bind_groups: Vec<Arc<wgpu::BindGroup>>,
    pub ops: Vec<SegmentOp>,
}

impl EncoderSegment {
    pub(crate) fn clear(&mut self) {
        self.instances.clear();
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
    ) -> &mut Vec<PassDrawItem> {
        let needs_new = !matches!(
            self.ops.last(),
            Some(SegmentOp::DrawPass { target_id: tid, .. }) if *tid == target_id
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
                items: Vec::with_capacity(4),
            });
        }
        match self.ops.last_mut() {
            Some(SegmentOp::DrawPass { items, .. }) => items,
            _ => unreachable!(),
        }
    }

    pub(crate) fn push_sdf(
        &mut self,
        target_id: usize,
        initialized: &mut [bool],
        root_clear: Option<Color>,
        inst: SdfQuadInstance,
        aux: AuxBinding,
    ) {
        let idx = self.instances.len() as u32;
        let needs_effects = inst.instance_needs_effects();
        self.instances.push(inst);
        let items = self.ensure_draw_pass(target_id, initialized, root_clear);
        if let Some(PassDrawItem::SdfBatch {
            range,
            aux: prev,
            needs_effects: prev_fx,
        }) = items.last_mut()
        {
            if *prev == aux && *prev_fx == needs_effects && range.end == idx {
                range.end = idx + 1;
                return;
            }
        }
        items.push(PassDrawItem::SdfBatch {
            range: idx..idx + 1,
            aux,
            needs_effects,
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
}

impl RecordCounters {
    pub fn try_reserve(&mut self, v: usize, i: usize, limits: &GpuResourceLimits) -> bool {
        if self.verts + v > limits.max_vertices_per_frame
            || self.indices + i > limits.max_indices_per_frame
        {
            self.clamped += 1;
            false
        } else {
            self.verts += v;
            self.indices += i;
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
    pub use_swapchain_scene: bool,
    pub root_scissor: Option<[u32; 4]>,
    pub limits: GpuResourceLimits,
}

/// Reusable per-surface GPU buffers, `<canvas>` LRU cache, blur chain, and `PushLayer` pool.
pub(crate) struct WgpuFrameResources {
    pub sdf_buf: wgpu::Buffer,
    pub sdf_cap: usize,
    pub canvas_vbuf: wgpu::Buffer,
    pub canvas_v_cap: usize,
    pub canvas_ibuf: wgpu::Buffer,
    pub canvas_i_cap: usize,
    pub canvas_cache: CanvasMeshCache,
    pub gradient_luts: GradientLutCache,
    pub blur_targets: BlurChainTargets,
    pub layer_pool: LayerTargetPool,
    pub stencil_target: Option<((u32, u32), wgpu::Texture, wgpu::TextureView)>,
    pub root_blur_src_bg: Option<(u64, wgpu::BindGroup)>,
    pub swapchain_scene: Option<OffscreenLayerTarget>,
    pub(crate) segment: EncoderSegment,
    pub(crate) shift_scratch: ShiftScratch,
}

impl WgpuFrameResources {
    pub fn new(device: &wgpu::Device) -> Self {
        let (sdf_buf, canvas_vbuf, canvas_ibuf) = create_sdf_and_canvas_buffers(
            device,
            INITIAL_SDF_CAP,
            INITIAL_CANVAS_V_CAP,
            INITIAL_CANVAS_I_CAP,
        );
        Self {
            sdf_buf,
            sdf_cap: INITIAL_SDF_CAP,
            canvas_vbuf,
            canvas_v_cap: INITIAL_CANVAS_V_CAP,
            canvas_ibuf,
            canvas_i_cap: INITIAL_CANVAS_I_CAP,
            canvas_cache: CanvasMeshCache::new(),
            gradient_luts: GradientLutCache::default(),
            blur_targets: BlurChainTargets::default(),
            layer_pool: LayerTargetPool::default(),
            stencil_target: None,
            root_blur_src_bg: None,
            swapchain_scene: None,
            segment: EncoderSegment::default(),
            shift_scratch: ShiftScratch::default(),
        }
    }

    pub fn invalidate_root_blur_bg(&mut self) {
        self.root_blur_src_bg = None;
    }

    pub fn trim_idle_resources(&mut self, device: &wgpu::Device) {
        self.layer_pool.clear();
        self.blur_targets.destroy_idle();
        if let Some(sc) = self.swapchain_scene.take() {
            sc.destroy();
        }
        if let Some((_, old_tex, old_view)) = self.stencil_target.take() {
            drop(old_view);
            old_tex.destroy();
        }
        self.invalidate_root_blur_bg();
        self.segment.clear();
        if self.segment.instances.capacity() > 4096 {
            self.segment.instances.shrink_to(1024);
        }
        let _ = device.poll(wgpu::PollType::Poll);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal helper takes explicit parameters without wrapper struct"
)]
pub(crate) fn make_record_env<'a>(
    ctx: &'a GpuContext,
    scene: &PaintScene,
    clear_color: Option<Color>,
    out_view: &'a wgpu::TextureView,
    out_format: wgpu::TextureFormat,
    (vw, vh): (u32, u32),
    surface_scale: f32,
    use_swapchain_scene: bool,
    limits: GpuResourceLimits,
) -> RecordEnv<'a> {
    RecordEnv {
        ctx,
        clear_color,
        sf: SurfaceFrameTransform {
            surface_scale,
            glyph_raster_scale: scene.scale_factor.clamp(1.0, 4.0),
            phys_w: vw as f32,
            phys_h: vh as f32,
        },
        vp_size: (vw, vh),
        out_view,
        out_format,
        use_swapchain_scene,
        root_scissor: None,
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
