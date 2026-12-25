//! O(log N) viewport binary-search culling, pixel-bucket LOD merging, and curve expansion.

use crate::data::OhlcColumns;
use crate::ids::CandleKind;
use crate::scale::{PixelRange, Scale};
use crate::scratch::{MergedOhlc, RenderScratch};
use std::ops::Range;

/// Returns the visible slice range `start..end` for sorted X values using `slice::partition_point`,
/// padded by 1 neighbor on each side so lines & bars never clip artificially at plot borders.
pub fn visible_index_range(xs: &[f64], min_x: f64, max_x: f64) -> Range<usize> {
    if xs.is_empty() || !min_x.is_finite() || !max_x.is_finite() {
        return 0..0;
    }
    let lo = min_x.min(max_x);
    let hi = min_x.max(max_x);
    let has_non_finite = xs.first().is_some_and(|v| !v.is_finite())
        || xs.last().is_some_and(|v| !v.is_finite())
        || xs.get(xs.len() / 2).is_some_and(|v| !v.is_finite())
        || xs
            .windows(2)
            .any(|w| !(w[0].is_finite() && w[1].is_finite() && w[0] <= w[1]));
    if has_non_finite {
        let mut first = None;
        let mut last = 0_usize;
        for (i, &v) in xs.iter().enumerate() {
            if v.is_finite() && v >= lo && v <= hi {
                if first.is_none() {
                    first = Some(i);
                }
                last = i;
            }
        }
        return match first {
            Some(f) => f.saturating_sub(1)..last.saturating_add(2).min(xs.len()),
            None => 0..0,
        };
    }
    let start = xs.partition_point(|&v| v < lo).saturating_sub(1);
    let end = xs
        .partition_point(|&v| v <= hi)
        .saturating_add(1)
        .min(xs.len());
    start..end.max(start)
}

/// Projects `(xs, ys)` within `vis` directly into `scratch.points` split into finite `poly_runs`,
/// using pixel-column Min-Max decimation when density exceeds horizontal pixel resolution.
pub fn decimate_xy_to_scratch(
    xs: &[f64],
    ys: &[f64],
    vis: Range<usize>,
    (x_scale, x_range): (Scale, PixelRange),
    (y_scale, y_range): (Scale, PixelRange),
    scratch: &mut RenderScratch,
) {
    scratch.clear_points_and_runs();
    let plot_w = x_range.span().abs().max(1.0);
    let count = vis.len();
    let dense_threshold = (plot_w * 2.0).max(400.0) as usize;
    if count <= dense_threshold {
        project_exact_xy_runs(xs, ys, vis, (x_scale, x_range), (y_scale, y_range), scratch);
        return;
    }
    let buckets = (plot_w as usize).clamp(64, 4096);
    let mut active: Option<MinMaxBucket> = None;
    let mut run_start = scratch.points.len();
    let mut prev_bucket = usize::MAX;
    for idx in vis {
        let (Some(&x), Some(&y)) = (xs.get(idx), ys.get(idx)) else {
            continue;
        };
        if !x.is_finite() || !y.is_finite() {
            flush_minmax_bucket(active.take(), scratch);
            close_poly_run(scratch, &mut run_start);
            prev_bucket = usize::MAX;
            continue;
        }
        let px = x_scale.to_px(x, x_range);
        let py = y_scale.to_px(y, y_range);
        let norm = ((px - x_range.start) / plot_w).clamp(0.0, 0.9999);
        let b = (norm * buckets as f32) as usize;
        if b != prev_bucket {
            flush_minmax_bucket(active.take(), scratch);
            prev_bucket = b;
            active = Some(MinMaxBucket::new(px, py));
        } else if let Some(ref mut cur) = active {
            cur.push(px, py);
        }
    }
    flush_minmax_bucket(active, scratch);
    close_poly_run(scratch, &mut run_start);
}

struct MinMaxBucket {
    first: [f32; 2],
    min_y: [f32; 2],
    max_y: [f32; 2],
    last: [f32; 2],
}

impl MinMaxBucket {
    fn new(px: f32, py: f32) -> Self {
        let p = [px, py];
        Self {
            first: p,
            min_y: p,
            max_y: p,
            last: p,
        }
    }

    fn push(&mut self, px: f32, py: f32) {
        if py < self.min_y[1] {
            self.min_y = [px, py];
        }
        if py > self.max_y[1] {
            self.max_y = [px, py];
        }
        self.last = [px, py];
    }
}

fn flush_minmax_bucket(bucket: Option<MinMaxBucket>, scratch: &mut RenderScratch) {
    let Some(b) = bucket else {
        return;
    };
    scratch.points.push(b.first);
    if b.min_y[1] < b.max_y[1] - 0.25 {
        if b.min_y[0] <= b.max_y[0] {
            scratch.points.push(b.min_y);
            scratch.points.push(b.max_y);
        } else {
            scratch.points.push(b.max_y);
            scratch.points.push(b.min_y);
        }
    }
    if (b.last[0] - b.first[0]).abs() > 0.25 || (b.last[1] - b.first[1]).abs() > 0.25 {
        scratch.points.push(b.last);
    }
}

fn project_exact_xy_runs(
    xs: &[f64],
    ys: &[f64],
    vis: Range<usize>,
    (x_scale, x_range): (Scale, PixelRange),
    (y_scale, y_range): (Scale, PixelRange),
    scratch: &mut RenderScratch,
) {
    let mut run_start = scratch.points.len();
    for idx in vis {
        let (x, y) = (xs[idx], ys[idx]);
        if !x.is_finite() || !y.is_finite() {
            close_poly_run(scratch, &mut run_start);
            continue;
        }
        scratch
            .points
            .push([x_scale.to_px(x, x_range), y_scale.to_px(y, y_range)]);
    }
    close_poly_run(scratch, &mut run_start);
}

fn close_poly_run(scratch: &mut RenderScratch, run_start: &mut usize) {
    let end = scratch.points.len();
    if end > *run_start {
        scratch.poly_runs.push((*run_start, end));
    }
    *run_start = end;
}

/// Optional LTTB (Largest-Triangle-Three-Buckets) reduction preserving visual shape cleanly.
pub fn decimate_lttb(pts: &[[f32; 2]], target: usize, out: &mut Vec<[f32; 2]>) {
    out.clear();
    if pts.len() <= target || target < 3 {
        out.extend_from_slice(pts);
        return;
    }
    out.push(pts[0]);
    let every = (pts.len() - 2) as f32 / (target - 2) as f32;
    let mut a_idx = 0_usize;
    for i in 0..(target - 2) {
        let avg_start = (((i + 1) as f32 * every).floor() as usize + 1).min(pts.len() - 1);
        let avg_end = (((i + 2) as f32 * every).floor() as usize + 1).min(pts.len());
        let (mut avg_x, mut avg_y, mut cnt) = (0.0_f32, 0.0_f32, 0.0_f32);
        for p in &pts[avg_start..avg_end] {
            avg_x += p[0];
            avg_y += p[1];
            cnt += 1.0;
        }
        if cnt > 0.0 {
            avg_x /= cnt;
            avg_y /= cnt;
        }
        let range_start = ((i as f32 * every).floor() as usize + 1).min(pts.len() - 1);
        let range_end = avg_start.max(range_start + 1).min(pts.len() - 1);
        let ax = pts[a_idx][0];
        let ay = pts[a_idx][1];
        let mut best_area = -1.0_f32;
        let mut best_idx = range_start;
        for (j, p) in pts[range_start..range_end].iter().enumerate() {
            let area = ((ax - avg_x) * (p[1] - ay) - (ax - p[0]) * (avg_y - ay)).abs();
            if area > best_area {
                best_area = area;
                best_idx = range_start + j;
            }
        }
        out.push(pts[best_idx]);
        a_idx = best_idx;
    }
    out.push(pts[pts.len() - 1]);
}

/// Merges dense visible OHLCV bars into pixel buckets (`open=first, high=max, low=min, close=last,
/// volume=sum`), optionally computing smoothed Heikin-Ashi values prior to merging.
pub fn decimate_ohlc_buckets(
    ohlc: &OhlcColumns,
    vis: Range<usize>,
    (x_scale, x_range): (Scale, PixelRange),
    width_ratio: f32,
    kind: CandleKind,
    out: &mut Vec<MergedOhlc>,
) {
    out.clear();
    let count = vis.len();
    if count == 0 {
        return;
    }
    let plot_w = x_range.span().abs().max(1.0);
    let max_bars = (plot_w / 3.0).clamp(16.0, 2048.0) as usize;
    let bucket_span_px = (plot_w / max_bars as f32).max(3.0);
    let ratio = width_ratio.clamp(0.25, 0.92);

    let mut prev_ha: Option<(f64, f64)> = if kind == CandleKind::HeikinAshi && vis.start > 0 {
        let p = vis.start - 1;
        Some((ohlc.open()[p], ohlc.close()[p]))
    } else {
        None
    };

    if count <= max_bars {
        emit_unmerged_ohlc(
            OhlcWindow { ohlc, vis, kind },
            (x_scale, x_range),
            (plot_w, ratio),
            &mut prev_ha,
            out,
        );
        return;
    }

    let bw = (bucket_span_px * ratio).max(1.5);
    let mut cur_bucket = usize::MAX;
    for i in vis {
        let px = x_scale.to_px(ohlc.time()[i], x_range);
        let b = (((px - x_range.start) / bucket_span_px).floor() as isize)
            .clamp(0, max_bars as isize) as usize;
        let (o, h, l, c) = resolve_ohlc_bar(ohlc, i, kind, &mut prev_ha);
        let v = ohlc.volume()[i];
        if b != cur_bucket || out.is_empty() {
            cur_bucket = b;
            let center_x = x_range.start + (b as f32 + 0.5) * bucket_span_px;
            out.push(MergedOhlc {
                x_px: center_x,
                width_px: bw,
                open: o,
                high: h,
                low: l,
                close: c,
                volume: v,
                first_index: i,
                last_index: i,
            });
        } else if let Some(last) = out.last_mut() {
            last.high = last.high.max(h);
            last.low = last.low.min(l);
            last.close = c;
            last.volume += v;
            last.last_index = i;
        }
    }
}

struct OhlcWindow<'a> {
    ohlc: &'a OhlcColumns,
    vis: Range<usize>,
    kind: CandleKind,
}

fn emit_unmerged_ohlc(
    win: OhlcWindow<'_>,
    (x_scale, x_range): (Scale, PixelRange),
    (plot_w, ratio): (f32, f32),
    prev_ha: &mut Option<(f64, f64)>,
    out: &mut Vec<MergedOhlc>,
) {
    let OhlcWindow { ohlc, vis, kind } = win;
    let slot_px = if vis.len() >= 2 {
        let x0 = x_scale.to_px(ohlc.time()[vis.start], x_range);
        let x1 = x_scale.to_px(ohlc.time()[vis.start + 1], x_range);
        (x1 - x0).abs().clamp(2.5, 28.0)
    } else {
        (plot_w * 0.25).clamp(4.0, 24.0)
    };
    let bw = (slot_px * ratio).max(1.5);
    for i in vis {
        let (o, h, l, c) = resolve_ohlc_bar(ohlc, i, kind, prev_ha);
        out.push(MergedOhlc {
            x_px: x_scale.to_px(ohlc.time()[i], x_range),
            width_px: bw,
            open: o,
            high: h,
            low: l,
            close: c,
            volume: ohlc.volume()[i],
            first_index: i,
            last_index: i,
        });
    }
}

fn resolve_ohlc_bar(
    ohlc: &OhlcColumns,
    idx: usize,
    kind: CandleKind,
    prev_ha: &mut Option<(f64, f64)>,
) -> (f64, f64, f64, f64) {
    let (o, h, l, c) = (
        ohlc.open()[idx],
        ohlc.high()[idx],
        ohlc.low()[idx],
        ohlc.close()[idx],
    );
    if kind != CandleKind::HeikinAshi {
        return (o, h, l, c);
    }
    if !(o.is_finite() && h.is_finite() && l.is_finite() && c.is_finite()) {
        return (f64::NAN, f64::NAN, f64::NAN, f64::NAN);
    }
    let ha_close = 0.25 * (o + h + l + c);
    let ha_open = match *prev_ha {
        Some((po, pc)) if po.is_finite() && pc.is_finite() => 0.5 * (po + pc),
        _ => 0.5 * (o + c),
    };
    *prev_ha = Some((ha_open, ha_close));
    (
        ha_open,
        h.max(ha_open).max(ha_close),
        l.min(ha_open).min(ha_close),
        ha_close,
    )
}

/// Expands polyline vertices into a horizontal-then-vertical stepped series inside `out`.
pub fn expand_step_after(pts: &[[f32; 2]], out: &mut Vec<[f32; 2]>) {
    out.clear();
    if pts.is_empty() {
        return;
    }
    out.push(pts[0]);
    for w in pts.windows(2) {
        out.push([w[1][0], w[0][1]]);
        out.push(w[1]);
    }
}

/// Samples a Fritsch-Carlson monotone cubic spline through `pts` into `out` without overshoot.
pub fn expand_monotone_cubic(pts: &[[f32; 2]], out: &mut Vec<[f32; 2]>) {
    out.clear();
    let n = pts.len();
    if n <= 2 {
        out.extend_from_slice(pts);
        return;
    }
    let mut slopes = Vec::with_capacity(n - 1);
    for i in 0..(n - 1) {
        let dx = pts[i + 1][0] - pts[i][0];
        let dy = pts[i + 1][1] - pts[i][1];
        slopes.push(if dx.abs() > 1e-4 { dy / dx } else { 0.0 });
    }
    let mut tangents = vec![0.0_f32; n];
    tangents[0] = slopes[0];
    tangents[n - 1] = slopes[n - 2];
    for i in 1..(n - 1) {
        let (m0, m1) = (slopes[i - 1], slopes[i]);
        if m0 * m1 > 0.0 {
            tangents[i] = 0.5 * (m0 + m1);
        }
    }
    const STEPS: usize = 5;
    out.push(pts[0]);
    for i in 0..(n - 1) {
        let (p0, p1) = (pts[i], pts[i + 1]);
        let dx = p1[0] - p0[0];
        let (t0, t1) = (tangents[i], tangents[i + 1]);
        for s in 1..=STEPS {
            let t = s as f32 / STEPS as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
            let h10 = t3 - 2.0 * t2 + t;
            let h01 = -2.0 * t3 + 3.0 * t2;
            let h11 = t3 - t2;
            let x = p0[0] + dx * t;
            let y = h00 * p0[1] + h10 * dx * t0 + h01 * p1[1] + h11 * dx * t1;
            out.push([x, y]);
        }
    }
}
