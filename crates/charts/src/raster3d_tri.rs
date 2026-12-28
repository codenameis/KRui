//! 4× RGSS MSAA triangle setup, centroid barycentric interpolation, and linear PBR fragment shading.

use crate::raster3d::{
    MASK_ALL_SAMPLES, MsaaFragment, RGSS_OFFSETS, RasterBuffer3d, TriShadeOpts, TriVert3d,
};
use crate::shading3d::{
    ShadeFlags, StudioMaterial, SurfaceOverlayInput, apply_bar_bevel, apply_surface_overlays,
    norm3, shade_studio_pbr,
};

impl RasterBuffer3d {
    /// Rasterizes one lit triangle with 4× RGSS MSAA, top-left fill tie-break, and centroid shading.
    pub(crate) fn draw_triangle(&mut self, v: [TriVert3d; 3], opts: &TriShadeOpts<'_>) {
        let Some(setup) = TriSetup::new(v, self.width, self.height, (self.scale_x, self.scale_y))
        else {
            return;
        };
        let dt_dxy = setup.scalar_grad();
        let duv_dxy = setup.uv_grad(opts.grid_cells);
        let normal_var = setup.normal_variance();
        let w = self.width as usize;

        for py in setup.min_y..=setup.max_y {
            let fy = py as f32 + 0.5;
            let mut edges = setup.edges_at(setup.min_x as f32 + 0.5, fy);
            for px in setup.min_x..=setup.max_x {
                let cov_mask = setup.coverage_mask(edges);
                if cov_mask != 0 {
                    let idx = (py as usize) * w + (px as usize);
                    self.raster_tri_pixel(
                        (idx, cov_mask),
                        edges,
                        &setup,
                        opts,
                        (dt_dxy, duv_dxy, normal_var),
                    );
                }
                edges[0] += setup.dx_step[0];
                edges[1] += setup.dx_step[1];
                edges[2] += setup.dx_step[2];
            }
        }
        self.resolved = false;
    }

    fn raster_tri_pixel(
        &mut self,
        (idx, cov_mask): (usize, u8),
        edges: [f32; 3],
        setup: &TriSetup,
        opts: &TriShadeOpts<'_>,
        (dt_dxy, duv_dxy, normal_var): ([f32; 2], [f32; 2], f32),
    ) {
        let old_mask = self.sample_mask[idx];
        let d_base = idx * 4;
        let mut pass_mask = 0_u8;
        let mut min_z = f32::INFINITY;
        let mut z_vals = [0.0_f32; 4];

        for (s, z_slot) in z_vals.iter_mut().enumerate() {
            let bit = 1_u8 << s;
            if (cov_mask & bit) == 0 {
                continue;
            }
            let z = setup.depth_at_sample(edges, s);
            let cur_z = if (old_mask & bit) == 0 {
                f32::INFINITY
            } else {
                self.sample_depth[d_base + s]
            };
            if z < cur_z {
                pass_mask |= bit;
                *z_slot = z;
                min_z = min_z.min(z);
            }
        }
        if pass_mask == 0 {
            return;
        }
        let bc = setup.centroid_bary(edges, pass_mask);
        let rgba = shade_tri_fragment(&setup.v, bc, opts, dt_dxy, duv_dxy, normal_var);
        self.commit_msaa_pixel(
            idx,
            MsaaFragment {
                pass_mask,
                z_vals,
                min_z,
                rgba,
                pick_id: opts.pick_id,
            },
        );
    }
}

struct TriSetup {
    min_x: i32,
    max_x: i32,
    min_y: i32,
    max_y: i32,
    dx_step: [f32; 3],
    dy_step: [f32; 3],
    c_off: [f32; 3],
    top_left: [bool; 3],
    rgss_edge_off: [[f32; 4]; 3],
    inv_area: f32,
    v: [TriVert3d; 3],
}

impl TriSetup {
    fn new(mut v: [TriVert3d; 3], rw: u32, rh: u32, (sx, sy): (f32, f32)) -> Option<Self> {
        let mut p = [
            [v[0].screen[0] * sx, v[0].screen[1] * sy],
            [v[1].screen[0] * sx, v[1].screen[1] * sy],
            [v[2].screen[0] * sx, v[2].screen[1] * sy],
        ];
        if p.iter().any(|q| !q[0].is_finite() || !q[1].is_finite())
            || v.iter().any(|vt| !vt.depth.is_finite())
            || rw == 0
            || rh == 0
        {
            return None;
        }
        let mut area =
            (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
        if !area.is_finite() || area.abs() <= 1e-4 {
            return None;
        }
        if area < 0.0 {
            p.swap(1, 2);
            v.swap(1, 2);
            area = -area;
        }
        let min_x = p[0][0].min(p[1][0]).min(p[2][0]).floor().max(0.0) as i32;
        let max_x = p[0][0]
            .max(p[1][0])
            .max(p[2][0])
            .ceil()
            .min((rw as i32 - 1) as f32) as i32;
        let min_y = p[0][1].min(p[1][1]).min(p[2][1]).floor().max(0.0) as i32;
        let max_y = p[0][1]
            .max(p[1][1])
            .max(p[2][1])
            .ceil()
            .min((rh as i32 - 1) as f32) as i32;
        if min_x > max_x || min_y > max_y {
            return None;
        }
        let edges = compute_edges(&p);
        Some(Self {
            min_x,
            max_x,
            min_y,
            max_y,
            dx_step: edges.dx_step,
            dy_step: edges.dy_step,
            c_off: edges.c_off,
            top_left: edges.top_left,
            rgss_edge_off: edges.rgss_off,
            inv_area: 1.0 / area,
            v,
        })
    }

    #[inline]
    fn edges_at(&self, x: f32, y: f32) -> [f32; 3] {
        [
            self.dx_step[0] * x + self.dy_step[0] * y + self.c_off[0],
            self.dx_step[1] * x + self.dy_step[1] * y + self.c_off[1],
            self.dx_step[2] * x + self.dy_step[2] * y + self.c_off[2],
        ]
    }

    #[inline]
    fn coverage_mask(&self, e: [f32; 3]) -> u8 {
        let mut mask = 0_u8;
        for s in 0..4 {
            let e0 = e[0] + self.rgss_edge_off[0][s];
            let e1 = e[1] + self.rgss_edge_off[1][s];
            let e2 = e[2] + self.rgss_edge_off[2][s];
            let i0 = if self.top_left[0] {
                e0 >= 0.0
            } else {
                e0 > 0.0
            };
            let i1 = if self.top_left[1] {
                e1 >= 0.0
            } else {
                e1 > 0.0
            };
            let i2 = if self.top_left[2] {
                e2 >= 0.0
            } else {
                e2 > 0.0
            };
            if i0 && i1 && i2 {
                mask |= 1_u8 << s;
            }
        }
        mask
    }

    #[inline]
    fn depth_at_sample(&self, e: [f32; 3], s: usize) -> f32 {
        let b0 = (e[0] + self.rgss_edge_off[0][s]) * self.inv_area;
        let b1 = (e[1] + self.rgss_edge_off[1][s]) * self.inv_area;
        let b2 = 1.0 - b0 - b1;
        b0 * self.v[0].depth + b1 * self.v[1].depth + b2 * self.v[2].depth
    }

    #[inline]
    fn centroid_bary(&self, e: [f32; 3], pass_mask: u8) -> [f32; 3] {
        if pass_mask == MASK_ALL_SAMPLES {
            let b0 = e[0] * self.inv_area;
            let b1 = e[1] * self.inv_area;
            return [b0, b1, 1.0 - b0 - b1];
        }
        let mut sum = [0.0_f32; 3];
        for s in 0..4 {
            if (pass_mask & (1_u8 << s)) != 0 {
                sum[0] += (e[0] + self.rgss_edge_off[0][s]).max(0.0);
                sum[1] += (e[1] + self.rgss_edge_off[1][s]).max(0.0);
                sum[2] += (e[2] + self.rgss_edge_off[2][s]).max(0.0);
            }
        }
        let norm = (sum[0] + sum[1] + sum[2]).max(1e-6);
        [sum[0] / norm, sum[1] / norm, sum[2] / norm]
    }

    fn scalar_grad(&self) -> [f32; 2] {
        let [s0, s1, s2] = [self.v[0].scalar, self.v[1].scalar, self.v[2].scalar];
        let dtdx =
            (s0 * self.dx_step[0] + s1 * self.dx_step[1] + s2 * self.dx_step[2]) * self.inv_area;
        let dtdy =
            (s0 * self.dy_step[0] + s1 * self.dy_step[1] + s2 * self.dy_step[2]) * self.inv_area;
        [dtdx, dtdy]
    }

    fn uv_grad(&self, cells: [f32; 2]) -> [f32; 2] {
        let [u0, u1, u2] = [
            self.v[0].uv[0] * cells[0],
            self.v[1].uv[0] * cells[0],
            self.v[2].uv[0] * cells[0],
        ];
        let [v0, v1, v2] = [
            self.v[0].uv[1] * cells[1],
            self.v[1].uv[1] * cells[1],
            self.v[2].uv[1] * cells[1],
        ];
        let dudx =
            (u0 * self.dx_step[0] + u1 * self.dx_step[1] + u2 * self.dx_step[2]) * self.inv_area;
        let dudy =
            (u0 * self.dy_step[0] + u1 * self.dy_step[1] + u2 * self.dy_step[2]) * self.inv_area;
        let dvdx =
            (v0 * self.dx_step[0] + v1 * self.dx_step[1] + v2 * self.dx_step[2]) * self.inv_area;
        let dvdy =
            (v0 * self.dy_step[0] + v1 * self.dy_step[1] + v2 * self.dy_step[2]) * self.inv_area;
        [dudx.hypot(dudy).max(0.015), dvdx.hypot(dvdy).max(0.015)]
    }

    fn normal_variance(&self) -> f32 {
        let (n0, n1, n2) = (self.v[0].normal, self.v[1].normal, self.v[2].normal);
        let d01 = (n1[0] - n0[0]).powi(2) + (n1[1] - n0[1]).powi(2) + (n1[2] - n0[2]).powi(2);
        let d02 = (n2[0] - n0[0]).powi(2) + (n2[1] - n0[1]).powi(2) + (n2[2] - n0[2]).powi(2);
        let px_span = (self.max_x - self.min_x + 1).max(1) as f32;
        ((d01.max(d02)) / (px_span * px_span)).clamp(0.0, 0.25)
    }
}

struct EdgeCoeffs {
    dx_step: [f32; 3],
    dy_step: [f32; 3],
    c_off: [f32; 3],
    top_left: [bool; 3],
    rgss_off: [[f32; 4]; 3],
}

fn compute_edges(p: &[[f32; 2]; 3]) -> EdgeCoeffs {
    let pairs = [(p[1], p[2]), (p[2], p[0]), (p[0], p[1])];
    let (mut dx_step, mut dy_step, mut c_off, mut top_left) =
        ([0.0; 3], [0.0; 3], [0.0; 3], [false; 3]);
    let mut rgss_off = [[0.0_f32; 4]; 3];
    for (k, &(a, b)) in pairs.iter().enumerate() {
        let (edx, edy) = (b[0] - a[0], b[1] - a[1]);
        dx_step[k] = -edy;
        dy_step[k] = edx;
        c_off[k] = a[0] * b[1] - a[1] * b[0];
        top_left[k] = edy < 0.0 || (edy == 0.0 && edx > 0.0);
        for (s, [ox, oy]) in RGSS_OFFSETS.into_iter().enumerate() {
            rgss_off[k][s] = dx_step[k] * ox + dy_step[k] * oy;
        }
    }
    EdgeCoeffs {
        dx_step,
        dy_step,
        c_off,
        top_left,
        rgss_off,
    }
}

fn shade_tri_fragment(
    v: &[TriVert3d; 3],
    bc: [f32; 3],
    opts: &TriShadeOpts<'_>,
    dt_dxy: [f32; 2],
    duv_dxy: [f32; 2],
    normal_var: f32,
) -> [u8; 4] {
    let t = (bc[0] * v[0].scalar + bc[1] * v[1].scalar + bc[2] * v[2].scalar).clamp(0.0, 1.0);
    let base = opts
        .flat_rgb
        .unwrap_or_else(|| opts.lut[(t * 255.0).round() as usize]);
    let nx = bc[0] * v[0].normal[0] + bc[1] * v[1].normal[0] + bc[2] * v[2].normal[0];
    let ny = bc[0] * v[0].normal[1] + bc[1] * v[1].normal[1] + bc[2] * v[2].normal[1];
    let nz = bc[0] * v[0].normal[2] + bc[1] * v[1].normal[2] + bc[2] * v[2].normal[2];
    let n = norm3([nx, ny, nz]);
    let wx = bc[0] * v[0].world[0] + bc[1] * v[1].world[0] + bc[2] * v[2].world[0];
    let wy = bc[0] * v[0].world[1] + bc[1] * v[1].world[1] + bc[2] * v[2].world[1];
    let wz = bc[0] * v[0].world[2] + bc[1] * v[1].world[2] + bc[2] * v[2].world[2];
    let view = norm3([
        opts.cam_pos[0] - wx,
        opts.cam_pos[1] - wy,
        opts.cam_pos[2] - wz,
    ]);
    let n_two = if n[0] * view[0] + n[1] * view[1] + n[2] * view[2] < 0.0 {
        [-n[0], -n[1], -n[2]]
    } else {
        n
    };
    let ao = (bc[0] * v[0].ao + bc[1] * v[1].ao + bc[2] * v[2].ao).clamp(0.4, 1.0);
    let mat = StudioMaterial {
        roughness: opts.roughness,
        specular: opts.specular,
        ao,
        normal_var,
    };
    let mut rgb = shade_studio_pbr(base, n_two, view, mat);
    let uv = [
        bc[0] * v[0].uv[0] + bc[1] * v[1].uv[0] + bc[2] * v[2].uv[0],
        bc[0] * v[0].uv[1] + bc[1] * v[1].uv[1] + bc[2] * v[2].uv[1],
    ];
    rgb = apply_surface_overlays(
        rgb,
        SurfaceOverlayInput {
            t,
            uv,
            dt_dxy,
            duv_dxy,
            grid_cells: opts.grid_cells,
            flags: opts.flags,
        },
    );
    if opts.flags.has(ShadeFlags::BEVEL) {
        rgb = apply_bar_bevel(rgb, n_two, uv, duv_dxy);
    }
    [rgb[0], rgb[1], rgb[2], (opts.alpha * 255.0).round() as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tri_setup_rejects_nan_vertices_and_visible_range_guards_nan() {
        let nan_v = TriVert3d {
            screen: [f32::NAN, 10.0],
            depth: 1.0,
            world: [0.0; 3],
            normal: [0.0, 1.0, 0.0],
            scalar: 0.0,
            uv: [0.0; 2],
            ao: 1.0,
        };
        let ok_v = TriVert3d {
            screen: [10.0, 10.0],
            ..nan_v
        };
        assert!(TriSetup::new([nan_v, ok_v, ok_v], 1600, 1000, (1.0, 1.0)).is_none());
        assert_eq!(
            crate::decimate::visible_index_range(&[0.0, f64::NAN, 2.0], 0.0, 2.0),
            0..3
        );
        assert_eq!(
            crate::decimate::visible_index_range(&[0.0, 1.0, 2.0], f64::NAN, 2.0),
            0..0
        );
    }
}
