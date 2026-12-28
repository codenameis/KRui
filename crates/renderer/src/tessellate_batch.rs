//! Fast-path direct vertex tessellation for batched 2D `<canvas>` chart primitives (`wgpu`).

mod dash;
use self::dash::split_dashed_polyline;

use crate::tessellate_batch_aa::{
    EndCapKind, aa_stroke_profile, emit_aa_phys_segment, emit_aa_polyline_run,
    emit_aa_polyline_run_caps,
};
use crate::tessellate_vertex::{GpuVertex, apply_opacity, push_colored_quad, tx_scale};
use krui_style::Affine2;
use krui_ui_types::{BatchRect, BatchSegment, CanvasGradient, CanvasLineCap, CanvasStrokePaint};
use lyon_tessellation::VertexBuffers;

/// Fast-path tessellation for solid axis-aligned rectangles; returns `true` if handled.
pub(crate) fn try_tessellate_solid_rect(
    rect: (f32, f32, f32, f32),
    radius: f32,
    color: krui_style::Color,
    env: BatchStrokeEnv,
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) -> bool {
    if radius <= 0.05 || (radius * tx_scale(env.phys_tx)) <= 0.05 {
        emit_transformed_solid_rect(rect, color, env.phys_tx, env.opacity, env.vp, mesh);
        true
    } else {
        false
    }
}

fn emit_transformed_solid_rect(
    (x, y, w, h): (f32, f32, f32, f32),
    color: krui_style::Color,
    phys_tx: Affine2,
    opacity: f32,
    vp: (f32, f32),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    if !(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite())
        || w <= 0.0
        || h <= 0.0
        || color.a == 0
    {
        return;
    }
    let col = apply_opacity(color, opacity);
    if col[3] <= 0.0 {
        return;
    }
    let p0 = phys_tx.transform_point(x, y);
    let p1 = phys_tx.transform_point(x + w, y);
    let p2 = phys_tx.transform_point(x + w, y + h);
    let p3 = phys_tx.transform_point(x, y + h);
    if ![p0, p1, p2, p3]
        .iter()
        .all(|p| p.0.is_finite() && p.1.is_finite())
    {
        return;
    }
    push_colored_quad(
        mesh,
        [[p0.0, p0.1], [p1.0, p1.1], [p2.0, p2.1], [p3.0, p3.1]],
        [col; 4],
        vp,
    );
}

pub(crate) fn tessellate_fill_rects_batch(
    rects: &[BatchRect],
    env: BatchStrokeEnv,
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    for r in rects {
        emit_transformed_solid_rect(
            (r.x, r.y, r.w, r.h),
            r.color,
            env.phys_tx,
            env.opacity,
            env.vp,
            mesh,
        );
    }
}

#[derive(Clone, Copy)]
pub(crate) struct BatchStrokeEnv {
    pub(crate) phys_tx: Affine2,
    pub(crate) opacity: f32,
    pub(crate) vp: (f32, f32),
}

impl BatchStrokeEnv {
    pub(crate) const fn new(phys_tx: Affine2, opacity: f32, vp: (f32, f32)) -> Self {
        Self {
            phys_tx,
            opacity,
            vp,
        }
    }
}

pub(crate) fn tessellate_segments_batch(
    segments: &[BatchSegment],
    line_width: f32,
    line_cap: CanvasLineCap,
    env: BatchStrokeEnv,
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    let BatchStrokeEnv {
        phys_tx,
        opacity,
        vp,
    } = env;
    let scale = tx_scale(phys_tx);
    let extend = line_cap != CanvasLineCap::Butt;
    let (core_half, feather, alpha_scale) = aa_stroke_profile(line_width, scale);
    for s in segments {
        if s.color.a == 0 {
            continue;
        }
        let col = apply_opacity(s.color, opacity * alpha_scale);
        if col[3] <= 0.0 {
            continue;
        }
        let p1 = phys_tx.transform_point(s.x1, s.y1);
        let p2 = phys_tx.transform_point(s.x2, s.y2);
        emit_aa_phys_segment(
            mesh,
            [p1.0, p1.1],
            [p2.0, p2.1],
            (core_half, feather, extend),
            (col, col),
            vp,
        );
    }
}

pub(crate) fn tessellate_polyline_stroke(
    points: &[[f32; 2]],
    (line_width, line_cap): (f32, CanvasLineCap),
    paint: &CanvasStrokePaint,
    (dash, dash_offset): (&[f32], f32),
    env: BatchStrokeEnv,
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    if points.len() < 2 {
        return;
    }
    let scale = tx_scale(env.phys_tx);
    let (core_half, feather, alpha_scale) = aa_stroke_profile(line_width, scale);
    let runs = if dash.is_empty() {
        vec![points.to_vec()]
    } else {
        split_dashed_polyline(points, dash, dash_offset)
    };
    let extend = line_cap != CanvasLineCap::Butt;
    for run in runs {
        emit_polyline_run(
            &run,
            (core_half, feather, extend),
            paint,
            BatchStrokeEnv {
                opacity: env.opacity * alpha_scale,
                ..env
            },
            mesh,
        );
    }
}

fn emit_polyline_run(
    run: &[[f32; 2]],
    (core_half, feather, extend): (f32, f32, bool),
    paint: &CanvasStrokePaint,
    env: BatchStrokeEnv,
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    let BatchStrokeEnv {
        phys_tx,
        opacity: eff_opacity,
        vp,
    } = env;
    if run.len() < 2 || eff_opacity <= 0.0 {
        return;
    }
    match paint {
        CanvasStrokePaint::Solid(color) => {
            let col = apply_opacity(*color, eff_opacity);
            if col[3] <= 0.0 {
                return;
            }
            let pts: Vec<[f32; 2]> = run
                .iter()
                .map(|p| {
                    let t = phys_tx.transform_point(p[0], p[1]);
                    [t.0, t.1]
                })
                .collect();
            let cols = vec![col; pts.len()];
            emit_aa_polyline_run(mesh, &pts, &cols, (core_half, feather, extend), vp);
        }
        CanvasStrokePaint::Gradient(grad) => {
            emit_gradient_polyline_run(run, (core_half, feather, extend), grad, env, mesh);
        }
    }
}

fn emit_gradient_polyline_run(
    run: &[[f32; 2]],
    (core_half, feather, extend): (f32, f32, bool),
    grad: &CanvasGradient,
    env: BatchStrokeEnv,
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    let BatchStrokeEnv {
        phys_tx,
        opacity: eff_opacity,
        vp,
    } = env;
    let hard_splits = collect_hard_stop_ts(grad);
    let mut sub_pts: Vec<[f32; 2]> = Vec::with_capacity(run.len());
    let mut sub_cols: Vec<[f32; 4]> = Vec::with_capacity(run.len());
    let mut is_first_subrun = true;
    let tp = |p: [f32; 2]| {
        let q = phys_tx.transform_point(p[0], p[1]);
        [q.0, q.1]
    };
    sub_pts.push(tp(run[0]));
    sub_cols.push(apply_opacity(
        grad.sample(run[0][0], run[0][1]),
        eff_opacity,
    ));

    let outer_cap = if extend {
        EndCapKind::Square
    } else {
        EndCapKind::Butt
    };
    let last_seg = run.len() - 2;
    for i in 0..=last_seg {
        let (a, b) = (run[i], run[i + 1]);
        let crossings = collect_segment_crossings(grad, a, b, &hard_splits);
        if crossings.is_empty() {
            sub_pts.push(tp(b));
            sub_cols.push(apply_opacity(grad.sample(b[0], b[1]), eff_opacity));
            continue;
        }
        let (ta, tb) = crossings[0].1;
        for (t_split, _) in crossings {
            let u = ((t_split - ta) / (tb - ta)).clamp(0.0, 1.0);
            let mid = [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u];
            let pm = tp(mid);
            sub_pts.push(pm);
            sub_cols.push(sample_grad_bias(grad, mid, ta, t_split, eff_opacity));
            let s_cap = if is_first_subrun {
                outer_cap
            } else {
                EndCapKind::Seam
            };
            emit_aa_polyline_run_caps(
                mesh,
                &sub_pts,
                &sub_cols,
                (core_half, feather, s_cap, EndCapKind::Seam),
                vp,
            );
            is_first_subrun = false;
            sub_pts.clear();
            sub_cols.clear();
            sub_pts.push(pm);
            sub_cols.push(sample_grad_bias(grad, mid, tb, t_split, eff_opacity));
        }
        sub_pts.push(tp(b));
        sub_cols.push(apply_opacity(grad.sample(b[0], b[1]), eff_opacity));
    }
    let s_cap = if is_first_subrun {
        outer_cap
    } else {
        EndCapKind::Seam
    };
    emit_aa_polyline_run_caps(
        mesh,
        &sub_pts,
        &sub_cols,
        (core_half, feather, s_cap, outer_cap),
        vp,
    );
}

fn collect_segment_crossings(
    grad: &CanvasGradient,
    a: [f32; 2],
    b: [f32; 2],
    hard_splits: &[f32],
) -> Vec<(f32, (f32, f32))> {
    if hard_splits.is_empty() {
        return Vec::new();
    }
    let (Some(ta), Some(tb)) = (
        eval_linear_t(grad, a[0], a[1]),
        eval_linear_t(grad, b[0], b[1]),
    ) else {
        return Vec::new();
    };
    if (tb - ta).abs() <= 1e-6 {
        return Vec::new();
    }
    let mut hits: Vec<(f32, (f32, f32))> = hard_splits
        .iter()
        .copied()
        .filter(|&ts| (ta - ts) * (tb - ts) < 0.0)
        .map(|ts| (ts, (ta, tb)))
        .collect();
    if tb >= ta {
        hits.sort_by(|x, y| x.0.total_cmp(&y.0));
    } else {
        hits.sort_by(|x, y| y.0.total_cmp(&x.0));
    }
    hits
}

fn collect_hard_stop_ts(grad: &CanvasGradient) -> Vec<f32> {
    grad.stops()
        .windows(2)
        .filter(|w| (w[1].offset - w[0].offset).abs() <= 0.002 && w[0].color != w[1].color)
        .map(|w| 0.5 * (w[0].offset + w[1].offset))
        .collect()
}

fn eval_linear_t(grad: &CanvasGradient, x: f32, y: f32) -> Option<f32> {
    let CanvasGradient::Linear { x0, y0, x1, y1, .. } = grad else {
        return None;
    };
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len2 = dx * dx + dy * dy;
    (len2 > 1e-6).then_some(((x - x0) * dx + (y - y0) * dy) / len2)
}

fn sample_grad_bias(
    grad: &CanvasGradient,
    pt: [f32; 2],
    side_t: f32,
    split_t: f32,
    eff_opacity: f32,
) -> [f32; 4] {
    let stops = grad.stops();
    if let Some(pair) = stops.windows(2).find(|w| {
        (w[1].offset - w[0].offset).abs() <= 0.002
            && w[0].color != w[1].color
            && (0.5 * (w[0].offset + w[1].offset) - split_t).abs() <= 0.002
    }) {
        let c = if side_t < split_t {
            pair[0].color
        } else {
            pair[1].color
        };
        return apply_opacity(c, eff_opacity);
    }
    let hit = if side_t <= split_t {
        stops
            .iter()
            .find(|s| (s.offset - split_t).abs() <= 0.002)
            .or_else(|| stops.iter().rfind(|s| s.offset <= split_t))
    } else {
        stops
            .iter()
            .rfind(|s| (s.offset - split_t).abs() <= 0.002)
            .or_else(|| stops.iter().find(|s| s.offset >= split_t))
    };
    let c = hit.map_or_else(|| grad.sample(pt[0], pt[1]), |s| s.color);
    apply_opacity(c, eff_opacity)
}

#[cfg(test)]
mod tests {
    use super::sample_grad_bias;
    use krui_style::Color;
    use krui_ui_types::{CanvasGradient, CanvasGradientStop};

    #[test]
    fn sample_grad_bias_picks_adjacent_interior_hard_stops() {
        let grad = CanvasGradient::Linear {
            x0: 0.0,
            y0: 0.0,
            x1: 100.0,
            y1: 0.0,
            stops: vec![
                CanvasGradientStop {
                    offset: 0.0,
                    color: Color::rgb(255, 0, 0),
                },
                CanvasGradientStop {
                    offset: 0.5,
                    color: Color::rgb(0, 255, 0),
                },
                CanvasGradientStop {
                    offset: 0.5,
                    color: Color::rgb(0, 0, 255),
                },
                CanvasGradientStop {
                    offset: 1.0,
                    color: Color::rgb(255, 255, 255),
                },
            ],
        };
        let left = sample_grad_bias(&grad, [50.0, 0.0], 0.49, 0.5, 1.0);
        let right = sample_grad_bias(&grad, [50.0, 0.0], 0.51, 0.5, 1.0);
        assert_eq!(left, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(right, [0.0, 0.0, 1.0, 1.0]);

        let rev_right = sample_grad_bias(&grad, [50.0, 0.0], 0.6, 0.5, 1.0);
        let rev_left = sample_grad_bias(&grad, [50.0, 0.0], 0.4, 0.5, 1.0);
        assert_eq!(rev_right, right);
        assert_eq!(rev_left, left);
    }
}
