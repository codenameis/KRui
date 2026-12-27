//! Wave 4 `wgpu` helpers: multi-stop/conic gradient LUT binding, stencil clip masks, and 3D perspective layers.

use crate::gpu_context::GpuContext;
use crate::gradient_lut_cache::GradientLutCache;
use crate::lean_instance::{LeanEncodeResult, LeanQuadInstance};
use crate::sdf_instance::{BoxInstanceSpec, SdfQuadInstance};
use crate::tessellate::vertex::{build_custom_lyon_path, to_ndc, GpuVertex};
use crate::tessellate_aa::AA_TOLERANCE_PHYS_PX;
use crate::wgpu_compositor::frame_resources::{
    AuxBinding, EncoderSegment, RecordCounters, RecordEnv, SegmentOp, WgpuFrameResources,
};
use krui_core::ResolvedClipPath;
use krui_style::{Affine2, ClipFillRule, Color};
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
};
use std::ops::Range;

fn resolve_box_lut_aux(
    segment: &mut EncoderSegment,
    luts: &mut GradientLutCache,
    spec: &BoxInstanceSpec,
    env: &RecordEnv<'_>,
) -> AuxBinding {
    match crate::sdf_instance::box_gradient_lut(spec) {
        Some((stops, span)) => {
            let bg = luts.get_or_upload(env.ctx, stops, span);
            AuxBinding::Custom(segment.intern_aux_bg(bg))
        }
        None => AuxBinding::Dummy,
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
            if let Some(inst) = SdfQuadInstance::styled_box(spec, env.sf) {
                let aux = resolve_box_lut_aux(segment, luts, spec, env);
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

/// Tessellates `cp` into `segment` and returns `(base_vertex, index_range)`.
pub(crate) fn tessellate_clip_path_mask(
    segment: &mut EncoderSegment,
    cp: &ResolvedClipPath,
    env: &RecordEnv<'_>,
    counters: &mut RecordCounters,
) -> Option<(i32, Range<u32>)> {
    let sf = env.sf;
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
    if tmp.indices.is_empty()
        || !counters.try_reserve(tmp.vertices.len(), tmp.indices.len(), &env.limits)
    {
        return None;
    }
    let base_v = segment.canvas_verts.len() as i32;
    let start_i = segment.canvas_indices.len() as u32;
    segment.canvas_verts.extend(tmp.vertices);
    segment.canvas_indices.extend(tmp.indices);
    Some((base_v, start_i..segment.canvas_indices.len() as u32))
}

mod stencil_composite;
pub(crate) use self::stencil_composite::{
    encode_stencil_clip_composite, pop_layer_into_parent, StencilCompositeSpec,
};
