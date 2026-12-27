//! 4× RGSS MSAA software Z-buffered 3D triangle, sphere-impostor, soft-shadow, and AA capsule rasterizer.

use crate::shading3d::{blend_straight_over, linear_to_srgb, srgb_to_linear, ShadeFlags};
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

/// Computes the invalidation key tying a rasterized 3D pick buffer to scene revision, camera, and viewport.
pub(crate) fn raster_state_key(
    scene_rev: u64,
    cam: &crate::chart3d_model::Camera3d,
    size: Size,
) -> (u64, [u32; 3], [u32; 2]) {
    (
        scene_rev,
        [
            cam.yaw_deg.to_bits(),
            cam.pitch_deg.to_bits(),
            cam.distance.to_bits(),
        ],
        [size.width.to_bits(), size.height.to_bits()],
    )
}

/// Reusable 4× MSAA RGBA8 + depth + pick-ID buffer sized proportionally to stage pixels.
#[derive(Clone, Debug, Default)]
pub(crate) struct RasterBuffer3d {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) scale_x: f32,
    pub(crate) scale_y: f32,
    pub(crate) state_key: Option<(u64, [u32; 3], [u32; 2])>,
    pub(super) sample_rgba: Vec<u8>,
    pub(super) sample_depth: Vec<f32>,
    pub(super) sample_mask: Vec<u8>,
    pick_depth: Vec<f32>,
    pub(crate) pick_id: Vec<u32>,
    pub(crate) rgba: Vec<u8>,
    cached_image: Option<DecodedImage>,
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
        self.state_key = None;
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

    /// Packages resolved RGBA8 raster pixels into a shared [`DecodedImage`], reusing the prior
    /// `Arc<[u8]>` allocation and `ImageId` when the rendered pixels are unchanged.
    pub(crate) fn resolve_decoded_image(&mut self) -> Option<DecodedImage> {
        if let Some(prev) = self.cached_image.as_ref() {
            if prev.width == self.width
                && prev.height == self.height
                && prev.rgba8.as_ref() == self.rgba.as_slice()
            {
                return Some(prev.clone());
            }
        }
        if let Some(prev) = self.cached_image.as_mut() {
            if prev.try_reuse_rgba8(self.width, self.height, &self.rgba) {
                return Some(prev.clone());
            }
        }
        let fresh = DecodedImage::from_rgba8(self.width, self.height, self.rgba.clone()).ok()?;
        self.cached_image = Some(fresh.clone());
        Some(fresh)
    }

    /// Looks up front-most pick ID (`0 = background`) under logical cursor coordinates.
    pub(crate) fn pick_at_logical(&self, cursor: [f32; 2]) -> u32 {
        if self.width == 0 || self.height == 0 || !cursor[0].is_finite() || !cursor[1].is_finite() {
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
}

mod draw;

#[derive(Clone, Copy)]
pub(super) struct MsaaFragment {
    pub(super) pass_mask: u8,
    pub(super) z_vals: [f32; 4],
    pub(super) min_z: f32,
    pub(super) rgba: [u8; 4],
    pub(super) pick_id: u32,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn resolve_decoded_image_reuses_unique_arc_buffer_and_advances_id() {
        let mut buf = RasterBuffer3d::default();
        buf.prepare(Size {
            width: 32.0,
            height: 32.0,
        });
        buf.rgba.fill(10);
        let first = buf.resolve_decoded_image().expect("first image");
        let first_id = first.id;
        let first_ptr = Arc::as_ptr(&first.rgba8) as *const u8;
        drop(first);

        buf.rgba.fill(200);
        let second = buf.resolve_decoded_image().expect("reused image");
        assert_ne!(second.id, first_id);
        assert_eq!(Arc::as_ptr(&second.rgba8) as *const u8, first_ptr);
        assert_eq!(second.rgba8[0], 200);
    }
}
