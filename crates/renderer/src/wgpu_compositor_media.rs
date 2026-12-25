//! Canvas and raster/external image primitive emission helpers for `WgpuFrameResources`.

mod glyphs;
pub(crate) use glyphs::GlyphEmitCtx;

use crate::sdf_instance::SdfQuadInstance;
use crate::tessellate::compute_physical_scissor;
use crate::wgpu_compositor::frame_resources::{
    ActiveLayer, AuxBinding, LayerSlotKind, PassDrawItem, RecordCounters, RecordEnv,
    WgpuFrameResources,
};
use crate::wgpu_compositor_wave4::pop_layer_into_parent;
use krui_core::ImageSource;
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color};
use std::sync::Arc;

fn reserve_canvas_budget(
    prim_clamped: bool,
    vert_len: usize,
    idx_len: usize,
    counters: &mut RecordCounters,
    limits: &krui_core::GpuResourceLimits,
) -> bool {
    let over_cap = counters.verts + vert_len > limits.max_vertices_per_frame
        || counters.indices + idx_len > limits.max_indices_per_frame;
    if prim_clamped || over_cap {
        counters.clamped += 1;
        if over_cap {
            return false;
        }
    }
    counters.verts += vert_len;
    counters.indices += idx_len;
    true
}

#[derive(Clone, Copy)]
pub(crate) struct MediaClip {
    pub(crate) rect: Option<LayoutRect>,
    pub(crate) radius: f32,
    pub(crate) radii: [f32; 4],
}

pub(crate) struct CanvasBatchDraw<'a> {
    pub(crate) target_id: usize,
    pub(crate) viewport: LayoutRect,
    pub(crate) clip: MediaClip,
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
    pub(crate) commands: &'a Arc<[krui_core::CanvasCommand]>,
}

pub(crate) struct ImageQuadDraw<'a> {
    pub(crate) rect: LayoutRect,
    pub(crate) uv_rect: [f32; 4],
    pub(crate) clip: MediaClip,
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
    pub(crate) border_radius: f32,
    pub(crate) source: &'a ImageSource,
}

pub(crate) struct TextGlyphDraw<'a> {
    pub(crate) origin: (f32, f32),
    pub(crate) clip: MediaClip,
    pub(crate) transform: Affine2,
    pub(crate) opacity: f32,
    pub(crate) color: Color,
    pub(crate) glyphs: &'a [krui_text::RasterizedGlyph],
}

struct CanvasMeshDraw<'a> {
    target_id: usize,
    verts: &'a [crate::tessellate::GpuVertex],
    indices: &'a [u32],
    scissor: Option<[u32; 4]>,
    clip: MediaClip,
}

impl WgpuFrameResources {
    pub(crate) fn emit_canvas_batch(
        &mut self,
        draw: CanvasBatchDraw<'_>,
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
        free_layers: &mut Vec<usize>,
    ) {
        let CanvasBatchDraw {
            target_id,
            viewport,
            clip: clip_spec,
            transform,
            opacity,
            commands,
        } = draw;
        if opacity <= 0.0 {
            return;
        }
        if commands
            .iter()
            .any(|c| matches!(c, krui_core::CanvasCommand::PushClip { .. }))
        {
            self.emit_clipped_canvas_batch(target_id, draw, env, initialized, counters);
            return;
        }
        let MediaClip { rect: clip, .. } = clip_spec;
        let (vw, vh) = env.vp_size;
        let Some(scissor) = compute_physical_scissor(clip, env.sf.surface_scale, vw, vh) else {
            return;
        };
        let logical_vp = (
            env.sf.phys_w / env.sf.surface_scale,
            env.sf.phys_h / env.sf.surface_scale,
        );
        let cached = self.canvas_cache.get_or_tessellate(
            commands,
            crate::canvas_cache::CanvasTessellateSpec {
                viewport,
                surface_scale: env.sf.surface_scale,
                transform,
                opacity,
                logical_vp,
                limits: env.limits,
            },
        );
        let (verts, indices, prim_clamped) = cached.as_ref();
        if !reserve_canvas_budget(
            *prim_clamped,
            verts.len(),
            indices.len(),
            counters,
            &env.limits,
        ) || verts.is_empty()
            || indices.is_empty()
        {
            return;
        }
        self.push_canvas_draw(
            CanvasMeshDraw {
                target_id,
                verts,
                indices,
                scissor,
                clip: clip_spec,
            },
            env,
            initialized,
            free_layers,
        );
    }

    fn emit_clipped_canvas_batch(
        &mut self,
        target_id: usize,
        draw: CanvasBatchDraw<'_>,
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
    ) {
        if let Some(decoded) = self.canvas_cache.get_or_rasterize_clipped(
            draw.commands,
            draw.viewport,
            env.sf.surface_scale,
        ) {
            self.emit_image_primitive(
                target_id,
                ImageQuadDraw {
                    rect: draw.viewport,
                    uv_rect: [0.0, 0.0, 1.0, 1.0],
                    clip: draw.clip,
                    transform: draw.transform,
                    opacity: draw.opacity,
                    border_radius: 0.0,
                    source: &ImageSource::Decoded(decoded),
                },
                env,
                initialized,
                counters,
            );
        }
    }

    fn push_canvas_draw(
        &mut self,
        mesh: CanvasMeshDraw<'_>,
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        free_layers: &mut Vec<usize>,
    ) {
        let CanvasMeshDraw {
            target_id,
            verts,
            indices,
            scissor,
            clip:
                MediaClip {
                    rect: clip,
                    radius: clip_radius,
                    radii: clip_radii,
                },
        } = mesh;
        let base_vertex = self.segment.canvas_verts.len() as i32;
        let idx_start = self.segment.canvas_indices.len() as u32;
        self.segment.canvas_verts.extend_from_slice(verts);
        self.segment.canvas_indices.extend_from_slice(indices);
        let idx_end = self.segment.canvas_indices.len() as u32;
        let max_r = clip_radii.into_iter().fold(clip_radius, f32::max);
        let need_rounded = match clip {
            Some(clip_rect) if (max_r * env.sf.surface_scale) > 0.5 => {
                let radii = if clip_radii.into_iter().any(|r| r > 0.0) {
                    clip_radii
                } else {
                    [clip_radius; 4]
                };
                verts_touch_rounded_corners(
                    verts,
                    indices,
                    RoundedCornerClipSpec {
                        clip: clip_rect,
                        radii,
                        surface_scale: env.sf.surface_scale,
                        phys_w: env.sf.phys_w,
                        phys_h: env.sf.phys_h,
                    },
                )
            }
            _ => false,
        };
        let rounded_layer = need_rounded.then(|| free_layers.pop()).flatten();
        let draw_tid = match rounded_layer {
            Some(pool_idx) => {
                initialized[1 + pool_idx] = false;
                1 + pool_idx
            }
            None => target_id,
        };
        let Some(items) =
            self.segment
                .ensure_draw_pass(draw_tid, initialized, env.clear_color, env.root_scissor)
        else {
            return;
        };
        items.push(PassDrawItem::Canvas {
            index_range: idx_start..idx_end,
            base_vertex,
            scissor,
        });
        if let Some(pool_idx) = rounded_layer {
            let layer = ActiveLayer {
                kind: LayerSlotKind::Offscreen(pool_idx),
                clip,
                clip_radius,
                clip_radii,
                local_clip: None,
                clip_path: None,
                perspective: None,
                opacity: 1.0,
                filter: krui_style::CssFilterEffect::IDENTITY,
                drawn_bounds: Some([0.0, 0.0, env.sf.phys_w, env.sf.phys_h]),
            };
            pop_layer_into_parent(&mut self.segment, &layer, target_id, env, initialized);
            free_layers.push(pool_idx);
        }
    }
}

struct RoundedCornerClipSpec {
    clip: LayoutRect,
    radii: [f32; 4],
    surface_scale: f32,
    phys_w: f32,
    phys_h: f32,
}

fn verts_touch_rounded_corners(
    verts: &[crate::tessellate::GpuVertex],
    indices: &[u32],
    spec: RoundedCornerClipSpec,
) -> bool {
    let RoundedCornerClipSpec {
        clip,
        radii,
        surface_scale,
        phys_w,
        phys_h,
    } = spec;
    if verts.is_empty() || indices.len() < 3 {
        return false;
    }
    let scale = surface_scale.max(1.0);
    let lw = (phys_w / scale).max(1.0);
    let lh = (phys_h / scale).max(1.0);
    let eps = 1.5 / scale;
    let (x0, y0, x1, y1) = (clip.x, clip.y, clip.x + clip.width, clip.y + clip.height);
    let raw = [
        (
            radii[0],
            x0 - eps,
            x0 + radii[0] + eps,
            y0 - eps,
            y0 + radii[0] + eps,
        ),
        (
            radii[1],
            x1 - radii[1] - eps,
            x1 + eps,
            y0 - eps,
            y0 + radii[1] + eps,
        ),
        (
            radii[2],
            x1 - radii[2] - eps,
            x1 + eps,
            y1 - radii[2] - eps,
            y1 + eps,
        ),
        (
            radii[3],
            x0 - eps,
            x0 + radii[3] + eps,
            y1 - radii[3] - eps,
            y1 + eps,
        ),
    ];
    let mut ndc = [[0.0_f32; 4]; 4];
    let mut n = 0_usize;
    for (r, cx0, cx1, cy0, cy1) in raw {
        if r * scale > 0.5 {
            ndc[n] = [
                (cx0 / lw) * 2.0 - 1.0,
                (cx1 / lw) * 2.0 - 1.0,
                1.0 - (cy1 / lh) * 2.0,
                1.0 - (cy0 / lh) * 2.0,
            ];
            n += 1;
        }
    }
    if n == 0 {
        return false;
    }
    let active = &ndc[..n];
    indices.as_chunks::<3>().0.iter().any(|tri| {
        let (Some(a), Some(b), Some(c)) = (
            verts.get(tri[0] as usize),
            verts.get(tri[1] as usize),
            verts.get(tri[2] as usize),
        ) else {
            return false;
        };
        let tmin_x = a.position[0].min(b.position[0]).min(c.position[0]);
        let tmax_x = a.position[0].max(b.position[0]).max(c.position[0]);
        let tmin_y = a.position[1].min(b.position[1]).min(c.position[1]);
        let tmax_y = a.position[1].max(b.position[1]).max(c.position[1]);
        active.iter().any(|&[nx0, nx1, ny0, ny1]| {
            tmax_x >= nx0 && tmin_x <= nx1 && tmax_y >= ny0 && tmin_y <= ny1
        })
    })
}

impl WgpuFrameResources {
    pub(crate) fn emit_image_primitive(
        &mut self,
        target_id: usize,
        draw: ImageQuadDraw<'_>,
        env: &RecordEnv<'_>,
        initialized: &mut [bool],
        counters: &mut RecordCounters,
    ) {
        let ImageQuadDraw {
            rect,
            uv_rect,
            clip:
                MediaClip {
                    rect: clip,
                    radius: clip_radius,
                    radii: clip_radii,
                },
            transform,
            opacity,
            border_radius,
            source,
        } = draw;
        if !counters.try_reserve(4, 6, &env.limits) {
            return;
        }
        let is_premul = matches!(source, ImageSource::Decoded(_));
        let Some(inst) = SdfQuadInstance::image_quad(
            crate::sdf_instance_aux::ImageQuadSpec {
                rect,
                uv_rect,
                clip,
                clip_radius,
                clip_radii,
                transform,
                opacity,
                border_radius,
                is_premultiplied: is_premul,
            },
            env.sf,
        ) else {
            return;
        };
        let aux_bg = match source {
            ImageSource::Decoded(img) => {
                let desired_dim = crate::image_cache::compute_desired_image_upload_dim(
                    rect,
                    uv_rect,
                    transform,
                    env.sf.surface_scale,
                );
                Some(env.ctx.resolve_image_aux_bg(img, desired_dim))
            }
            ImageSource::External { id, .. } => env.ctx.resolve_external_aux_bg(*id),
        };
        let Some(bg) = aux_bg else {
            return;
        };
        let aux_idx = self.segment.intern_aux_bg(bg);
        self.segment.push_sdf(
            target_id,
            initialized,
            (env.clear_color, env.root_scissor),
            inst,
            AuxBinding::Custom(aux_idx),
        );
    }
}
