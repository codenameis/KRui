//! GPU partial-damage execution (`ShiftScratch` + clear quad + scissored passes) and parity verification.

use crate::gpu_context::GpuContext;
use crate::lean_instance::{LeanEncodeResult, LeanQuadInstance};
use crate::sdf_instance::{BoxInstanceSpec, SdfQuadInstance, SurfaceFrameTransform};
use crate::wgpu_compositor::frame_resources::{
    make_record_env, AuxBinding, EncoderSegment, RecordCounters, RootLoadOp, WgpuFrameResources,
    MAX_LAYER_POOL_DEPTH,
};
use crate::wgpu_compositor_exec::{
    encode_segment_ops_into_encoder, prepare_segment_for_encoder, SubmitTarget,
};
use crate::wgpu_damage::filter_primitives_for_damage;
use krui_core::{
    ActiveBackendKind, FrameRenderStats, GpuResourceLimits, PaintScene, ScrollShiftHint,
};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, DamageRect};
use std::sync::Arc;

fn push_damage_clear_quad(
    segment: &mut EncoderSegment,
    rect: DamageRect,
    scissor: [u32; 4],
    clear_color: Color,
    sf: SurfaceFrameTransform,
) {
    let s = sf.surface_scale.max(1.0);
    let pad = 4.0 / s;
    let spec = BoxInstanceSpec {
        rect: LayoutRect {
            x: rect.x as f32 / s - pad,
            y: rect.y as f32 / s - pad,
            width: rect.width as f32 / s + pad * 2.0,
            height: rect.height as f32 / s + pad * 2.0,
        },
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: clear_color,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius: 0.0,
        corner_radii: [0.0; 4],
    };
    let mut init_buf = [true; 1 + MAX_LAYER_POOL_DEPTH];
    match LeanQuadInstance::try_from_styled_box(&spec, sf) {
        LeanEncodeResult::Lean(li) => {
            segment.push_lean(0, &mut init_buf, None, Some(scissor), li);
        }
        LeanEncodeResult::Empty => {}
        LeanEncodeResult::Fallback => {
            if let Some(inst) = SdfQuadInstance::styled_box(&spec, sf) {
                segment.push_sdf(
                    0,
                    &mut init_buf,
                    (None, Some(scissor)),
                    inst,
                    AuxBinding::Dummy,
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct DamagedRenderTarget<'a> {
    pub(crate) texture: &'a wgpu::Texture,
    pub(crate) view: &'a wgpu::TextureView,
    pub(crate) format: wgpu::TextureFormat,
    pub(crate) vp_size: (u32, u32),
    pub(crate) surface_scale: f32,
}

/// Records all damaged rectangles sequentially into `res.segment` for single-encoder submission.
pub(crate) fn record_damaged_scene_into_segment(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    scene: &PaintScene,
    target: DamagedRenderTarget<'_>,
    (rects, shifts): (&[DamageRect], &[ScrollShiftHint]),
    limits: GpuResourceLimits,
) -> (FrameRenderStats, bool) {
    let DamagedRenderTarget {
        texture: target_tex,
        view: target_view,
        format: target_format,
        vp_size: (vw, vh),
        surface_scale,
    } = target;
    let limits = limits.normalized();
    let max_cmds_scene = scene
        .primitives
        .len()
        .min(limits.max_draw_commands_per_frame);
    let skipped = scene.primitives.len().saturating_sub(max_cmds_scene);
    let (max_cmds, max_depth, use_sc) = res.prepare_scene_targets(
        ctx,
        scene,
        crate::wgpu_compositor::SceneTargetPrep {
            out_format: target_format,
            out_is_sampleable: true,
            root_load: RootLoadOp::Preserve,
            vp_size: (vw, vh),
            surface_scale,
        },
        &limits,
    );
    let mut agg_stats = RecordCounters {
        clamped: skipped,
        verts: 0,
        indices: 0,
    };
    let mut submitted_total = 0_usize;
    let prims = &scene.primitives[..max_cmds];
    res.segment.clear();
    res.current_frame_submits = 0;
    res.pending_shifts_flushed = false;
    let sf = SurfaceFrameTransform {
        surface_scale,
        glyph_raster_scale: scene.scale_factor.clamp(1.0, 4.0),
        phys_w: vw as f32,
        phys_h: vh as f32,
    };
    for &rect in rects {
        let filtered = filter_primitives_for_damage(prims, rect, surface_scale, (vw, vh));
        submitted_total = submitted_total.max(filtered.len());
        let scissor = [rect.x, rect.y, rect.width, rect.height];
        let mut env = make_record_env(
            ctx,
            scene,
            crate::wgpu_compositor::frame_resources::RecordEnvSpec {
                clear_color: None,
                out_view: target_view,
                out_format: target_format,
                out_is_sampleable: true,
                vp_size: (vw, vh),
                surface_scale,
                use_swapchain_scene: use_sc,
                limits,
            },
        );
        env.root_scissor = Some(scissor);
        env.pending_scroll = (!shifts.is_empty()).then_some((target_tex, shifts));
        let mut initialized_buf = [false; 1 + MAX_LAYER_POOL_DEPTH];
        initialized_buf[0] = true;
        let initialized = &mut initialized_buf[..=max_depth];
        push_damage_clear_quad(&mut res.segment, rect, scissor, scene.clear_color, sf);
        let mut step_stats = RecordCounters {
            clamped: 0,
            verts: 0,
            indices: 0,
        };
        res.record_primitives(&filtered, &env, initialized, &mut step_stats);
        agg_stats.clamped += step_stats.clamped;
        agg_stats.verts += step_stats.verts;
        agg_stats.indices += step_stats.indices;
    }
    let stats = build_damage_frame_stats(submitted_total, skipped, &agg_stats);
    (stats, use_sc)
}

fn build_damage_frame_stats(
    submitted_total: usize,
    skipped: usize,
    agg_stats: &RecordCounters,
) -> FrameRenderStats {
    FrameRenderStats {
        backend_kind: ActiveBackendKind::Wgpu,
        draw_primitives_submitted: submitted_total
            .saturating_sub(agg_stats.clamped.saturating_sub(skipped)),
        draw_primitives_clamped: agg_stats.clamped,
        vertices_generated: agg_stats.verts,
        indices_generated: agg_stats.indices,
    }
}

/// Uploads segment buffers once and encodes scroll shifts + all recorded damage ops into `encoder`.
pub(crate) fn encode_damaged_frame_into_encoder(
    encoder: &mut wgpu::CommandEncoder,
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    target: DamagedRenderTarget<'_>,
    shifts: &[ScrollShiftHint],
    use_sc: bool,
) -> Arc<wgpu::BindGroup> {
    let atlas_bg = prepare_segment_for_encoder(
        res,
        ctx,
        crate::wgpu_blur_exec::BlurOutputSpec {
            view: target.view,
            size: target.vp_size,
            use_swapchain_scene: use_sc,
            sampleable: true,
        },
    );
    if !res.pending_shifts_flushed && !shifts.is_empty() {
        res.shift_scratch.encode_scroll_shifts(
            encoder,
            ctx.device(),
            (target.texture, target.vp_size, target.format),
            shifts,
        );
        res.pending_shifts_flushed = true;
    }
    encode_segment_ops_into_encoder(
        encoder,
        (res, ctx),
        &atlas_bg,
        SubmitTarget {
            view: target.view,
            format: target.format,
            vp_size: target.vp_size,
            sampleable: true,
        },
        use_sc,
        None,
    );
    atlas_bg
}

/// Executes Case C partial damage rendering on `target` in one `CommandEncoder` and one `queue.submit()`.
pub(crate) fn composite_scene_damaged(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    scene: &PaintScene,
    target: DamagedRenderTarget<'_>,
    (rects, shifts): (&[DamageRect], &[ScrollShiftHint]),
    limits: GpuResourceLimits,
) -> FrameRenderStats {
    let (stats, use_sc) =
        record_damaged_scene_into_segment(res, ctx, scene, target, (rects, shifts), limits);
    let mut encoder = ctx
        .device()
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("KRui Fused Partial Damage Encoder"),
        });
    drop(encode_damaged_frame_into_encoder(
        &mut encoder,
        res,
        ctx,
        target,
        shifts,
        use_sc,
    ));
    ctx.queue().submit(std::iter::once(encoder.finish()));
    res.current_frame_submits = res.current_frame_submits.saturating_add(1);
    res.last_frame_submit_count = res.current_frame_submits;
    res.root_blur_src_bg = None;
    res.layer_pool
        .trim_idle(crate::wgpu_compositor::idle_layer_pool_cap(ctx));
    stats
}

/// Returns whether `KRUI_VERIFY_DAMAGE_PARITY` enables full-frame readback parity verification.
pub(crate) fn damage_parity_env_enabled() -> bool {
    std::env::var("KRUI_VERIFY_DAMAGE_PARITY")
        .ok()
        .is_some_and(|raw| {
            let trimmed = raw.trim();
            trimmed.parse::<u8>() == Ok(1)
                || trimmed
                    .to_ascii_lowercase()
                    .parse::<bool>()
                    .unwrap_or(false)
        })
}

/// Checks incremental framebuffer parity against a full render when `KRUI_VERIFY_DAMAGE_PARITY` is set.
pub(crate) fn verify_offscreen_parity_if_enabled(
    ctx: &std::sync::Arc<GpuContext>,
    scene: &PaintScene,
    damaged_rgba: &[u8],
    limits: GpuResourceLimits,
) {
    if !damage_parity_env_enabled() {
        return;
    }
    let mut reference = crate::WgpuRenderer::from_context(
        ctx.clone(),
        wgpu::TextureFormat::Rgba8Unorm,
        scene.width,
        scene.height,
        limits,
    );
    let _ = crate::RendererBackend::render_scene(&mut reference, scene);
    if let Some(ref_rgba) = reference.readback_framebuffer() {
        let max_diff = ref_rgba
            .iter()
            .zip(damaged_rgba.iter())
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        if max_diff > 0 || ref_rgba.len() != damaged_rgba.len() {
            eprintln!(
                "[krui-renderer] KRUI_VERIFY_DAMAGE_PARITY mismatch: max_diff={max_diff}, len=({}, {})",
                damaged_rgba.len(),
                ref_rgba.len()
            );
        }
    }
}
