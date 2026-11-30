//! Commercial 3-stage 3D rendering (`Back Walls` -> `PBR Surface/Bars/Scatter` -> `Single-Batch Front Overlay`).

use crate::chart3d_data::{Camera3d, Chart3dDataset, Chart3dSpec, Hit3d};
use crate::ids::ScaleKind;
use crate::raster3d::RasterBuffer3d;
use crate::render_3d_chrome::{
    compute_axis_3d_meta, draw_colormap_bar, draw_orientation_triad, flush_deferred_texts,
    Axis3dMeta, DeferredText3d,
};
pub(crate) use crate::render_3d_pick::{
    pick_3d_from_buffer_with_bounds, pick_3d_point_with_bounds,
};
pub use crate::render_3d_pick::{pick_3d_point, render_3d_overlay_layer};
use crate::render_axes::apply_line_dash;
use crate::scale::{format_tick_value, generate_ticks, nice_tick_step, Domain};
use crate::theme::{rgba, ChartTheme};
use krui_style::Color;
use krui_ui_types::{
    apply_color_alpha, BatchSegment, CanvasContext2D, CanvasGradient, CanvasTextAlign, Size,
};

/// Renders the dynamic 3-wall axis cube, Z-buffered 3D scene raster, non-occluded ticks, colorbar, and triad.
pub fn render_3d_data_layer(
    ctx: &mut CanvasContext2D,
    spec: &Chart3dSpec,
    dataset: &Chart3dDataset,
    camera: &Camera3d,
    size: Size,
    theme: &ChartTheme,
) {
    let mut scratch = RasterBuffer3d::default();
    render_3d_data_layer_with_buffer(ctx, spec, dataset, camera, size, theme, &mut scratch);
}

pub(crate) fn render_3d_data_layer_with_buffer(
    ctx: &mut CanvasContext2D,
    spec: &Chart3dSpec,
    dataset: &Chart3dDataset,
    camera: &Camera3d,
    size: Size,
    theme: &ChartTheme,
    raster: &mut RasterBuffer3d,
) {
    fill_studio_backdrop(ctx, size, theme);
    let meta = compute_axis_3d_meta(spec, dataset);
    draw_3d_axis_cube_back_walls(ctx, camera, size, theme);

    crate::render_3d_scene::rasterize_3d_scene(raster, spec, dataset, meta.y_bounds, camera, size);
    if let Some(img) = raster.to_decoded_image() {
        ctx.draw_image(img, 0.0, 0.0, size.width, size.height);
    }

    let mut texts = Vec::with_capacity(28);
    draw_3d_front_axes_and_ticks(ctx, spec, &meta, camera, size, theme, &mut texts);
    draw_colormap_bar(ctx, spec, meta.y_bounds, size, theme, &mut texts);
    draw_orientation_triad(ctx, camera, size, theme, &mut texts);
    flush_deferred_texts(ctx, &texts);
}

/// Renders front 3D axis ticks/titles, ColorBar legend, orientation triad, and active hover guides.
pub fn render_3d_chrome_and_overlay(
    ctx: &mut CanvasContext2D,
    spec: &Chart3dSpec,
    dataset: &Chart3dDataset,
    hit: Option<&Hit3d>,
    cam: &Camera3d,
    size: Size,
    theme: &ChartTheme,
) {
    let meta = compute_axis_3d_meta(spec, dataset);
    render_3d_chrome_with_meta(ctx, spec, &meta, hit, cam, size, theme);
}

pub(crate) fn render_3d_chrome_with_meta(
    ctx: &mut CanvasContext2D,
    spec: &Chart3dSpec,
    meta: &Axis3dMeta,
    hit: Option<&Hit3d>,
    cam: &Camera3d,
    size: Size,
    theme: &ChartTheme,
) {
    let mut texts = Vec::with_capacity(28);
    draw_3d_front_axes_and_ticks(ctx, spec, meta, cam, size, theme, &mut texts);
    draw_colormap_bar(ctx, spec, meta.y_bounds, size, theme, &mut texts);
    draw_orientation_triad(ctx, cam, size, theme, &mut texts);
    render_3d_overlay_layer(ctx, hit, cam, size, theme);
    flush_deferred_texts(ctx, &texts);
}

fn fill_studio_backdrop(ctx: &mut CanvasContext2D, size: Size, theme: &ChartTheme) {
    let cx = size.width * 0.46;
    let cy = size.height * 0.46;
    let radius = size.width.hypot(size.height) * 0.58;
    let mut grad = CanvasGradient::radial(cx, cy, 12.0, cx, cy, radius.max(32.0));
    if theme.is_dark {
        grad.add_stop(0.0, rgba(0x14, 0x1d, 0x33, 255));
        grad.add_stop(0.55, rgba(0x0c, 0x12, 0x22, 255));
        grad.add_stop(1.0, theme.surface.background);
    } else {
        grad.add_stop(0.0, rgba(0xff, 0xff, 0xff, 255));
        grad.add_stop(1.0, rgba(0xee, 0xf2, 0xf7, 255));
    }
    ctx.fill_rect_gradient(0.0, 0.0, size.width, size.height, 0.0, grad);
}

fn draw_3d_axis_cube_back_walls(
    ctx: &mut CanvasContext2D,
    cam: &Camera3d,
    size: Size,
    theme: &ChartTheme,
) {
    let (bx, bz) = cam.back_wall_signs();
    fill_back_wall_planes(ctx, (bx, bz), cam, size, theme);
    stroke_back_wall_grids(ctx, (bx, bz), cam, size, theme);
    stroke_back_wall_frame(ctx, (bx, bz), cam, size, theme);
}

fn fill_back_wall_planes(
    ctx: &mut CanvasContext2D,
    (bx, bz): (f32, f32),
    cam: &Camera3d,
    size: Size,
    theme: &ChartTheme,
) {
    let wall_base = if theme.is_dark {
        rgba(0x94, 0xa3, 0xb8, 255)
    } else {
        rgba(0x47, 0x55, 0x69, 255)
    };
    let planes: [([[f32; 3]; 4], f32); 3] = [
        (
            [
                [-0.5, 0.0, -0.5],
                [0.5, 0.0, -0.5],
                [0.5, 0.0, 0.5],
                [-0.5, 0.0, 0.5],
            ],
            0.065,
        ),
        (
            [
                [bx, 0.0, -0.5],
                [bx, 0.85, -0.5],
                [bx, 0.85, 0.5],
                [bx, 0.0, 0.5],
            ],
            0.042,
        ),
        (
            [
                [-0.5, 0.0, bz],
                [0.5, 0.0, bz],
                [0.5, 0.85, bz],
                [-0.5, 0.85, bz],
            ],
            0.052,
        ),
    ];
    for (quad, alpha) in planes {
        fill_wall_quad(ctx, quad, apply_color_alpha(wall_base, alpha), cam, size);
    }
}

fn stroke_back_wall_grids(
    ctx: &mut CanvasContext2D,
    (bx, bz): (f32, f32),
    cam: &Camera3d,
    size: Size,
    theme: &ChartTheme,
) {
    let grid_col = apply_color_alpha(theme.axis.grid, 0.65);
    let mut grid_segs = Vec::with_capacity(24);
    for i in 1..4 {
        let t = -0.5 + (i as f32) * 0.25;
        let hy = (i as f32) * 0.25 * 0.85;
        for (a, b) in [
            ([t, 0.0, -0.5], [t, 0.0, 0.5]),
            ([-0.5, 0.0, t], [0.5, 0.0, t]),
            ([bx, 0.0, t], [bx, 0.85, t]),
            ([bx, hy, -0.5], [bx, hy, 0.5]),
            ([t, 0.0, bz], [t, 0.85, bz]),
            ([-0.5, hy, bz], [0.5, hy, bz]),
        ] {
            push_seg3(&mut grid_segs, cam, size, a, b, grid_col);
        }
    }
    apply_line_dash(ctx, crate::ids::LineDash::Dotted);
    ctx.stroke_segments_batch(grid_segs, 1.0);
    ctx.set_line_dash(&[]);
}

fn stroke_back_wall_frame(
    ctx: &mut CanvasContext2D,
    (bx, bz): (f32, f32),
    cam: &Camera3d,
    size: Size,
    theme: &ChartTheme,
) {
    let frame_col = apply_color_alpha(theme.axis.line, 0.85);
    let mut frame = Vec::with_capacity(9);
    let edges = [
        ([-0.5, 0.0, -bz], [0.5, 0.0, -bz]),
        ([-bx, 0.0, -0.5], [-bx, 0.0, 0.5]),
        ([-0.5, 0.0, bz], [0.5, 0.0, bz]),
        ([bx, 0.0, -0.5], [bx, 0.0, 0.5]),
        ([-0.5, 0.85, bz], [0.5, 0.85, bz]),
        ([bx, 0.85, -0.5], [bx, 0.85, 0.5]),
        ([bx, 0.0, bz], [bx, 0.85, bz]),
        ([bx, 0.0, -bz], [bx, 0.85, -bz]),
        ([-bx, 0.0, bz], [-bx, 0.85, bz]),
    ];
    for (a, b) in edges {
        push_seg3(&mut frame, cam, size, a, b, frame_col);
    }
    ctx.stroke_segments_batch(frame, 1.2);
}

fn fill_wall_quad(
    ctx: &mut CanvasContext2D,
    corners: [[f32; 3]; 4],
    fill: Color,
    cam: &Camera3d,
    size: Size,
) {
    let mut pts = [[0.0_f32; 2]; 4];
    for (i, c) in corners.into_iter().enumerate() {
        let Some((p, _)) = cam.project(c, size) else {
            return;
        };
        pts[i] = p;
    }
    ctx.begin_path();
    ctx.move_to(pts[0][0], pts[0][1]);
    ctx.line_to(pts[1][0], pts[1][1]);
    ctx.line_to(pts[2][0], pts[2][1]);
    ctx.line_to(pts[3][0], pts[3][1]);
    ctx.close_path();
    ctx.fill_path(fill);
}

fn draw_3d_front_axes_and_ticks(
    ctx: &mut CanvasContext2D,
    spec: &Chart3dSpec,
    meta: &Axis3dMeta,
    cam: &Camera3d,
    size: Size,
    theme: &ChartTheme,
    texts: &mut Vec<DeferredText3d>,
) {
    let (bx, bz) = cam.back_wall_signs();
    let origin_y_label =
        draw_y_left_ticks(ctx, spec, meta.y_bounds, (bx, bz), cam, size, theme, texts);
    let floor_text_start = texts.len();
    draw_floor_axis_ticks(
        ctx,
        &meta.x_ticks,
        true,
        (bx, bz),
        &spec.x_title,
        cam,
        size,
        theme,
        texts,
    );
    draw_floor_axis_ticks(
        ctx,
        &meta.z_ticks,
        false,
        (bx, bz),
        &spec.z_title,
        cam,
        size,
        theme,
        texts,
    );
    if let Some([yx, yy]) = origin_y_label {
        let mut idx = floor_text_start;
        while idx < texts.len() {
            let t = &texts[idx];
            if t.weight < 650 && (t.x - yx).abs() < 26.0 && (t.y - yy).abs() < 12.0 {
                texts.remove(idx);
            } else {
                idx += 1;
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Unified X/Z axis tick drawer sharing precomputed ticks, camera, and deferred text list"
)]
fn draw_floor_axis_ticks(
    ctx: &mut CanvasContext2D,
    ticks: &[(f32, String)],
    is_x: bool,
    (bx, bz): (f32, f32),
    title: &str,
    cam: &Camera3d,
    size: Size,
    theme: &ChartTheme,
    texts: &mut Vec<DeferredText3d>,
) {
    let (inner, outer) = if is_x {
        ([0.0, 0.0, bz], [0.0, 0.0, -bz])
    } else {
        ([bx, 0.0, 0.0], [-bx, 0.0, 0.0])
    };
    let out = outward_2d(cam, size, inner, outer, [0.0, 1.0]);
    let mut segs = Vec::with_capacity(ticks.len());
    let align = align_from_outward(out[0]);
    let max_chars = ticks
        .iter()
        .map(|(_, s)| s.chars().count())
        .max()
        .unwrap_or(4);
    for (w_pos, lbl) in ticks {
        let world = if is_x {
            [*w_pos, 0.0, -bz]
        } else {
            [-bx, 0.0, *w_pos]
        };
        let Some((p0, _)) = cam.project(world, size) else {
            continue;
        };
        segs.push(BatchSegment {
            x1: p0[0],
            y1: p0[1],
            x2: p0[0] + out[0] * 5.0,
            y2: p0[1] + out[1] * 5.0,
            color: theme.axis.line,
        });
        DeferredText3d::push(
            texts,
            lbl,
            (p0[0] + out[0] * 11.0, p0[1] + out[1] * 11.0 - 4.0),
            (9.5, 500),
            theme.axis.label,
            align,
        );
    }
    ctx.stroke_segments_batch(segs, 1.0);
    if let Some((mid, _)) = cam.project(outer, size) {
        let tick_w = (max_chars as f32 * 5.8 + 4.0).clamp(24.0, 52.0);
        let tx = if out[0].abs() > 0.35 {
            mid[0] + out[0] * 13.0 + out[0].signum() * (tick_w + 16.0)
        } else {
            mid[0] + out[0] * 32.0
        }
        .clamp(12.0, (size.width - 88.0).max(16.0));
        let title_y = (mid[1] + out[1] * 26.0 - 4.0).clamp(14.0, size.height - 14.0);
        DeferredText3d::push(
            texts,
            title,
            (tx, title_y),
            (10.5, 700),
            theme.surface.foreground,
            align,
        );
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Passes Y bounds, back wall corner signs, camera, theme, and deferred text list"
)]
fn draw_y_left_ticks(
    ctx: &mut CanvasContext2D,
    spec: &Chart3dSpec,
    (v_min, v_max): (f64, f64),
    (bx, bz): (f32, f32),
    cam: &Camera3d,
    size: Size,
    theme: &ChartTheme,
    texts: &mut Vec<DeferredText3d>,
) -> Option<[f32; 2]> {
    let candidates = [[-bx, bz], [bx, -bz], [bx, bz], [-bx, -bz]];
    let mut corner = [bx, -bz];
    let mut min_x = f32::INFINITY;
    for [cx, cz] in candidates {
        if let Some((p, _)) = cam.project([cx, 0.42, cz], size) {
            if p[0] < min_x {
                min_x = p[0];
                corner = [cx, cz];
            }
        }
    }
    let dom = Domain::normalized(v_min, v_max);
    let y_ticks = generate_ticks(dom, ScaleKind::Linear, 5);
    let step = nice_tick_step(dom, 5);
    let span = (v_max - v_min).max(1e-9);
    let mut segs = Vec::with_capacity(y_ticks.len() + 1);
    if let (Some((b, _)), Some((t, _))) = (
        cam.project([corner[0], 0.0, corner[1]], size),
        cam.project([corner[0], 0.85, corner[1]], size),
    ) {
        segs.push(BatchSegment {
            x1: b[0],
            y1: b[1],
            x2: t[0],
            y2: t[1],
            color: theme.axis.line,
        });
        DeferredText3d::push(
            texts,
            &spec.y_title,
            ((t[0] - 8.0).max(14.0), (t[1] - 18.0).max(8.0)),
            (10.5, 700),
            theme.surface.foreground,
            CanvasTextAlign::Right,
        );
    }
    let mut origin_y_label = None;
    for &yv in &y_ticks {
        let ny = ((yv - v_min) / span).clamp(0.0, 1.0) as f32 * 0.85;
        let Some((p, _)) = cam.project([corner[0], ny, corner[1]], size) else {
            continue;
        };
        segs.push(BatchSegment {
            x1: p[0],
            y1: p[1],
            x2: p[0] - 5.0,
            y2: p[1],
            color: theme.axis.line,
        });
        let pos = (p[0] - 8.0, p[1] - 5.0);
        if ny <= 0.05 && origin_y_label.is_none() {
            origin_y_label = Some([pos.0, pos.1]);
        }
        DeferredText3d::push(
            texts,
            format_tick_value(yv, step, ScaleKind::Linear),
            pos,
            (9.5, 500),
            theme.axis.label,
            CanvasTextAlign::Right,
        );
    }
    ctx.stroke_segments_batch(segs, 1.1);
    origin_y_label
}

fn outward_2d(
    cam: &Camera3d,
    size: Size,
    inner: [f32; 3],
    outer: [f32; 3],
    fallback: [f32; 2],
) -> [f32; 2] {
    let (Some((pi, _)), Some((po, _))) = (cam.project(inner, size), cam.project(outer, size))
    else {
        return fallback;
    };
    let (dx, dy) = (po[0] - pi[0], po[1] - pi[1]);
    let len = dx.hypot(dy);
    if len <= 1e-4 {
        fallback
    } else {
        [dx / len, dy / len]
    }
}

fn align_from_outward(ox: f32) -> CanvasTextAlign {
    if ox > 0.35 {
        CanvasTextAlign::Left
    } else if ox < -0.35 {
        CanvasTextAlign::Right
    } else {
        CanvasTextAlign::Center
    }
}

fn push_seg3(
    out: &mut Vec<BatchSegment>,
    cam: &Camera3d,
    size: Size,
    a: [f32; 3],
    b: [f32; 3],
    color: Color,
) {
    if let (Some((pa, _)), Some((pb, _))) = (cam.project(a, size), cam.project(b, size)) {
        out.push(BatchSegment {
            x1: pa[0],
            y1: pa[1],
            x2: pb[0],
            y2: pb[1],
            color,
        });
    }
}
