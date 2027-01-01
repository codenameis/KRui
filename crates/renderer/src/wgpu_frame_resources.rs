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

pub(crate) fn intersect_scissors(a: [u32; 4], b: [u32; 4]) -> Option<[u32; 4]> {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = a[0].saturating_add(a[2]).min(b[0].saturating_add(b[2]));
    let y1 = a[1].saturating_add(a[3]).min(b[1].saturating_add(b[3]));
    let w = x1.saturating_sub(x0);
    let h = y1.saturating_sub(y0);
    (w > 0 && h > 0).then_some([x0, y0, w, h])
}

pub(crate) fn intersect_opt_scissors(
    a: Option<[u32; 4]>,
    b: Option<[u32; 4]>,
) -> Option<Option<[u32; 4]>> {
    match (a, b) {
        (None, None) => Some(None),
        (Some(x), None) | (None, Some(x)) => Some(Some(x)),
        (Some(x), Some(y)) => intersect_scissors(x, y).map(Some),
    }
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
        scissor: Option<[u32; 4]>,
    },
    SdfBatch {
        range: Range<u32>,
        aux: AuxBinding,
        scissor: Option<[u32; 4]>,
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
        pass_scissor: Option<[u32; 4]>,
        mask_index_range: Range<u32>,
        mask_base_vertex: i32,
        sdf_inst_idx: u32,
        aux: AuxBinding,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ClipPathCacheKey {
    segments_len: usize,
    fill_rule: u8,
    q_transform: [i32; 6],
    q_surface_scale: i32,
    phys_w: u32,
    phys_h: u32,
}

struct CachedClipPathMesh {
    key: ClipPathCacheKey,
    segments_weak: std::sync::Weak<[krui_ui_types::PathSegment]>,
    verts: Vec<GpuVertex>,
    indices: Vec<u32>,
    last_tick: u64,
}

const MAX_CLIP_PATH_CACHE_ENTRIES: usize = 32;

/// Bounded per-surface LRU cache of Lyon-tessellated `clip-path` stencil masks (`G6`).
#[derive(Default)]
pub(crate) struct ClipPathMeshCache {
    entries: Vec<CachedClipPathMesh>,
    tick: u64,
}

impl ClipPathMeshCache {
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    pub(crate) fn get_or_tessellate(
        &mut self,
        cp: &krui_scene::ResolvedClipPath,
        sf: crate::sdf_instance::SurfaceFrameTransform,
        build: impl FnOnce() -> Option<(Vec<GpuVertex>, Vec<u32>)>,
    ) -> Option<(&[GpuVertex], &[u32])> {
        self.tick = self.tick.wrapping_add(1);
        let q = |v: f32, s: f32| {
            if v.is_finite() {
                (v * s).round() as i32
            } else {
                0
            }
        };
        let key = ClipPathCacheKey {
            segments_len: cp.segments.len(),
            fill_rule: match cp.fill_rule {
                krui_style::ClipFillRule::NonZero => 0,
                krui_style::ClipFillRule::EvenOdd => 1,
            },
            q_transform: [
                q(cp.transform.a, 1024.0),
                q(cp.transform.b, 1024.0),
                q(cp.transform.c, 1024.0),
                q(cp.transform.d, 1024.0),
                q(cp.transform.tx, 16.0),
                q(cp.transform.ty, 16.0),
            ],
            q_surface_scale: q(sf.surface_scale, 64.0),
            phys_w: sf.phys_w as u32,
            phys_h: sf.phys_h as u32,
        };
        let weak = std::sync::Arc::downgrade(&cp.segments);
        if let Some(pos) = self.entries.iter().position(|e| {
            e.key == key
                && e.segments_weak.strong_count() > 0
                && std::sync::Weak::ptr_eq(&e.segments_weak, &weak)
        }) {
            self.entries[pos].last_tick = self.tick;
            let e = &self.entries[pos];
            return Some((e.verts.as_slice(), e.indices.as_slice()));
        }
        let (verts, indices) = build()?;
        if self.entries.len() >= MAX_CLIP_PATH_CACHE_ENTRIES {
            let dead = self
                .entries
                .iter()
                .position(|e| e.segments_weak.strong_count() == 0);
            let victim = dead.or_else(|| {
                self.entries
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, e)| e.last_tick)
                    .map(|(i, _)| i)
            });
            if let Some(idx) = victim {
                self.entries.swap_remove(idx);
            }
        }
        self.entries.push(CachedClipPathMesh {
            key,
            segments_weak: weak,
            verts,
            indices,
            last_tick: self.tick,
        });
        let last = self.entries.last()?;
        Some((last.verts.as_slice(), last.indices.as_slice()))
    }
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
    pub clip_path_cache: ClipPathMeshCache,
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
        _pass_scissor: Option<[u32; 4]>,
    ) -> Option<&mut Vec<PassDrawItem>> {
        let is_uninit = !initialized.get(target_id).copied().unwrap_or(false);
        let needs_new = is_uninit
            || !matches!(
                self.ops.last(),
                Some(SegmentOp::DrawPass { target_id: tid, .. }) if *tid == target_id
            );
        if needs_new {
            let clear = if let Some(slot) = initialized.get_mut(target_id)
                && !*slot
            {
                *slot = true;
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
        let eff_scissor = pass_scissor.filter(|_| target_id == 0);
        let Some(items) = self.ensure_draw_pass(target_id, initialized, root_clear, None) else {
            return;
        };
        if let Some(PassDrawItem::LeanBatch {
            range,
            scissor: prev_s,
        }) = items.last_mut()
            && *prev_s == eff_scissor
            && range.end == idx
        {
            range.end = idx + 1;
            return;
        }
        items.push(PassDrawItem::LeanBatch {
            range: idx..idx + 1,
            scissor: eff_scissor,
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
        let eff_scissor = pass_scissor.filter(|_| target_id == 0);
        let Some(items) = self.ensure_draw_pass(target_id, initialized, root_clear, None) else {
            return;
        };
        if let Some(PassDrawItem::SdfBatch {
            range,
            aux: prev,
            scissor: prev_s,
        }) = items.last_mut()
            && *prev == aux
            && *prev_s == eff_scissor
            && range.end == idx
        {
            range.end = idx + 1;
            return;
        }
        items.push(PassDrawItem::SdfBatch {
            range: idx..idx + 1,
            aux,
            scissor: eff_scissor,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BlurUsageState {
    #[default]
    Unused,
    UsedSinceTrim,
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
    pub root_blur_src_bg: Option<((u64, u64), wgpu::BindGroup)>,
    pub swapchain_scene: Option<OffscreenLayerTarget>,
    pub(crate) segment: EncoderSegment,
    pub(crate) shift_scratch: ShiftScratch,
    pub(crate) current_frame_submits: u32,
    pub(crate) last_frame_submit_count: u32,
    pub(crate) pending_shifts_flushed: bool,
    pub(crate) glyph_raster_budget: u32,
    pub(crate) glyphs_rastered_this_frame: u32,
    pub(crate) pending_glyphs: bool,
    pub(crate) pending_glyph_damage: Vec<krui_ui_types::DamageRect>,
    pub(crate) damage_filter_scratch: Vec<Option<usize>>,
    blur_usage: BlurUsageState,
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
            glyph_raster_budget: krui_scene::DEFAULT_GLYPH_RASTER_BUDGET,
            glyphs_rastered_this_frame: 0,
            pending_glyphs: false,
            pending_glyph_damage: Vec::new(),
            damage_filter_scratch: Vec::new(),
            blur_usage: BlurUsageState::Unused,
        }
    }

    pub(crate) fn mark_blur_used(&mut self) {
        self.blur_usage = BlurUsageState::UsedSinceTrim;
    }

    pub(crate) fn take_used_blur_since_last_trim(&mut self) -> bool {
        matches!(
            std::mem::replace(&mut self.blur_usage, BlurUsageState::Unused),
            BlurUsageState::UsedSinceTrim
        )
    }

    pub(crate) fn prune_dead_caches(
        &mut self,
        device: &wgpu::Device,
        keep_blur_targets: bool,
    ) -> bool {
        let mut freed = self.canvas_cache.prune_dead_weak() > 0;
        if !keep_blur_targets && self.blur_targets.chain.is_some() {
            self.blur_targets.destroy_idle();
            self.invalidate_root_blur_bg();
            freed = true;
        }
        if self.gradient_luts.trim_idle() > 0 {
            freed = true;
        }
        if freed {
            crate::gpu_context::poll_device_maintenance(device);
        }
        freed
    }

    pub(crate) fn begin_frame_resources(&mut self) {
        self.glyphs_rastered_this_frame = 0;
        self.pending_glyphs = false;
        self.pending_glyph_damage.clear();
        self.gradient_luts.begin_frame();
    }

    pub fn invalidate_root_blur_bg(&mut self) {
        self.root_blur_src_bg = None;
    }

    pub fn trim_idle_resources(&mut self, device: &wgpu::Device, keep_blur_targets: bool) {
        self.layer_pool.clear();
        if !keep_blur_targets {
            self.blur_targets.destroy_idle();
        }
        self.shift_scratch.clear();
        self.canvas_cache.clear();
        self.gradient_luts.trim_idle();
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
        self.segment.clip_path_cache.clear();
        self.damage_filter_scratch.clear();
        self.damage_filter_scratch.shrink_to_fit();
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
