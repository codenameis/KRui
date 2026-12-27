//! Commercial 3-stage 3D rendering (`Back Walls` -> `PBR Surface/Bars/Scatter` -> `Single-Batch Front Overlay`).

use crate::chart3d_model::{Camera3d, Chart3dDataset, Chart3dSpec, Hit3d};
use crate::raster3d::RasterBuffer3d;
use crate::render_3d_chrome::{
    compute_axis_3d_meta, draw_colormap_bar, draw_orientation_triad, flush_deferred_texts,
    Axis3dMeta,
};
use crate::render_3d_pick::render_3d_overlay_layer;
pub(crate) use crate::render_3d_pick::{
    pick_3d_from_buffer_with_bounds, pick_3d_point_with_bounds,
};
use crate::theme::{rgba, ChartTheme};
use krui_style::Color;
use krui_ui_types::{apply_color_alpha, BatchSegment, CanvasContext2D, CanvasGradient, Size};

#[derive(Clone, Copy)]
pub(crate) struct Chart3dView<'a> {
    pub(crate) cam: &'a Camera3d,
    pub(crate) size: Size,
    pub(crate) theme: &'a ChartTheme,
}

pub(crate) fn render_3d_data_layer_with_buffer(
    ctx: &mut CanvasContext2D,
    spec: &Chart3dSpec,
    dataset: &Chart3dDataset,
    view: Chart3dView<'_>,
    raster: &mut RasterBuffer3d,
    scene_rev: u64,
) {
    let Chart3dView {
        cam: camera,
        size,
        theme,
    } = view;
    fill_studio_backdrop(ctx, size, theme);
    let meta = compute_axis_3d_meta(spec, dataset);
    draw_3d_axis_cube_back_walls(ctx, camera, size, theme);

    crate::render_3d_scene::rasterize_3d_scene(raster, spec, dataset, meta.y_bounds, camera, size);
    raster.state_key = Some(crate::raster3d::raster_state_key(scene_rev, camera, size));
    if let Some(img) = raster.resolve_decoded_image() {
        ctx.draw_image(img, 0.0, 0.0, size.width, size.height);
    }
}

pub(crate) fn render_3d_chrome_with_meta(
    ctx: &mut CanvasContext2D,
    spec: &Chart3dSpec,
    meta: &Axis3dMeta,
    hit: Option<&Hit3d>,
    view: Chart3dView<'_>,
) {
    let Chart3dView { cam, size, theme } = view;
    let mut texts = Vec::with_capacity(28);
    draw_3d_front_axes_and_ticks(ctx, spec, meta, view, &mut texts);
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
    ctx.fill_rect_gradient(
        krui_ui_types::LayoutRect {
            x: 0.0,
            y: 0.0,
            width: size.width,
            height: size.height,
        },
        0.0,
        grad,
    );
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
    crate::render_axes::stroke_dashed_segments(ctx, &grid_segs, 1.0, &[2.0, 3.0]);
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

mod axes_chrome;
use self::axes_chrome::draw_3d_front_axes_and_ticks;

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
