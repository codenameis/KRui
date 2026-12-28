//! Sphere impostor, contact shadow disc, and anti-aliased depth capsule rasterization.

use super::{MASK_ALL_SAMPLES, MsaaFragment, RGSS_OFFSETS, RasterBuffer3d};
use crate::shading3d::{blend_straight_over, shade_sphere_studio, smoothstep};

impl RasterBuffer3d {
    /// Draws a 4× RGSS MSAA shaded sphere impostor with smooth silhouette and spherical Z-intersection.
    pub(crate) fn draw_sphere_impostor(
        &mut self,
        center_px: [f32; 2],
        depth: f32,
        radius_px: f32,
        base_rgb: [u8; 3],
        pick_id: u32,
    ) {
        let cx = center_px[0] * self.scale_x;
        let cy = center_px[1] * self.scale_y;
        let rx = (radius_px * self.scale_x).max(2.2);
        let ry = (radius_px * self.scale_y).max(2.2);
        if !(cx.is_finite()
            && cy.is_finite()
            && rx.is_finite()
            && ry.is_finite()
            && depth.is_finite())
        {
            return;
        }
        let min_x = (cx - rx - 1.5).floor().max(0.0) as i32;
        let max_x = (cx + rx + 1.5).ceil().min((self.width as i32 - 1) as f32) as i32;
        let min_y = (cy - ry - 1.5).floor().max(0.0) as i32;
        let max_y = (cy + ry + 1.5).ceil().min((self.height as i32 - 1) as f32) as i32;
        let w = self.width as usize;

        for py in min_y..=max_y {
            let cy_p = py as f32 + 0.5;
            for px in min_x..=max_x {
                let cx_p = px as f32 + 0.5;
                let idx = (py as usize) * w + (px as usize);
                self.raster_sphere_pixel(
                    idx,
                    (cx_p, cy_p),
                    (cx, cy, rx, ry),
                    SphereSample {
                        depth,
                        base_rgb,
                        pick_id,
                    },
                );
            }
        }
        self.resolved = false;
    }

    fn raster_sphere_pixel(
        &mut self,
        idx: usize,
        p: (f32, f32),
        (cx, cy, rx, ry): (f32, f32, f32, f32),
        sample: SphereSample,
    ) {
        let SphereSample {
            depth,
            base_rgb,
            pick_id,
        } = sample;
        let old_mask = self.sample_mask[idx];
        let d_base = idx * 4;
        let mut pass_mask = 0_u8;
        let mut z_vals = [0.0_f32; 4];
        let mut min_z = f32::INFINITY;

        for (s, [ox, oy]) in RGSS_OFFSETS.into_iter().enumerate() {
            let dx = (p.0 + ox - cx) / rx;
            let dy = (p.1 + oy - cy) / ry;
            let r2 = dx * dx + dy * dy;
            if r2 > 1.0 {
                continue;
            }
            let z = depth - (1.0 - r2).sqrt() * 0.025;
            let bit = 1_u8 << s;
            let cur_z = if (old_mask & bit) == 0 {
                f32::INFINITY
            } else {
                self.sample_depth[d_base + s]
            };
            if z < cur_z {
                pass_mask |= bit;
                z_vals[s] = z;
                min_z = min_z.min(z);
            }
        }
        if pass_mask == 0 {
            return;
        }
        let mut nx = (p.0 - cx) / rx;
        let mut ny = (p.1 - cy) / ry;
        let r = nx.hypot(ny);
        if r > 0.99 {
            nx *= 0.99 / r;
            ny *= 0.99 / r;
        }
        let lit = shade_sphere_studio(nx, -ny, base_rgb);
        self.commit_msaa_pixel(
            idx,
            MsaaFragment {
                pass_mask,
                z_vals,
                min_z,
                rgba: [lit[0], lit[1], lit[2], 255],
                pick_id,
            },
        );
    }

    /// Draws an elliptical radial contact shadow onto the floor with depth testing.
    pub(crate) fn draw_soft_floor_disc(
        &mut self,
        center_px: [f32; 2],
        depth: f32,
        radii_px: [f32; 2],
        max_alpha: f32,
    ) {
        if self.width == 0
            || self.height == 0
            || !center_px[0].is_finite()
            || !center_px[1].is_finite()
            || !depth.is_finite()
            || !radii_px[0].is_finite()
            || !radii_px[1].is_finite()
            || !max_alpha.is_finite()
            || max_alpha <= 0.0
        {
            return;
        }
        let cx = center_px[0] * self.scale_x;
        let cy = center_px[1] * self.scale_y;
        let rx = (radii_px[0] * self.scale_x).max(2.0);
        let ry = (radii_px[1] * self.scale_y).max(2.0);
        if !cx.is_finite() || !cy.is_finite() || !rx.is_finite() || !ry.is_finite() {
            return;
        }
        let min_x = (cx - rx).floor().max(0.0) as i32;
        let max_x = (cx + rx).ceil().min((self.width as i32 - 1) as f32) as i32;
        let min_y = (cy - ry).floor().max(0.0) as i32;
        let max_y = (cy + ry).ceil().min((self.height as i32 - 1) as f32) as i32;
        if min_x > max_x || min_y > max_y {
            return;
        }
        let w = self.width as usize;

        for py in min_y..=max_y {
            let dy = (py as f32 + 0.5 - cy) / ry;
            for px in min_x..=max_x {
                let dx = (px as f32 + 0.5 - cx) / rx;
                let r = dx.hypot(dy);
                if r >= 1.0 {
                    continue;
                }
                let a = ((1.0 - smoothstep(0.15, 1.0, r)) * max_alpha * 255.0).round() as u8;
                if a == 0 {
                    continue;
                }
                let idx = (py as usize) * w + (px as usize);
                self.blend_translucent_depth(idx, depth, [8, 12, 22, a]);
            }
        }
        self.resolved = false;
    }

    /// Draws a depth-tested subpixel anti-aliased capsule segment with zero stair-stepping.
    pub(crate) fn draw_segment_depth(
        &mut self,
        p0: [f32; 2],
        d0: f32,
        p1: [f32; 2],
        d1: f32,
        rgba: [u8; 4],
    ) {
        let (x0, y0) = (p0[0] * self.scale_x, p0[1] * self.scale_y);
        let (x1, y1) = (p1[0] * self.scale_x, p1[1] * self.scale_y);
        if !(x0.is_finite()
            && y0.is_finite()
            && x1.is_finite()
            && y1.is_finite()
            && d0.is_finite()
            && d1.is_finite())
        {
            return;
        }
        let (abx, aby) = (x1 - x0, y1 - y0);
        let len2 = abx * abx + aby * aby;
        if !(len2.is_finite() && len2 > 1e-6) {
            return;
        }
        let half_w = 0.56 * self.scale_x.max(1.0);
        let outer = half_w + 0.72;
        let pad = outer.ceil() + 1.0;
        let mut x_lo = x0.min(x1) - pad;
        let mut x_hi = x0.max(x1) + pad;
        let mut y_lo = y0.min(y1) - pad;
        let mut y_hi = y0.max(y1) + pad;
        x_lo = x_lo.floor().max(0.0);
        x_hi = x_hi.ceil().min((self.width as i32 - 1) as f32);
        y_lo = y_lo.floor().max(0.0);
        y_hi = y_hi.ceil().min((self.height as i32 - 1) as f32);
        if x_lo > x_hi || y_lo > y_hi {
            return;
        }
        let major_x = abx.abs() >= aby.abs();
        if major_x {
            for px in (x_lo as i32)..=(x_hi as i32) {
                let mid_y = y0 + aby * (((px as f32 + 0.5) - x0) / abx);
                let py0 = (mid_y - pad).floor().max(y_lo) as i32;
                let py1 = (mid_y + pad).ceil().min(y_hi) as i32;
                for py in py0..=py1 {
                    self.raster_capsule_px(
                        (px, py),
                        (x0, y0, abx, aby, len2),
                        (d0, d1),
                        (half_w, outer),
                        rgba,
                    );
                }
            }
        } else {
            for py in (y_lo as i32)..=(y_hi as i32) {
                let mid_x = x0 + abx * (((py as f32 + 0.5) - y0) / aby);
                let px0 = (mid_x - pad).floor().max(x_lo) as i32;
                let px1 = (mid_x + pad).ceil().min(x_hi) as i32;
                for px in px0..=px1 {
                    self.raster_capsule_px(
                        (px, py),
                        (x0, y0, abx, aby, len2),
                        (d0, d1),
                        (half_w, outer),
                        rgba,
                    );
                }
            }
        }
        self.resolved = false;
    }

    fn raster_capsule_px(
        &mut self,
        (px, py): (i32, i32),
        seg: (f32, f32, f32, f32, f32),
        (d0, d1): (f32, f32),
        (half_w, outer): (f32, f32),
        rgba: [u8; 4],
    ) {
        let idx = (py as usize) * (self.width as usize) + (px as usize);
        let cx = px as f32 + 0.5;
        let cy = py as f32 + 0.5;
        let t = (((cx - seg.0) * seg.2 + (cy - seg.1) * seg.3) / seg.4).clamp(0.0, 1.0);
        let dx = cx - (seg.0 + seg.2 * t);
        let dy = cy - (seg.1 + seg.3 * t);
        let dist = dx.hypot(dy);
        if dist >= outer {
            return;
        }
        let cov = 1.0 - smoothstep((half_w - 0.35).max(0.0), outer, dist);
        let a = (f32::from(rgba[3]) * cov).round() as u8;
        if a == 0 {
            return;
        }
        let z = d0 + (d1 - d0) * t;
        self.blend_translucent_depth(idx, z, [rgba[0], rgba[1], rgba[2], a]);
    }

    fn blend_translucent_depth(&mut self, idx: usize, z: f32, src: [u8; 4]) {
        let old_mask = self.sample_mask[idx];
        let d_base = idx * 4;
        let c_base = idx * 16;
        let mut added = 0_u8;
        for s in 0..4 {
            let bit = 1_u8 << s;
            let cur_z = if (old_mask & bit) == 0 {
                f32::INFINITY
            } else {
                self.sample_depth[d_base + s]
            };
            if z < cur_z {
                let off = c_base + s * 4;
                let out = if (old_mask & bit) == 0 {
                    self.sample_depth[d_base + s] = f32::INFINITY;
                    src
                } else {
                    blend_straight_over(
                        [
                            self.sample_rgba[off],
                            self.sample_rgba[off + 1],
                            self.sample_rgba[off + 2],
                            self.sample_rgba[off + 3],
                        ],
                        src,
                    )
                };
                self.sample_rgba[off..off + 4].copy_from_slice(&out);
                added |= bit;
            }
        }
        if added != 0 {
            self.sample_mask[idx] = (old_mask & MASK_ALL_SAMPLES) | added;
        }
    }
}

#[derive(Clone, Copy)]
struct SphereSample {
    depth: f32,
    base_rgb: [u8; 3],
    pick_id: u32,
}
