//! 4× MSAA software rasterization for `Bar3d` prisms and `Scatter3d` sphere impostors.

use super::Viewport3d;
use crate::chart3d_model::{Bar3dData, Camera3d, Chart3dSpec, Scatter3dData};
use crate::raster3d::{RasterBuffer3d, TriShadeOpts, TriVert3d};
use crate::render_3d_pick::slice_bounds_f64;
use crate::shading3d::ShadeFlags;
use krui_ui_types::Size;

pub(super) fn rasterize_bars(
    buf: &mut RasterBuffer3d,
    b: &Bar3dData,
    spec: &Chart3dSpec,
    (v_min, v_max): (f64, f64),
    Viewport3d { cam, size }: Viewport3d<'_>,
    (lut, cam_pos): (&[[u8; 3]; 256], [f32; 3]),
) {
    let (rows, cols) = (b.rows(), b.cols());
    if rows == 0 || cols == 0 {
        return;
    }
    let span = (v_max - v_min).max(1e-9);
    let hw = 0.34 / cols.max(1) as f32;
    let hd = 0.34 / rows.max(1) as f32;

    if spec.floor_projection.is_visible() {
        for r in 0..rows {
            for c in 0..cols {
                let cx = ((c as f32 + 0.5) / cols as f32) - 0.5;
                let cz = ((r as f32 + 0.5) / rows as f32) - 0.5;
                emit_bar_floor_shadow(buf, (cx, cz, hw, hd), cam, size);
            }
        }
    }

    let flags = ShadeFlags::default()
        .with(ShadeFlags::BEVEL, true)
        .with(ShadeFlags::WIREFRAME, spec.wireframe.is_visible());
    for r in 0..rows {
        for c in 0..cols {
            let idx = r * cols + c;
            let val = b.values().get(idx).copied().unwrap_or(0.0);
            if !val.is_finite() {
                continue;
            }
            let t = ((val - v_min) / span).clamp(0.0, 1.0) as f32;
            let cx = ((c as f32 + 0.5) / cols as f32) - 0.5;
            let cz = ((r as f32 + 0.5) / rows as f32) - 0.5;
            let h = t.max(0.03) * 0.85;
            let opts = TriShadeOpts {
                lut,
                cam_pos,
                alpha: 1.0,
                roughness: 0.24,
                specular: 0.40,
                flags,
                grid_cells: [1.0, 1.0],
                pick_id: (idx + 1) as u32,
                flat_rgb: None,
            };
            emit_bar_prism_faces(buf, (cx, cz, hw, hd, h), t, &opts, cam, size);
        }
    }
}

fn emit_bar_floor_shadow(
    buf: &mut RasterBuffer3d,
    (cx, cz, hw, hd): (f32, f32, f32, f32),
    cam: &Camera3d,
    size: Size,
) {
    let (Some((pc, depth)), Some((px, _)), Some((pz, _))) = (
        cam.project([cx, 0.001, cz], size),
        cam.project([cx + hw * 1.38, 0.001, cz], size),
        cam.project([cx, 0.001, cz + hd * 1.38], size),
    ) else {
        return;
    };
    let rx = (px[0] - pc[0]).hypot(px[1] - pc[1]).max(7.0);
    let ry = (pz[0] - pc[0]).hypot(pz[1] - pc[1]).max(5.5);
    buf.draw_soft_floor_disc(pc, depth, [rx, ry], 0.30);
}

type PrismFace = ([[f32; 3]; 4], [f32; 3], [f32; 2]);

fn emit_bar_prism_faces(
    buf: &mut RasterBuffer3d,
    (cx, cz, hw, hd, h): (f32, f32, f32, f32, f32),
    t: f32,
    opts: &TriShadeOpts<'_>,
    cam: &Camera3d,
    size: Size,
) {
    let (x0, x1, z0, z1) = (cx - hw, cx + hw, cz - hd, cz + hd);
    let side_lo = (t * 0.78).clamp(0.0, 1.0);
    let faces: [PrismFace; 5] = [
        (
            [[x0, h, z0], [x1, h, z0], [x1, h, z1], [x0, h, z1]],
            [0.0, 1.0, 0.0],
            [t, t],
        ),
        (
            [[x1, 0.0, z0], [x1, h, z0], [x1, h, z1], [x1, 0.0, z1]],
            [1.0, 0.0, 0.0],
            [side_lo, t],
        ),
        (
            [[x0, 0.0, z1], [x0, h, z1], [x0, h, z0], [x0, 0.0, z0]],
            [-1.0, 0.0, 0.0],
            [side_lo, t],
        ),
        (
            [[x0, 0.0, z1], [x1, 0.0, z1], [x1, h, z1], [x0, h, z1]],
            [0.0, 0.0, 1.0],
            [side_lo, t],
        ),
        (
            [[x1, 0.0, z0], [x0, 0.0, z0], [x0, h, z0], [x1, h, z0]],
            [0.0, 0.0, -1.0],
            [side_lo, t],
        ),
    ];
    for (quad, n, scalars) in faces {
        let center = quad_center(&quad);
        let to_cam = [
            opts.cam_pos[0] - center[0],
            opts.cam_pos[1] - center[1],
            opts.cam_pos[2] - center[2],
        ];
        if to_cam[0] * n[0] + to_cam[1] * n[1] + to_cam[2] * n[2] > -0.04 {
            emit_world_quad(buf, quad, n, scalars, opts, Viewport3d { cam, size });
        }
    }
}

fn emit_world_quad(
    buf: &mut RasterBuffer3d,
    q: [[f32; 3]; 4],
    normal: [f32; 3],
    [s_lo, s_hi]: [f32; 2],
    opts: &TriShadeOpts<'_>,
    view: Viewport3d<'_>,
) {
    let Viewport3d { cam, size } = view;
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut tv = [TriVert3d {
        screen: [0.0; 2],
        depth: 0.0,
        world: [0.0; 3],
        normal,
        scalar: s_lo,
        uv: [0.0; 2],
        ao: 0.74,
    }; 4];
    for i in 0..4 {
        let Some((screen, depth)) = cam.project(q[i], size) else {
            return;
        };
        let is_top = q[i][1] > 1e-4;
        tv[i] = TriVert3d {
            screen,
            depth,
            world: q[i],
            normal,
            scalar: if is_top { s_hi } else { s_lo },
            uv: uv[i],
            ao: if is_top { 1.0 } else { 0.74 },
        };
    }
    buf.draw_triangle([tv[0], tv[1], tv[2]], opts);
    buf.draw_triangle([tv[0], tv[2], tv[3]], opts);
}

#[inline]
fn quad_center(q: &[[f32; 3]; 4]) -> [f32; 3] {
    [
        (q[0][0] + q[1][0] + q[2][0] + q[3][0]) * 0.25,
        (q[0][1] + q[1][1] + q[2][1] + q[3][1]) * 0.25,
        (q[0][2] + q[1][2] + q[2][2] + q[3][2]) * 0.25,
    ]
}

struct ScatterProjected {
    idx: usize,
    fl_px: [f32; 2],
    fl_depth: f32,
    pt_px: [f32; 2],
    pt_depth: f32,
    radius: f32,
    rgb: [u8; 3],
}

pub(super) fn rasterize_scatter(
    buf: &mut RasterBuffer3d,
    sc: &Scatter3dData,
    spec: &Chart3dSpec,
    (v_min, v_max): (f64, f64),
    view: Viewport3d<'_>,
    lut: &[[u8; 3]; 256],
) {
    let Viewport3d { cam, size } = view;
    let (x0, x1) = slice_bounds_f64(sc.xs());
    let (z0, z1) = slice_bounds_f64(sc.zs());
    let (xs, zs, span) = (
        (x1 - x0).max(1e-9),
        (z1 - z0).max(1e-9),
        (v_max - v_min).max(1e-9),
    );
    let n = sc.len();
    let mut items = Vec::with_capacity(n);
    for i in 0..n {
        let (rx, ry, rz) = (sc.xs()[i], sc.ys()[i], sc.zs()[i]);
        if !(rx.is_finite() && ry.is_finite() && rz.is_finite()) {
            continue;
        }
        let nx = ((rx - x0) / xs - 0.5) as f32;
        let nz = ((rz - z0) / zs - 0.5) as f32;
        let t = ((ry - v_min) / span).clamp(0.0, 1.0) as f32;
        let rgb = lut[(t * 255.0).round() as usize];
        let (Some((fl_px, fl_depth)), Some((pt_px, pt_depth))) = (
            cam.project([nx, 0.001, nz], size),
            cam.project([nx, t * 0.85, nz], size),
        ) else {
            continue;
        };
        items.push(ScatterProjected {
            idx: i,
            fl_px,
            fl_depth,
            pt_px,
            pt_depth,
            radius: (15.5 / pt_depth).clamp(4.8, 9.6),
            rgb,
        });
    }
    items.sort_by(|a, b| b.pt_depth.total_cmp(&a.pt_depth));

    if spec.floor_projection.is_visible() {
        for item in &items {
            buf.draw_soft_floor_disc(
                item.fl_px,
                item.fl_depth,
                [(item.radius * 0.92).max(4.0), (item.radius * 0.56).max(2.6)],
                0.28,
            );
        }
    }
    for item in &items {
        buf.draw_segment_depth(
            item.fl_px,
            item.fl_depth + 0.008,
            item.pt_px,
            item.pt_depth + 0.008,
            [148, 175, 212, 128],
        );
        buf.draw_sphere_impostor(
            item.pt_px,
            item.pt_depth,
            item.radius,
            item.rgb,
            (item.idx + 1) as u32,
        );
    }
}
