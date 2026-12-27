//! Front-facing 3D axis spines, tick marks, labels, and outward alignment helpers.

use super::Chart3dView;
use crate::chart3d_model::{Camera3d, Chart3dSpec};
use crate::ids::ScaleKind;
use crate::render_3d_chrome::{Axis3dMeta, DeferredText3d};
use crate::scale::{format_tick_value, generate_ticks, nice_tick_step, Domain};
use krui_ui_types::{BatchSegment, CanvasContext2D, CanvasTextAlign, Size};

pub(super) fn draw_3d_front_axes_and_ticks(
    ctx: &mut CanvasContext2D,
    spec: &Chart3dSpec,
    meta: &Axis3dMeta,
    view: Chart3dView<'_>,
    texts: &mut Vec<DeferredText3d>,
) {
    let Chart3dView { cam, .. } = view;
    let (bx, bz) = cam.back_wall_signs();
    let origin_y_label = draw_y_left_ticks(
        ctx,
        spec,
        &AxisTick3dCtx {
            y_bounds: meta.y_bounds,
            back_signs: (bx, bz),
            view,
        },
        texts,
    );
    let floor_text_start = texts.len();
    draw_floor_axis_ticks(
        ctx,
        &meta.x_ticks,
        FloorAxisSpec {
            is_x: true,
            back_signs: (bx, bz),
            title: &spec.x_title,
        },
        view,
        texts,
    );
    draw_floor_axis_ticks(
        ctx,
        &meta.z_ticks,
        FloorAxisSpec {
            is_x: false,
            back_signs: (bx, bz),
            title: &spec.z_title,
        },
        view,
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

struct FloorAxisSpec<'a> {
    is_x: bool,
    back_signs: (f32, f32),
    title: &'a str,
}

struct AxisTick3dCtx<'a> {
    y_bounds: (f64, f64),
    back_signs: (f32, f32),
    view: Chart3dView<'a>,
}

fn draw_floor_axis_ticks(
    ctx: &mut CanvasContext2D,
    ticks: &[(f32, String)],
    axis: FloorAxisSpec<'_>,
    view: Chart3dView<'_>,
    texts: &mut Vec<DeferredText3d>,
) {
    let FloorAxisSpec {
        is_x,
        back_signs: (bx, bz),
        title,
    } = axis;
    let Chart3dView { cam, size, theme } = view;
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
        let title_y = (mid[1] + out[1] * 26.0 - 4.0).clamp(14.0, (size.height - 14.0).max(14.0));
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

fn draw_y_left_ticks(
    ctx: &mut CanvasContext2D,
    spec: &Chart3dSpec,
    tick_ctx: &AxisTick3dCtx<'_>,
    texts: &mut Vec<DeferredText3d>,
) -> Option<[f32; 2]> {
    let AxisTick3dCtx {
        y_bounds: (v_min, v_max),
        back_signs: (bx, bz),
        view: Chart3dView { cam, size, theme },
    } = *tick_ctx;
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
