//! 4× RGSS MSAA software Z-buffered 3D triangle, sphere-impostor, soft-shadow, and AA capsule rasterizer.

use crate::shading3d::{
    blend_straight_over, linear_to_srgb, shade_sphere_studio, smoothstep, srgb_to_linear,
    ShadeFlags,
};
use krui_ui_types::{DecodedImage, Size};

const TARGET_SUPERSAMPLE: f32 = 1.5;
const MAX_RASTER_PIXELS: f32 = 920_000.0;
pub(super) const MASK_ALL_SAMPLES: u8 = 0x0F;
const MASK_UNIFORM_OPAQUE: u8 = 0x1F;
pub(super) const RGSS_OFFSETS: [[f32; 2]; 4] = [
    [-0.375, -0.125],
    [0.125, -0.375],
    [0.375, 0.125],
    [-0.125, 0.375],
];

/// Interpolated triangle vertex in screen + world space.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TriVert3d {
    pub(crate) screen: [f32; 2],
    pub(crate) depth: f32,
    pub(crate) world: [f32; 3],
    pub(crate) normal: [f32; 3],
    pub(crate) scalar: f32,
    pub(crate) uv: [f32; 2],
    pub(crate) ao: f32,
}

/// Per-batch shading parameters passed into [`RasterBuffer3d::draw_triangle`].
#[derive(Clone, Copy)]
pub(crate) struct TriShadeOpts<'a> {
    pub(crate) lut: &'a [[u8; 3]; 256],
    pub(crate) cam_pos: [f32; 3],
    pub(crate) alpha: f32,
    pub(crate) roughness: f32,
    pub(crate) specular: f32,
    pub(crate) flags: ShadeFlags,
    pub(crate) grid_cells: [f32; 2],
    pub(crate) pick_id: u32,
    pub(crate) flat_rgb: Option<[u8; 3]>,
}

/// Reusable 4× MSAA RGBA8 + depth + pick-ID buffer sized proportionally to stage pixels.
#[derive(Clone, Debug, Default)]
pub(crate) struct RasterBuffer3d {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) scale_x: f32,
    pub(crate) scale_y: f32,
    pub(super) sample_rgba: Vec<u8>,
    pub(super) sample_depth: Vec<f32>,
    pub(super) sample_mask: Vec<u8>,
    pick_depth: Vec<f32>,
    pub(crate) pick_id: Vec<u32>,
    pub(crate) rgba: Vec<u8>,
    pub(super) resolved: bool,
}

impl RasterBuffer3d {
    /// Clears and resizes internal 4× MSAA buffers for `logical_size` without freeing capacity.
    pub(crate) fn prepare(&mut self, logical_size: Size) {
        let lw = logical_size.width.max(32.0);
        let lh = logical_size.height.max(32.0);
        let scale = TARGET_SUPERSAMPLE
            .min((MAX_RASTER_PIXELS / (lw * lh)).sqrt())
            .clamp(0.75, 1.6);
        let rw = (lw * scale).round().clamp(32.0, 1600.0) as u32;
        let rh = (lh * scale).round().clamp(32.0, 1000.0) as u32;
        self.width = rw;
        self.height = rh;
        self.scale_x = rw as f32 / lw;
        self.scale_y = rh as f32 / lh;
        let len = (rw as usize) * (rh as usize);
        if self.sample_mask.len() != len {
            self.sample_rgba.resize(len * 16, 0);
            self.sample_depth.resize(len * 4, f32::INFINITY);
            self.sample_mask.resize(len, 0);
            self.pick_depth.resize(len, f32::INFINITY);
            self.pick_id.resize(len, 0);
            self.rgba.resize(len * 4, 0);
        }
        self.sample_mask.fill(0);
        self.pick_id.fill(0);
        self.rgba.fill(0);
        self.resolved = false;
    }

    /// Resolves 4× RGSS subsamples into straight-alpha `rgba` in gamma-correct linear space.
    pub(crate) fn resolve(&mut self) {
        if self.resolved {
            return;
        }
        for idx in 0..self.sample_mask.len() {
            let m = self.sample_mask[idx];
            if m == 0 {
                continue;
            }
            let out_base = idx * 4;
            let s_base = idx * 16;
            if m == MASK_UNIFORM_OPAQUE {
                self.rgba[out_base..out_base + 4]
                    .copy_from_slice(&self.sample_rgba[s_base..s_base + 4]);
                continue;
            }
            let resolved = resolve_four_samples(&self.sample_rgba[s_base..s_base + 16], m);
            self.rgba[out_base..out_base + 4].copy_from_slice(&resolved);
        }
        self.resolved = true;
    }

    /// Packages resolved RGBA8 raster pixels into a unique [`DecodedImage`] frame payload.
    pub(crate) fn to_decoded_image(&self) -> Option<DecodedImage> {
        DecodedImage::from_rgba8(self.width, self.height, self.rgba.clone()).ok()
    }

    /// Looks up front-most pick ID (`0 = background`) under logical cursor coordinates.
    pub(crate) fn pick_at_logical(&self, cursor: [f32; 2]) -> u32 {
        if self.width == 0 || self.height == 0 {
            return 0;
        }
        let cx = (cursor[0] * self.scale_x).round() as i32;
        let cy = (cursor[1] * self.scale_y).round() as i32;
        let exact = self.read_pick_pixel(cx, cy);
        if exact != 0 {
            return exact;
        }
        for r in 1..=4_i32 {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dy.abs() != r {
                        continue;
                    }
                    let id = self.read_pick_pixel(cx + dx, cy + dy);
                    if id != 0 {
                        return id;
                    }
                }
            }
        }
        0
    }

    fn read_pick_pixel(&self, x: i32, y: i32) -> u32 {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return 0;
        }
        let idx = (y as usize) * (self.width as usize) + (x as usize);
        self.pick_id.get(idx).copied().unwrap_or(0)
    }

    pub(super) fn commit_msaa_pixel(&mut self, idx: usize, frag: MsaaFragment) {
        let MsaaFragment {
            pass_mask,
            z_vals,
            min_z,
            rgba,
            pick_id,
        } = frag;
        let old_mask = self.sample_mask[idx];
        let c_base = idx * 16;
        let d_base = idx * 4;
        if rgba[3] == 255 {
            if pass_mask == MASK_ALL_SAMPLES {
                for (s, &z) in z_vals.iter().enumerate() {
                    self.sample_rgba[c_base + s * 4..c_base + s * 4 + 4].copy_from_slice(&rgba);
                    self.sample_depth[d_base + s] = z;
                }
                self.sample_mask[idx] = MASK_UNIFORM_OPAQUE;
            } else {
                for (s, z) in z_vals.into_iter().enumerate() {
                    if (pass_mask & (1_u8 << s)) != 0 {
                        self.sample_rgba[c_base + s * 4..c_base + s * 4 + 4].copy_from_slice(&rgba);
                        self.sample_depth[d_base + s] = z;
                    }
                }
                self.sample_mask[idx] = (old_mask & MASK_ALL_SAMPLES) | pass_mask;
            }
            if pick_id != 0 && (self.pick_id[idx] == 0 || min_z < self.pick_depth[idx]) {
                self.pick_id[idx] = pick_id;
                self.pick_depth[idx] = min_z;
            }
        } else {
            for s in 0..4 {
                let bit = 1_u8 << s;
                if (pass_mask & bit) == 0 {
                    continue;
                }
                let off = c_base + s * 4;
                let dst = [
                    self.sample_rgba[off],
                    self.sample_rgba[off + 1],
                    self.sample_rgba[off + 2],
                    self.sample_rgba[off + 3],
                ];
                let out = if (old_mask & bit) == 0 {
                    self.sample_depth[d_base + s] = f32::INFINITY;
                    rgba
                } else {
                    blend_straight_over(dst, rgba)
                };
                self.sample_rgba[off..off + 4].copy_from_slice(&out);
            }
            self.sample_mask[idx] = (old_mask & MASK_ALL_SAMPLES) | pass_mask;
        }
    }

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
        let cx = center_px[0] * self.scale_x;
        let cy = center_px[1] * self.scale_y;
        let rx = (radii_px[0] * self.scale_x).max(2.0);
        let ry = (radii_px[1] * self.scale_y).max(2.0);
        let min_x = (cx - rx).floor().max(0.0) as i32;
        let max_x = (cx + rx).ceil().min((self.width as i32 - 1) as f32) as i32;
        let min_y = (cy - ry).floor().max(0.0) as i32;
        let max_y = (cy + ry).ceil().min((self.height as i32 - 1) as f32) as i32;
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
        let (abx, aby) = (x1 - x0, y1 - y0);
        let len2 = abx * abx + aby * aby;
        if len2 <= 1e-6 {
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
pub(super) struct MsaaFragment {
    pub(super) pass_mask: u8,
    pub(super) z_vals: [f32; 4],
    pub(super) min_z: f32,
    pub(super) rgba: [u8; 4],
    pub(super) pick_id: u32,
}

#[derive(Clone, Copy)]
struct SphereSample {
    depth: f32,
    base_rgb: [u8; 3],
    pick_id: u32,
}

fn resolve_four_samples(samples: &[u8], mask: u8) -> [u8; 4] {
    let mut r_sum = 0.0_f32;
    let mut g_sum = 0.0_f32;
    let mut b_sum = 0.0_f32;
    let mut a_sum = 0.0_f32;
    for s in 0..4 {
        if (mask & (1_u8 << s)) == 0 {
            continue;
        }
        let base = s * 4;
        let a = f32::from(samples[base + 3]) / 255.0;
        r_sum += srgb_to_linear(samples[base]) * a;
        g_sum += srgb_to_linear(samples[base + 1]) * a;
        b_sum += srgb_to_linear(samples[base + 2]) * a;
        a_sum += a;
    }
    let avg_a = a_sum * 0.25;
    if avg_a <= 1e-4 {
        return [0, 0, 0, 0];
    }
    let inv_a = 1.0 / a_sum;
    [
        linear_to_srgb(r_sum * inv_a),
        linear_to_srgb(g_sum * inv_a),
        linear_to_srgb(b_sum * inv_a),
        (avg_a * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}
