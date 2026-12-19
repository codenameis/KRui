//! GPU partial-damage execution (`ShiftScratch` + clear quad + scissored passes) and parity verification.

use crate::gpu_context::GpuContext;
use crate::sdf_instance::{BoxInstanceSpec, SdfQuadInstance, SurfaceFrameTransform};
use crate::wgpu_compositor::frame_resources::{
    build_wgpu_frame_stats, make_record_env, AuxBinding, EncoderSegment, RecordCounters,
    RootLoadOp, WgpuFrameResources, MAX_LAYER_POOL_DEPTH,
};
use crate::wgpu_compositor_exec::{
    submit_recorded_segment_with_scissor, SegmentSubmitPhase, SubmitTarget,
};
use crate::wgpu_damage::filter_primitives_for_damage;
use krui_core::{
    ActiveBackendKind, DrawPrimitive, FrameRenderStats, GpuResourceLimits, PaintScene,
    ScrollShiftHint,
};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, DamageRect};

fn push_damage_clear_quad(
    segment: &mut EncoderSegment,
    rect: DamageRect,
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
    if let Some(mut inst) = SdfQuadInstance::styled_box(&spec, sf) {
        inst.screen_bounds = [
            rect.x as f32,
            rect.y as f32,
            rect.right() as f32,
            rect.bottom() as f32,
        ];
        let mut init_buf = [true; 1 + MAX_LAYER_POOL_DEPTH];
        segment.push_sdf(0, &mut init_buf, None, inst, AuxBinding::Dummy);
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

/// Executes Case C partial damage rendering on `target` using `ShiftScratch` + scissored passes.
pub(crate) fn composite_scene_damaged(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    scene: &PaintScene,
    target: DamagedRenderTarget<'_>,
    (rects, shifts): (&[DamageRect], &[ScrollShiftHint]),
    limits: GpuResourceLimits,
) -> FrameRenderStats {
    let DamagedRenderTarget {
        texture: target_tex,
        format: target_format,
        vp_size: (vw, vh),
        surface_scale,
        ..
    } = target;
    let limits = limits.normalized();
    if !shifts.is_empty() {
        let mut encoder = ctx
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("KRui Scroll Shift Encoder"),
            });
        res.shift_scratch.encode_scroll_shifts(
            &mut encoder,
            ctx.device(),
            (target_tex, (vw, vh), target_format),
            shifts,
        );
        ctx.queue().submit(std::iter::once(encoder.finish()));
    }
    let max_cmds_scene = scene
        .primitives
        .len()
        .min(limits.max_draw_commands_per_frame);
    let skipped = scene.primitives.len().saturating_sub(max_cmds_scene);
    let (max_cmds, max_depth, use_sc) = res.prepare_scene_targets(
        ctx,
        scene,
        target_format,
        true,
        RootLoadOp::Preserve,
        (vw, vh),
        surface_scale,
        &limits,
    );
    let mut agg_stats = RecordCounters {
        clamped: skipped,
        verts: 0,
        indices: 0,
    };
    let mut submitted_total = 0_usize;
    let prims = &scene.primitives[..max_cmds];
    for &rect in rects {
        let filtered = filter_primitives_for_damage(prims, rect, surface_scale, (vw, vh));
        submitted_total = submitted_total.max(filtered.len());
        render_single_damage_rect(
            res,
            ctx,
            (scene, &filtered),
            target,
            (rect, use_sc, max_depth, limits),
            &mut agg_stats,
        );
    }
    res.layer_pool
        .trim_idle(crate::wgpu_compositor::idle_layer_pool_cap(ctx));
    let _ = build_wgpu_frame_stats(max_cmds, skipped, &agg_stats);
    FrameRenderStats {
        backend_kind: ActiveBackendKind::Wgpu,
        draw_primitives_submitted: submitted_total
            .saturating_sub(agg_stats.clamped.saturating_sub(skipped)),
        draw_primitives_clamped: agg_stats.clamped,
        vertices_generated: agg_stats.verts,
        indices_generated: agg_stats.indices,
    }
}

fn render_single_damage_rect(
    res: &mut WgpuFrameResources,
    ctx: &GpuContext,
    (scene, filtered): (&PaintScene, &[DrawPrimitive]),
    target: DamagedRenderTarget<'_>,
    (rect, use_sc, max_depth, limits): (DamageRect, bool, usize, GpuResourceLimits),
    agg_stats: &mut RecordCounters,
) {
    let DamagedRenderTarget {
        view: target_view,
        format: target_format,
        vp_size,
        surface_scale,
        ..
    } = target;
    let sf = SurfaceFrameTransform {
        surface_scale,
        glyph_raster_scale: surface_scale,
        phys_w: vp_size.0 as f32,
        phys_h: vp_size.1 as f32,
    };
    let scissor = [rect.x, rect.y, rect.width, rect.height];
    let mut env = make_record_env(
        ctx,
        scene,
        None,
        target_view,
        target_format,
        vp_size,
        surface_scale,
        use_sc,
        limits,
    );
    env.root_scissor = Some(scissor);
    let mut initialized_buf = [false; 1 + MAX_LAYER_POOL_DEPTH];
    initialized_buf[0] = true;
    let initialized = &mut initialized_buf[..=max_depth];
    res.segment.clear();
    push_damage_clear_quad(&mut res.segment, rect, scene.clear_color, sf);
    let mut step_stats = RecordCounters {
        clamped: 0,
        verts: 0,
        indices: 0,
    };
    res.record_primitives(filtered, &env, initialized, &mut step_stats);
    agg_stats.clamped += step_stats.clamped;
    agg_stats.verts += step_stats.verts;
    agg_stats.indices += step_stats.indices;
    submit_recorded_segment_with_scissor(
        res,
        ctx,
        SubmitTarget {
            view: target_view,
            format: target_format,
            vp_size,
        },
        use_sc,
        SegmentSubmitPhase::Intermediate,
        Some(scissor),
    );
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
