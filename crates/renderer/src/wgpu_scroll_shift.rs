//! Safe-`wgpu` `ShiftScratch` GPU pixel blit for single-axis integer scroll shifts.

use krui_scene::ScrollShiftHint;
use krui_style::DamageRect;

/// Reusable scratch texture (rounded to 64px blocks) for overlap-safe GPU `copy_texture_to_texture` scroll blits.
#[derive(Default)]
pub(crate) struct ShiftScratch {
    tex: Option<((u32, u32), wgpu::TextureFormat, wgpu::Texture)>,
}

impl Drop for ShiftScratch {
    fn drop(&mut self) {
        self.clear();
    }
}

impl ShiftScratch {
    pub(crate) fn clear(&mut self) {
        if let Some((_, _, old_tex)) = self.tex.take() {
            old_tex.destroy();
        }
    }

    fn ensure_scratch(
        &mut self,
        device: &wgpu::Device,
        min_w: u32,
        min_h: u32,
        format: wgpu::TextureFormat,
    ) -> Option<&wgpu::Texture> {
        let max_dim = device.limits().max_texture_dimension_2d.max(1);
        if min_w > max_dim || min_h > max_dim {
            return None;
        }
        let req_w = ((min_w.max(64) + 63) & !63).min(max_dim);
        let req_h = ((min_h.max(64) + 63) & !63).min(max_dim);
        let needs_new = match &self.tex {
            Some(((cw, ch), fmt, _)) => *cw < req_w || *ch < req_h || *fmt != format,
            None => true,
        };
        let new_w = self
            .tex
            .as_ref()
            .map_or(req_w, |((cw, _), _, _)| (*cw).max(req_w))
            .min(max_dim);
        let new_h = self
            .tex
            .as_ref()
            .map_or(req_h, |((_, ch), _, _)| (*ch).max(req_h))
            .min(max_dim);
        if needs_new {
            if let Some((_, _, old_tex)) = self.tex.take() {
                old_tex.destroy();
            }
        }
        Some(
            &self
                .tex
                .get_or_insert_with(|| {
                    let tex = device.create_texture(&wgpu::TextureDescriptor {
                        label: Some("KRui Scroll Shift Scratch Texture"),
                        size: wgpu::Extent3d {
                            width: new_w,
                            height: new_h,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                        texture_binding_view_dimension: None,
                    });
                    ((new_w, new_h), format, tex)
                })
                .2,
        )
    }

    /// Encodes 2-step `target -> scratch -> target` texture copies for each valid scroll shift.
    pub(crate) fn encode_scroll_shifts(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        device: &wgpu::Device,
        (target, (vw, vh), format): (&wgpu::Texture, (u32, u32), wgpu::TextureFormat),
        shifts: &[ScrollShiftHint],
    ) {
        let mut plans = Vec::with_capacity(shifts.len());
        let (mut max_w, mut max_h) = (0_u32, 0_u32);
        for &hint in shifts {
            if let Some(plan) = compute_shift_copy_plan(hint, vw, vh) {
                max_w = max_w.max(plan.copy_w);
                max_h = max_h.max(plan.copy_h);
                plans.push(plan);
            }
        }
        if plans.is_empty() {
            return;
        }
        let Some(scratch) = self.ensure_scratch(device, max_w, max_h, format) else {
            return;
        };
        for plan in plans {
            let extent = wgpu::Extent3d {
                width: plan.copy_w,
                height: plan.copy_h,
                depth_or_array_layers: 1,
            };
            let zero = wgpu::Origin3d::ZERO;
            let src_origin = wgpu::Origin3d {
                x: plan.src_x,
                y: plan.src_y,
                z: 0,
            };
            let dst_origin = wgpu::Origin3d {
                x: plan.dst_x,
                y: plan.dst_y,
                z: 0,
            };
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: target,
                    mip_level: 0,
                    origin: src_origin,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: scratch,
                    mip_level: 0,
                    origin: zero,
                    aspect: wgpu::TextureAspect::All,
                },
                extent,
            );
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: scratch,
                    mip_level: 0,
                    origin: zero,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: target,
                    mip_level: 0,
                    origin: dst_origin,
                    aspect: wgpu::TextureAspect::All,
                },
                extent,
            );
        }
    }
}

struct ShiftCopyPlan {
    src_x: u32,
    src_y: u32,
    dst_x: u32,
    dst_y: u32,
    copy_w: u32,
    copy_h: u32,
}

fn compute_shift_copy_plan(hint: ScrollShiftHint, vw: u32, vh: u32) -> Option<ShiftCopyPlan> {
    let clip: DamageRect = hint.clip_rect_px.clamp_to(vw, vh);
    if clip.is_empty() || (hint.dx_px == 0 && hint.dy_px == 0) {
        return None;
    }
    if hint.dx_px != 0 && hint.dy_px != 0 {
        return None;
    }
    let abs_dx = hint.dx_px.unsigned_abs();
    let abs_dy = hint.dy_px.unsigned_abs();
    if abs_dx >= clip.width || abs_dy >= clip.height {
        return None;
    }
    let copy_w = clip.width - abs_dx;
    let copy_h = clip.height - abs_dy;
    let (src_x, dst_x) = if hint.dx_px < 0 {
        (clip.x + abs_dx, clip.x)
    } else {
        (clip.x, clip.x + abs_dx)
    };
    let (src_y, dst_y) = if hint.dy_px < 0 {
        (clip.y + abs_dy, clip.y)
    } else {
        (clip.y, clip.y + abs_dy)
    };
    Some(ShiftCopyPlan {
        src_x,
        src_y,
        dst_x,
        dst_y,
        copy_w,
        copy_h,
    })
}
