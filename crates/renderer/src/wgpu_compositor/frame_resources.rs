//! Reusable GPU compositor frame buffers, segment ops, and recording environments.

use crate::blur_pass::BlurStep;
use crate::gpu_context::GpuContext;
use crate::lean_instance::LeanQuadInstance;
use crate::sdf_instance::{SdfQuadInstance, SurfaceFrameTransform};
use crate::tessellate::vertex::GpuVertex;
use krui_core::{GpuResourceLimits, ResolvedClipPath};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, CssFilterEffect, Mat4};
use std::ops::Range;
use std::sync::Arc;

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
    pub pending_scroll: Option<(&'a wgpu::Texture, &'a [krui_core::ScrollShiftHint])>,
    pub limits: GpuResourceLimits,
}

mod pool;
pub(crate) use self::pool::{
    accumulate_active_layer_bounds, build_wgpu_frame_stats, make_record_env, RecordEnvSpec,
    WgpuFrameResources,
};
