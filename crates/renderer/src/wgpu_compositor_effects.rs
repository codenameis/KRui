//! Wave 4 `wgpu` helpers: multi-stop/conic gradient LUT binding, stencil clip masks, and 3D perspective layers.

use crate::blur_pass::{DualKawasePlanRequest, plan_dual_kawase_steps};
use crate::damage_expand::dual_kawase_blur_pad_px;
use crate::gpu_context::GpuContext;
use crate::gradient_lut_cache::GradientLutCache;
use crate::lean_instance::{LeanEncodeResult, LeanQuadInstance};
use crate::sdf_instance::{
    BoxInstanceSpec, KIND_SAMPLE_AUX_TEX, SdfQuadInstance, SurfaceFrameTransform, encode_clip_geom,
};
use crate::tessellate_aa::AA_TOLERANCE_PHYS_PX;
use crate::tessellate_vertex::{GpuVertex, build_custom_lyon_path, to_ndc};
use crate::wgpu_frame_resources::{
    ActiveLayer, AuxBinding, EncoderSegment, LayerSlotKind, RecordCounters, RecordEnv, SegmentOp,
    WgpuFrameResources, clamp_scissor,
};
use crate::wgpu_pipeline::FormatPipelines;
use krui_scene::ResolvedClipPath;
use krui_style::LayoutRect;
use krui_style::{Affine2, ClipFillRule, Color, CssFilterEffect, Mat4, compute_projective_quad};
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
};
use std::ops::Range;

fn resolve_box_lut_aux(
    segment: &mut EncoderSegment,
    luts: &mut GradientLutCache,
    spec: &BoxInstanceSpec,
    env: &RecordEnv<'_>,
) -> (AuxBinding, f32) {
    match crate::sdf_instance::box_gradient_lut(spec) {
        Some((stops, span)) => match luts.get_or_upload(env.ctx, stops, span) {
            Some((bg, lut_v)) => (AuxBinding::Custom(segment.intern_aux_bg(bg)), lut_v),
            None => (AuxBinding::Dummy, 0.0),
        },
        None => (AuxBinding::Dummy, 0.0),
    }
}

fn push_spec_box(
    segment: &mut EncoderSegment,
    luts: &mut GradientLutCache,
    target_id: usize,
    initialized: &mut [bool],
    spec: &BoxInstanceSpec,
    env: &RecordEnv<'_>,
) {
    match LeanQuadInstance::try_from_styled_box(spec, env.sf) {
        LeanEncodeResult::Lean(li) => {
            segment.push_lean(
                target_id,
                initialized,
                env.clear_color,
                env.root_scissor,
                li,
            );
        }
        LeanEncodeResult::Empty => {}
        LeanEncodeResult::Fallback => {
            if let Some(mut inst) = SdfQuadInstance::styled_box(spec, env.sf) {
                let (aux, lut_v) = resolve_box_lut_aux(segment, luts, spec, env);
                if aux != AuxBinding::Dummy {
                    inst.extra_params[3] = lut_v;
                }
                segment.push_sdf(
                    target_id,
                    initialized,
                    (env.clear_color, env.root_scissor),
                    inst,
                    aux,
                );
            }
        }
    }
}

/// Emits single or stacked linear/radial/conic gradients onto `segment` with cached 256x1 LUTs.
pub(crate) fn emit_box_gradient_stack(
    segment: &mut EncoderSegment,
    luts: &mut GradientLutCache,
    target_id: usize,
    initialized: &mut [bool],
    spec: &BoxInstanceSpec,
    env: &RecordEnv<'_>,
) {
    let linear_plus_other = spec.background_gradient.is_some()
        && (spec.radial_gradient.is_some() || spec.conic_gradient.is_some());
    if linear_plus_other {
        let mut base = *spec;
        base.border_width = 0.0;
        base.radial_gradient = None;
        base.conic_gradient = None;
        push_spec_box(segment, luts, target_id, initialized, &base, env);
        if let Some(rg) = spec.radial_gradient {
            let mut rad = *spec;
            rad.background_color = Color::TRANSPARENT;
            rad.background_gradient = None;
            rad.conic_gradient = None;
            rad.radial_gradient = Some(rg);
            if spec.conic_gradient.is_some() {
                rad.border_width = 0.0;
            }
            push_spec_box(segment, luts, target_id, initialized, &rad, env);
        }
        if let Some(cg) = spec.conic_gradient {
            let mut con = *spec;
            con.background_color = Color::TRANSPARENT;
            con.background_gradient = None;
            con.radial_gradient = None;
            con.conic_gradient = Some(cg);
            push_spec_box(segment, luts, target_id, initialized, &con, env);
        }
        return;
    }
    if spec.radial_gradient.is_some() && spec.conic_gradient.is_some() {
        let mut rad = *spec;
        rad.border_width = 0.0;
        rad.conic_gradient = None;
        push_spec_box(segment, luts, target_id, initialized, &rad, env);
        if let Some(cg) = spec.conic_gradient {
            let mut con = *spec;
            con.background_color = Color::TRANSPARENT;
            con.background_gradient = None;
            con.radial_gradient = None;
            con.conic_gradient = Some(cg);
            push_spec_box(segment, luts, target_id, initialized, &con, env);
        }
        return;
    }
    push_spec_box(segment, luts, target_id, initialized, spec, env);
}

/// Ensures `stencil_target` matches `(vw, vh)` whenever a `StencilClipComposite` op is queued.
pub(crate) fn ensure_stencil_target_if_needed(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    (vw, vh): (u32, u32),
) {
    let needs = res
        .segment
        .ops
        .iter()
        .any(|op| matches!(op, SegmentOp::StencilClipComposite { .. }));
    if !needs
        || res
            .stencil_target
            .as_ref()
            .is_some_and(|(sz, _, _)| *sz == (vw, vh))
    {
        return;
    }
    if let Some((_, old_tex, old_view)) = res.stencil_target.take() {
        drop(old_view);
        old_tex.destroy();
        crate::gpu_context::poll_device_maintenance(ctx.device());
    }
    let tex = ctx.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("KRui Stencil Clip Depth24PlusStencil8"),
        size: wgpu::Extent3d {
            width: vw.max(1),
            height: vh.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth24PlusStencil8,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    res.stencil_target = Some(((vw, vh), tex, view));
}

/// Tessellates `cp` (cached per surface by `Weak<[PathSegment]>`) into `segment` and returns `(base_vertex, index_range)`.
pub(crate) fn tessellate_clip_path_mask(
    segment: &mut EncoderSegment,
    cp: &ResolvedClipPath,
    env: &RecordEnv<'_>,
    counters: &mut RecordCounters,
) -> Option<(i32, Range<u32>)> {
    let sf = env.sf;
    let (verts, indices) = segment.clip_path_cache.get_or_tessellate(cp, sf, || {
        let phys_tx = Affine2::scale(sf.surface_scale, sf.surface_scale) * cp.transform;
        let lyon_path = build_custom_lyon_path(&cp.segments, phys_tx);
        let mut tmp: VertexBuffers<GpuVertex, u32> = VertexBuffers::new();
        let mut fill_tess = FillTessellator::new();
        let rule = match cp.fill_rule {
            ClipFillRule::NonZero => FillRule::NonZero,
            ClipFillRule::EvenOdd => FillRule::EvenOdd,
        };
        let opts = FillOptions::tolerance(AA_TOLERANCE_PHYS_PX).with_fill_rule(rule);
        fill_tess
            .tessellate_path(
                &lyon_path,
                &opts,
                &mut BuffersBuilder::new(&mut tmp, |v: FillVertex| {
                    let p = v.position();
                    GpuVertex {
                        position: to_ndc(p.x, p.y, sf.phys_w, sf.phys_h),
                        uv: [0.0, 0.0],
                        color: [1.0; 4],
                    }
                }),
            )
            .ok()?;
        (!tmp.indices.is_empty()).then_some((tmp.vertices, tmp.indices))
    })?;
    if !counters.try_reserve(verts.len(), indices.len(), &env.limits) {
        return None;
    }
    let base_v = segment.canvas_verts.len() as i32;
    let start_i = segment.canvas_indices.len() as u32;
    segment.canvas_verts.extend_from_slice(verts);
    segment.canvas_indices.extend_from_slice(indices);
    Some((base_v, start_i..segment.canvas_indices.len() as u32))
}

pub(crate) struct PerspectiveCompositeSpec {
    pub(crate) clip: Option<LayoutRect>,
    pub(crate) clip_radius: f32,
    pub(crate) clip_radii: [f32; 4],
    pub(crate) src_rect: LayoutRect,
    pub(crate) mat4: Mat4,
    pub(crate) opacity: f32,
    pub(crate) filter: CssFilterEffect,
}

/// Builds a non-affine projective `KIND_SAMPLE_AUX_TEX` composite quad for `perspective` layers.
pub(crate) fn build_perspective_composite_instance(
    spec: PerspectiveCompositeSpec,
    sf: SurfaceFrameTransform,
) -> Option<SdfQuadInstance> {
    let PerspectiveCompositeSpec {
        clip,
        clip_radius,
        clip_radii: clip_radii_raw,
        src_rect,
        mat4,
        opacity,
        filter,
    } = spec;
    let s = sf.surface_scale;
    let inv_s = 1.0 / s;
    let phys_mat = Mat4::scale(s, s, s) * mat4 * Mat4::scale(inv_s, inv_s, inv_s);
    let (rx, ry, rw, rh) = (
        src_rect.x * s,
        src_rect.y * s,
        src_rect.width * s,
        src_rect.height * s,
    );
    let quad = compute_projective_quad(phys_mat, rx, ry, rw, rh)?;
    let (clip_geom, clip_radii, _) = encode_clip_geom(clip, clip_radius, clip_radii_raw, s)?;
    let x0 = quad.screen_aabb[0].floor().clamp(0.0, sf.phys_w);
    let y0 = quad.screen_aabb[1].floor().clamp(0.0, sf.phys_h);
    let x1 = quad.screen_aabb[2].ceil().clamp(0.0, sf.phys_w);
    let y1 = quad.screen_aabb[3].ceil().clamp(0.0, sf.phys_h);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let h = quad.inv_homography;
    if !h.iter().all(|v| v.is_finite()) {
        return None;
    }
    let has_mat = filter.has_color_matrix();
    let m = filter.to_color_matrix_4x5();
    if has_mat && !m.iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    Some(SdfQuadInstance {
        screen_bounds: [x0, y0, x1, y1],
        center_and_vp: [
            0.5 * sf.phys_w,
            0.5 * sf.phys_h,
            1.0 / sf.phys_w,
            1.0 / sf.phys_h,
        ],
        inv_linear: [1.0, 0.0, 0.0, 1.0],
        box_geom: [rx + 0.5 * rw, ry + 0.5 * rh, 0.5 * rw, 0.5 * rh],
        clip_geom,
        color_a: if has_mat {
            [m[0][0], m[0][1], m[0][2], m[0][4]]
        } else {
            [1.0; 4]
        },
        color_b: if has_mat {
            [m[1][0], m[1][1], m[1][2], m[1][4]]
        } else {
            [0.0; 4]
        },
        grad_start: if has_mat {
            [m[2][0], m[2][1], m[2][2], m[2][4]]
        } else {
            [0.0; 4]
        },
        grad_end: [m[3][3], 0.0, 0.0, 0.0],
        uv_rect: [h[0], h[1], h[2], h[3]],
        shadow_params: [h[4], h[5], h[6], h[7]],
        extra_params: [
            crate::radii::clamp01_finite(opacity),
            h[8],
            1.0 / sf.phys_w,
            1.0 / sf.phys_h,
        ],
        flags: [KIND_SAMPLE_AUX_TEX, u32::from(has_mat), 0, 1],
        corner_radii: [0.0; 4],
        clip_radii,
    })
}

/// Records `popped` composite onto `parent_tid` using `StencilClipComposite` if `clip_path` is set.
pub(crate) fn push_popped_composite_op(
    segment: &mut EncoderSegment,
    popped: &ActiveLayer,
    parent_tid: usize,
    env: &RecordEnv<'_>,
    (initialized, counters): (&mut [bool], &mut RecordCounters),
    (inst, aux): (SdfQuadInstance, AuxBinding),
) {
    if let Some(cp) = popped.clip_path.as_ref() {
        let Some((base_v, idx_range)) = tessellate_clip_path_mask(segment, cp, env, counters)
        else {
            return;
        };
        let clear = if !initialized[parent_tid] {
            initialized[parent_tid] = true;
            if parent_tid == 0 {
                env.clear_color
            } else {
                Some(Color::TRANSPARENT)
            }
        } else {
            None
        };
        let inst_idx = segment.effects_instances.len() as u32;
        segment.effects_instances.push(inst);
        segment.ops.push(SegmentOp::StencilClipComposite {
            target_id: parent_tid,
            load_clear: clear,
            pass_scissor: env.root_scissor.filter(|_| parent_tid == 0),
            mask_index_range: idx_range,
            mask_base_vertex: base_v,
            sdf_inst_idx: inst_idx,
            aux,
        });
        return;
    }
    segment.push_sdf(
        parent_tid,
        initialized,
        (env.clear_color, env.root_scissor),
        inst,
        aux,
    );
}

pub(crate) struct StencilCompositeSpec<'a> {
    pub(crate) pipes: &'a FormatPipelines,
    pub(crate) view: &'a wgpu::TextureView,
    pub(crate) load_clear: Option<Color>,
    pub(crate) mask_idx_range: Range<u32>,
    pub(crate) mask_base_v: i32,
    pub(crate) sdf_idx: u32,
    pub(crate) atlas_bg: &'a wgpu::BindGroup,
    pub(crate) aux_bg: &'a wgpu::BindGroup,
    pub(crate) target_is_srgb: bool,
    pub(crate) vp_size: (u32, u32),
    pub(crate) scissor: Option<[u32; 4]>,
}

pub(crate) fn encode_stencil_clip_composite(
    encoder: &mut wgpu::CommandEncoder,
    res: &WgpuFrameResources,
    ctx: &GpuContext,
    spec: StencilCompositeSpec<'_>,
    clear_fn: impl Fn(Color, bool) -> wgpu::Color,
) {
    let StencilCompositeSpec {
        pipes,
        view,
        load_clear,
        mask_idx_range,
        mask_base_v,
        sdf_idx,
        atlas_bg,
        aux_bg,
        target_is_srgb,
        vp_size: (vw, vh),
        scissor,
    } = spec;
    let Some((_, _, stencil_view)) = res.stencil_target.as_ref() else {
        return;
    };
    let load = match load_clear {
        Some(c) => wgpu::LoadOp::Clear(clear_fn(c, target_is_srgb)),
        None => wgpu::LoadOp::Load,
    };
    let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("KRui StencilClipComposite"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: stencil_view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(0),
                store: wgpu::StoreOp::Discard,
            }),
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    draw_stencil_mask_and_quad(
        &mut rpass,
        res,
        ctx,
        pipes,
        StencilMaskQuadSpec {
            mask_idx_range,
            mask_base_v,
            sdf_idx,
            atlas_bg,
            aux_bg,
            vw,
            vh,
            scissor,
        },
    );
}

struct StencilMaskQuadSpec<'a> {
    mask_idx_range: Range<u32>,
    mask_base_v: i32,
    sdf_idx: u32,
    atlas_bg: &'a wgpu::BindGroup,
    aux_bg: &'a wgpu::BindGroup,
    vw: u32,
    vh: u32,
    scissor: Option<[u32; 4]>,
}

fn draw_stencil_mask_and_quad<'a>(
    rpass: &mut wgpu::RenderPass<'a>,
    res: &'a WgpuFrameResources,
    ctx: &'a GpuContext,
    pipes: &'a FormatPipelines,
    spec: StencilMaskQuadSpec<'a>,
) {
    let StencilMaskQuadSpec {
        mask_idx_range,
        mask_base_v,
        sdf_idx,
        atlas_bg,
        aux_bg,
        vw,
        vh,
        scissor,
    } = spec;
    let (Some(sdf_buf), Some(canvas_vbuf), Some(canvas_ibuf)) = (
        res.sdf_buf.as_ref(),
        res.canvas_vbuf.as_ref(),
        res.canvas_ibuf.as_ref(),
    ) else {
        return;
    };
    let sdf_bytes =
        (res.segment.effects_instances.len() * std::mem::size_of::<SdfQuadInstance>()) as u64;
    let v_bytes = (res.segment.canvas_verts.len() * std::mem::size_of::<GpuVertex>()) as u64;
    let i_bytes = (res.segment.canvas_indices.len() * std::mem::size_of::<u32>()) as u64;
    let Some([sx, sy, sw, sh]) = clamp_scissor(scissor, vw, vh) else {
        return;
    };
    let (stencil_write, sdf_stencil_test) =
        pipes.stencil_pipelines(ctx.device(), ctx.shader(), ctx.pipeline_layout());
    rpass.set_viewport(0.0, 0.0, vw as f32, vh as f32, 0.0, 1.0);
    rpass.set_scissor_rect(sx, sy, sw, sh);
    rpass.set_pipeline(stencil_write);
    rpass.set_stencil_reference(1);
    rpass.set_bind_group(0, atlas_bg, &[]);
    rpass.set_bind_group(1, &ctx.dummy_aux_bg, &[]);
    rpass.set_vertex_buffer(0, canvas_vbuf.slice(0..v_bytes));
    rpass.set_index_buffer(canvas_ibuf.slice(0..i_bytes), wgpu::IndexFormat::Uint32);
    rpass.draw_indexed(mask_idx_range, mask_base_v, 0..1);

    rpass.set_pipeline(sdf_stencil_test);
    rpass.set_stencil_reference(1);
    rpass.set_bind_group(0, atlas_bg, &[]);
    rpass.set_bind_group(1, aux_bg, &[]);
    rpass.set_vertex_buffer(0, sdf_buf.slice(0..sdf_bytes));
    crate::hot_path_counters::record_render_pass();
    crate::hot_path_counters::record_draw_call();
    rpass.draw(0..6, sdf_idx..sdf_idx + 1);
}

fn resolve_perspective_src_rect(
    src_rect: LayoutRect,
    aux: AuxBinding,
    bounds: Option<[f32; 4]>,
    surface_scale: f32,
) -> LayoutRect {
    match (matches!(aux, AuxBinding::BlurredHalfB), bounds) {
        (true, Some(b)) => {
            let s = surface_scale.max(1e-3);
            LayoutRect {
                x: b[0] / s,
                y: b[1] / s,
                width: (b[2] - b[0]) / s,
                height: (b[3] - b[1]) / s,
            }
        }
        _ => src_rect,
    }
}

pub(crate) fn pop_layer_into_parent(
    segment: &mut EncoderSegment,
    popped: &ActiveLayer,
    parent_tid: usize,
    env: &RecordEnv<'_>,
    (initialized, counters): (&mut [bool], &mut RecordCounters),
) {
    let LayerSlotKind::Offscreen(pool_idx) = popped.kind else {
        return;
    };
    if initialized[1 + pool_idx] {
        let mut bounds = popped.drawn_bounds;
        let aux = if popped.filter.blur_px.is_finite() && popped.filter.blur_px > 0.5 {
            if let Some(b) = bounds {
                let pad =
                    dual_kawase_blur_pad_px(popped.filter.blur_px, env.sf.surface_scale).ceil();
                let padded = [
                    (b[0] - pad).max(0.0),
                    (b[1] - pad).max(0.0),
                    (b[2] + pad).min(env.sf.phys_w),
                    (b[3] + pad).min(env.sf.phys_h),
                ];
                bounds = Some(padded);
                let mut steps = Vec::with_capacity(5);
                plan_dual_kawase_steps(
                    DualKawasePlanRequest {
                        src_target_id: 1 + pool_idx,
                        vp_size: env.vp_size,
                        box_bounds: b,
                        blur_phys_px: popped.filter.blur_px.clamp(0.0, 64.0) * env.sf.surface_scale,
                        uniform_align: env.ctx.blur_uniform_align,
                    },
                    &mut segment.blur_uniform_bytes,
                    &mut steps,
                );
                segment.blur_count += steps.len();
                segment.ops.push(SegmentOp::BlurChain { steps });
                AuxBinding::BlurredHalfB
            } else {
                AuxBinding::Layer(pool_idx)
            }
        } else {
            AuxBinding::Layer(pool_idx)
        };
        let inst_opt = if let Some((src_rect, mat4)) = popped.perspective {
            let blur_src_rect =
                resolve_perspective_src_rect(src_rect, aux, bounds, env.sf.surface_scale);
            build_perspective_composite_instance(
                PerspectiveCompositeSpec {
                    clip: popped.clip,
                    clip_radius: popped.clip_radius,
                    clip_radii: popped.clip_radii,
                    src_rect: blur_src_rect,
                    mat4,
                    opacity: popped.opacity,
                    filter: popped.filter,
                },
                env.sf,
            )
        } else {
            SdfQuadInstance::composite_layer(
                crate::sdf_instance_layers::CompositeLayerSpec {
                    clip: popped.clip,
                    clip_radius: popped.clip_radius,
                    clip_radii_raw: popped.clip_radii,
                    local_clip: popped.local_clip,
                    drawn_bounds: bounds,
                    opacity: popped.opacity,
                    filter: popped.filter,
                },
                env.sf,
            )
        };
        if let Some(inst) = inst_opt {
            push_popped_composite_op(
                segment,
                popped,
                parent_tid,
                env,
                (initialized, counters),
                (inst, aux),
            );
        }
    }
}
