//! Fast-path direct vertex tessellation for batched 2D `<canvas>` chart primitives (`wgpu`).

use crate::tessellate::vertex::{apply_opacity, push_colored_quad, tx_scale, GpuVertex};
use crate::tessellate_batch_aa::{aa_stroke_profile, emit_aa_phys_segment, emit_aa_polyline_run};
use krui_core::{
    BatchRect, BatchSegment, CanvasCommand, CanvasGradient, CanvasLineCap, CanvasStrokePaint,
};
use krui_style::Affine2;
use lyon_tessellation::VertexBuffers;

/// Tessellates batched canvas commands directly without `lyon` overhead; returns `true` if handled.
pub(crate) fn tessellate_canvas_batch_cmd(
    cmd: &CanvasCommand,
    phys_tx: Affine2,
    opacity: f32,
    vp: (f32, f32),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) -> bool {
    match cmd {
        CanvasCommand::FillRectsBatch { rects } => {
            tessellate_fill_rects_batch(rects, phys_tx, opacity, vp, mesh);
            true
        }
        CanvasCommand::StrokeSegmentsBatch {
            segments,
            line_width,
            line_cap,
        } => {
            tessellate_segments_batch(
                segments,
                *line_width,
                *line_cap,
                BatchStrokeEnv {
                    phys_tx,
                    opacity,
                    vp,
                },
                mesh,
            );
            true
        }
        CanvasCommand::StrokePolyline {
            points,
            line_width,
            line_cap,
            paint,
            dash,
            dash_offset,
            ..
        } => {
            tessellate_polyline_stroke(
                points,
                (*line_width, *line_cap),
                paint,
                (dash, *dash_offset),
                (phys_tx, opacity, vp),
                mesh,
            );
            true
        }
        CanvasCommand::DrawMarkersBatch { shape, markers } => {
            crate::tessellate_batch_markers::tessellate_markers_batch(
                *shape, markers, phys_tx, opacity, vp, mesh,
            );
            true
        }
        CanvasCommand::FillRect {
            x,
            y,
            w,
            h,
            radius,
            color,
        } if *radius <= 0.05 || (*radius * tx_scale(phys_tx)) <= 0.05 => {
            emit_transformed_solid_rect((*x, *y, *w, *h), *color, phys_tx, opacity, vp, mesh);
            true
        }
        _ => false,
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
    if w <= 0.0 || h <= 0.0 || color.a == 0 {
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
    push_colored_quad(
        mesh,
        [[p0.0, p0.1], [p1.0, p1.1], [p2.0, p2.1], [p3.0, p3.1]],
        [col; 4],
        vp,
    );
}

fn tessellate_fill_rects_batch(
    rects: &[BatchRect],
    phys_tx: Affine2,
    opacity: f32,
    vp: (f32, f32),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    for r in rects {
        emit_transformed_solid_rect((r.x, r.y, r.w, r.h), r.color, phys_tx, opacity, vp, mesh);
    }
}

#[derive(Clone, Copy)]
struct BatchStrokeEnv {
    phys_tx: Affine2,
    opacity: f32,
    vp: (f32, f32),
}

fn tessellate_segments_batch(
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

fn tessellate_polyline_stroke(
    points: &[[f32; 2]],
    (line_width, line_cap): (f32, CanvasLineCap),
    paint: &CanvasStrokePaint,
    (dash, dash_offset): (&[f32], f32),
    (phys_tx, opacity, vp): (Affine2, f32, (f32, f32)),
    mesh: &mut VertexBuffers<GpuVertex, u32>,
) {
    if points.len() < 2 {
        return;
    }
    let scale = tx_scale(phys_tx);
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
                phys_tx,
                opacity: opacity * alpha_scale,
                vp,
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
    let hard_split_t = find_hard_stop_t(grad);
    let mut sub_pts: Vec<[f32; 2]> = Vec::with_capacity(run.len());
    let mut sub_cols: Vec<[f32; 4]> = Vec::with_capacity(run.len());
    let tp = |p: [f32; 2]| {
        let q = phys_tx.transform_point(p[0], p[1]);
        [q.0, q.1]
    };
    sub_pts.push(tp(run[0]));
    sub_cols.push(apply_opacity(
        grad.sample(run[0][0], run[0][1]),
        eff_opacity,
    ));

    let last_seg = run.len() - 2;
    for i in 0..=last_seg {
        let (a, b) = (run[i], run[i + 1]);
        if let Some((t_split, ta, tb)) = hard_split_t.and_then(|ts| {
            let ta = eval_linear_t(grad, a[0], a[1])?;
            let tb = eval_linear_t(grad, b[0], b[1])?;
            ((ta - ts) * (tb - ts) < 0.0 && (tb - ta).abs() > 1e-6).then_some((ts, ta, tb))
        }) {
            let u = ((t_split - ta) / (tb - ta)).clamp(0.0, 1.0);
            let mid = [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u];
            let eps = 1e-4_f32;
            let pm = tp(mid);
            sub_pts.push(pm);
            sub_cols.push(sample_grad_bias(grad, mid, ta, t_split - eps, eff_opacity));
            emit_aa_polyline_run(mesh, &sub_pts, &sub_cols, (core_half, feather, extend), vp);
            sub_pts.clear();
            sub_cols.clear();
            sub_pts.push(pm);
            sub_cols.push(sample_grad_bias(grad, mid, tb, t_split + eps, eff_opacity));
            sub_pts.push(tp(b));
            sub_cols.push(apply_opacity(grad.sample(b[0], b[1]), eff_opacity));
        } else {
            sub_pts.push(tp(b));
            sub_cols.push(apply_opacity(grad.sample(b[0], b[1]), eff_opacity));
        }
    }
    emit_aa_polyline_run(mesh, &sub_pts, &sub_cols, (core_half, feather, extend), vp);
}

fn find_hard_stop_t(grad: &CanvasGradient) -> Option<f32> {
    let stops = grad.stops();
    stops
        .windows(2)
        .find(|w| (w[1].offset - w[0].offset).abs() <= 0.002 && w[0].color != w[1].color)
        .map(|w| 0.5 * (w[0].offset + w[1].offset))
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

fn split_dashed_polyline(points: &[[f32; 2]], dash: &[f32], offset: f32) -> Vec<Vec<[f32; 2]>> {
    let valid_dash: Vec<f32> = dash
        .iter()
        .copied()
        .map(|d| if d.is_finite() && d > 0.0 { d } else { 0.0 })
        .collect();
    let cycle: f32 = valid_dash.iter().copied().sum();
    if !(cycle.is_finite() && cycle > 1e-4) {
        return vec![points.to_vec()];
    }
    let mut out = Vec::new();
    let mut cur: Vec<[f32; 2]> = Vec::new();
    let mut dist_in_cycle = if offset.is_finite() {
        offset.rem_euclid(cycle)
    } else {
        0.0
    };
    for seg in points.windows(2) {
        advance_dashed_segment(
            (seg[0], seg[1]),
            (&valid_dash, cycle),
            &mut dist_in_cycle,
            &mut cur,
            &mut out,
        );
    }
    if cur.len() >= 2 {
        out.push(cur);
    }
    out
}

fn dash_phase(dash: &[f32], mut dist: f32) -> (usize, bool, f32) {
    for (i, &len) in dash.iter().enumerate() {
        let seg_len = len.max(0.0);
        if dist < seg_len || i + 1 == dash.len() {
            return (i, i % 2 == 0, (seg_len - dist).max(1e-4));
        }
        dist -= seg_len;
    }
    (0, true, 1e6)
}

fn advance_dashed_segment(
    (a, b): ([f32; 2], [f32; 2]),
    (dash, cycle): (&[f32], f32),
    dist_in_cycle: &mut f32,
    cur: &mut Vec<[f32; 2]>,
    out: &mut Vec<Vec<[f32; 2]>>,
) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let seg_len = dx.hypot(dy);
    if !(seg_len.is_finite() && seg_len > 1e-4) || !(cycle.is_finite() && cycle > 1e-4) {
        return;
    }
    let mut t = 0.0_f32;
    let mut steps = 0_usize;
    while t < seg_len - 1e-4 && steps < 4096 {
        steps += 1;
        let (_idx, draw_on, rem) = dash_phase(dash, *dist_in_cycle);
        let adv = (seg_len - t).min(rem);
        let p0 = [a[0] + dx * (t / seg_len), a[1] + dy * (t / seg_len)];
        let p1 = [
            a[0] + dx * ((t + adv) / seg_len),
            a[1] + dy * ((t + adv) / seg_len),
        ];
        if draw_on {
            if cur.is_empty() {
                cur.push(p0);
            }
            cur.push(p1);
        } else if cur.len() >= 2 {
            out.push(std::mem::take(cur));
        } else {
            cur.clear();
        }
        t += adv;
        *dist_in_cycle = (*dist_in_cycle + adv) % cycle;
    }
}

#[cfg(test)]
mod tests {
    use super::sample_grad_bias;
    use krui_core::{CanvasGradient, CanvasGradientStop};
    use krui_style::Color;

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
    }
}
