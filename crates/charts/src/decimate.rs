//! O(log N) viewport binary-search culling, pixel-bucket LOD merging, and curve expansion.

use crate::data::OhlcColumns;
use crate::ids::CandleKind;
use crate::scale::{PixelRange, Scale};
use crate::scratch::{MergedOhlc, RenderScratch};
use std::ops::Range;

/// Returns the visible slice range `start..end` using a pre-cached monotonic-finite flag
/// for true `O(log N)` binary search without per-frame `O(N)` validation scans.
pub fn visible_index_range_ordered(
    xs: &[f64],
    is_sorted_finite: bool,
    min_x: f64,
    max_x: f64,
) -> Range<usize> {
    if xs.is_empty() || !min_x.is_finite() || !max_x.is_finite() {
        return 0..0;
    }
    let lo = min_x.min(max_x);
    let hi = min_x.max(max_x);
    if !is_sorted_finite {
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

/// Returns the visible slice range `start..end` for sorted X values using `slice::partition_point`,
/// padded by 1 neighbor on each side so lines & bars never clip artificially at plot borders.
pub fn visible_index_range(xs: &[f64], min_x: f64, max_x: f64) -> Range<usize> {
    visible_index_range_ordered(xs, crate::data::is_monotonic_finite(xs), min_x, max_x)
}

/// Binary searches sorted finite `xs` for the closest index to `target_x`, falling back to a
/// linear finite scan when `xs` is unsorted or contains non-finite values.
pub(crate) fn nearest_index_ordered(
    xs: &[f64],
    is_sorted_finite: bool,
    target_x: f64,
) -> Option<usize> {
    if xs.is_empty() || !target_x.is_finite() {
        return None;
    }
    if !is_sorted_finite {
        return xs
            .iter()
            .enumerate()
            .filter(|(_, v)| v.is_finite())
            .min_by(|(_, a), (_, b)| (*a - target_x).abs().total_cmp(&(*b - target_x).abs()))
            .map(|(i, _)| i);
    }
    let pos = xs.partition_point(|&v| v < target_x);
    if pos == 0 {
        return Some(0);
    }
    if pos >= xs.len() {
        return Some(xs.len() - 1);
    }
    if (xs[pos] - target_x).abs() < (target_x - xs[pos - 1]).abs() {
        Some(pos)
    } else {
        Some(pos - 1)
    }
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
    let raw_span = x_range.span();
    let signed_span = if raw_span < 0.0 {
        raw_span.min(-1.0)
    } else {
        raw_span.max(1.0)
    };
    let plot_w = signed_span.abs();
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
        if !px.is_finite() || !py.is_finite() {
            flush_minmax_bucket(active.take(), scratch);
            close_poly_run(scratch, &mut run_start);
            prev_bucket = usize::MAX;
            continue;
        }
        let raw_norm = (px - x_range.start) / signed_span;
        if !(0.0..1.0).contains(&raw_norm) {
            flush_minmax_bucket(active.take(), scratch);
            scratch.points.push([px, py]);
            prev_bucket = usize::MAX;
            continue;
        }
        let b = ((raw_norm * buckets as f32) as usize).min(buckets - 1);
        if b != prev_bucket {
            flush_minmax_bucket(active.take(), scratch);
            prev_bucket = b;
            active = Some(MinMaxBucket::new(px, py, idx));
        } else if let Some(ref mut cur) = active {
            cur.push(px, py, idx);
        }
    }
    flush_minmax_bucket(active, scratch);
    close_poly_run(scratch, &mut run_start);
}

struct MinMaxBucket {
    first: [f32; 2],
    min_y: [f32; 2],
    max_y: [f32; 2],
    min_idx: usize,
    max_idx: usize,
    last: [f32; 2],
}

impl MinMaxBucket {
    fn new(px: f32, py: f32, idx: usize) -> Self {
        let p = [px, py];
        Self {
            first: p,
            min_y: p,
            max_y: p,
            min_idx: idx,
            max_idx: idx,
            last: p,
        }
    }

    fn push(&mut self, px: f32, py: f32, idx: usize) {
        if py < self.min_y[1] {
            self.min_y = [px, py];
            self.min_idx = idx;
        }
        if py > self.max_y[1] {
            self.max_y = [px, py];
            self.max_idx = idx;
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
        if b.min_idx <= b.max_idx {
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
        let (Some(&x), Some(&y)) = (xs.get(idx), ys.get(idx)) else {
            continue;
        };
        if !x.is_finite() || !y.is_finite() {
            close_poly_run(scratch, &mut run_start);
            continue;
        }
        let px = x_scale.to_px(x, x_range);
        let py = y_scale.to_px(y, y_range);
        if !px.is_finite() || !py.is_finite() {
            close_poly_run(scratch, &mut run_start);
            continue;
        }
        scratch.points.push([px, py]);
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
    let len = ohlc.len();
    let vis = vis.start.min(len)..vis.end.min(len);
    let count = vis.len();
    if count == 0 {
        return;
    }
    let raw_span = x_range.span();
    let signed_span = if raw_span < 0.0 {
        raw_span.min(-1.0)
    } else {
        raw_span.max(1.0)
    };
    let plot_w = signed_span.abs();
    let max_bars = (plot_w / 3.0).clamp(16.0, 2048.0) as usize;
    let bucket_span_px = (plot_w / max_bars as f32).max(3.0);
    let signed_bucket_span = if signed_span < 0.0 {
        -bucket_span_px
    } else {
        bucket_span_px
    };
    let ratio = width_ratio.clamp(0.25, 0.92);

    let mut prev_ha = resolve_ha_seed(ohlc, vis.start, kind);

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
        let t = ohlc.time()[i];
        let (o, h, l, c) = resolve_ohlc_bar(ohlc, i, kind, &mut prev_ha);
        if !(t.is_finite() && o.is_finite() && h.is_finite() && l.is_finite() && c.is_finite()) {
            continue;
        }
        let px = x_scale.to_px(t, x_range);
        if !px.is_finite() {
            continue;
        }
        let raw_b = ((px - x_range.start) / signed_bucket_span).floor() as isize;
        if raw_b < 0 || raw_b >= max_bars as isize {
            continue;
        }
        let b = raw_b as usize;
        let raw_v = ohlc.volume()[i];
        let v = if raw_v.is_finite() { raw_v } else { 0.0 };
        if b != cur_bucket || out.is_empty() {
            cur_bucket = b;
            let center_x = x_range.start + (b as f32 + 0.5) * signed_bucket_span;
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

fn resolve_ha_seed(ohlc: &OhlcColumns, vis_start: usize, kind: CandleKind) -> Option<(f64, f64)> {
    if kind != CandleKind::HeikinAshi || vis_start == 0 {
        return None;
    }
    let (start_p, mut seed) = ohlc.heikin_ashi_seed_before(vis_start);
    for p in start_p..vis_start {
        let _ = resolve_ohlc_bar(ohlc, p, CandleKind::HeikinAshi, &mut seed);
    }
    seed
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
        let t = ohlc.time()[i];
        let (o, h, l, c) = resolve_ohlc_bar(ohlc, i, kind, prev_ha);
        if !(t.is_finite() && o.is_finite() && h.is_finite() && l.is_finite() && c.is_finite()) {
            continue;
        }
        let x_px = x_scale.to_px(t, x_range);
        if !x_px.is_finite() {
            continue;
        }
        let raw_v = ohlc.volume()[i];
        out.push(MergedOhlc {
            x_px,
            width_px: bw,
            open: o,
            high: h,
            low: l,
            close: c,
            volume: if raw_v.is_finite() { raw_v } else { 0.0 },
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

mod spline;
pub use self::spline::expand_monotone_cubic;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimate_xy_handles_shorter_y_slice_without_panic() {
        let mut scratch = RenderScratch::default();
        let dom = crate::scale::Domain::normalized(0.0, 10.0);
        let x_scale = Scale::from_kind(crate::ids::ScaleKind::Linear, dom, 1.0);
        let y_scale = Scale::from_kind(crate::ids::ScaleKind::Linear, dom, 1.0);
        let range = PixelRange {
            start: 0.0,
            end: 100.0,
        };
        decimate_xy_to_scratch(
            &[0.0, 1.0, 2.0, 3.0],
            &[10.0],
            0..4,
            (x_scale, range),
            (y_scale, range),
            &mut scratch,
        );
        assert_eq!(scratch.points.len(), 1);
    }

    #[test]
    fn decimate_xy_reversed_x_range_spreads_buckets_across_full_span() {
        let xs: Vec<f64> = (0..1000).map(|i| i as f64).collect();
        let ys: Vec<f64> = (0..1000).map(|i| (i % 17) as f64).collect();
        let mut scratch = RenderScratch::default();
        let x_dom = crate::scale::Domain::normalized(0.0, 999.0);
        let y_dom = crate::scale::Domain::normalized(0.0, 20.0);
        let rev_range = PixelRange {
            start: 500.0,
            end: 100.0,
        };
        decimate_xy_to_scratch(
            &xs,
            &ys,
            0..1000,
            (
                Scale::from_kind(crate::ids::ScaleKind::Linear, x_dom, 1.0),
                rev_range,
            ),
            (
                Scale::from_kind(crate::ids::ScaleKind::Linear, y_dom, 1.0),
                PixelRange {
                    start: 200.0,
                    end: 0.0,
                },
            ),
            &mut scratch,
        );
        let min_x = scratch
            .points
            .iter()
            .map(|p| p[0])
            .fold(f32::INFINITY, f32::min);
        let max_x = scratch
            .points
            .iter()
            .map(|p| p[0])
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max_x - min_x > 250.0,
            "reversed x_range collapsed buckets: {min_x}..{max_x}"
        );
    }

    #[test]
    fn heikin_ashi_is_pan_invariant_across_window_start() {
        let times: Vec<f64> = (0..20).map(|i| i as f64).collect();
        let open: Vec<f64> = (0..20).map(|i| 100.0 + i as f64 * 2.0).collect();
        let high: Vec<f64> = open.iter().map(|v| v + 4.0).collect();
        let low: Vec<f64> = open.iter().map(|v| v - 3.0).collect();
        let close: Vec<f64> = open.iter().map(|v| v + 1.5).collect();
        let vol = vec![10.0; 20];
        let ohlc = OhlcColumns::new(times, open, high, low, close, vol);
        let scale = Scale::from_kind(
            crate::ids::ScaleKind::Linear,
            crate::scale::Domain::normalized(0.0, 20.0),
            1.0,
        );
        let range = PixelRange {
            start: 0.0,
            end: 400.0,
        };
        let mut full = Vec::new();
        let mut panned = Vec::new();
        decimate_ohlc_buckets(
            &ohlc,
            0..20,
            (scale, range),
            0.7,
            CandleKind::HeikinAshi,
            &mut full,
        );
        decimate_ohlc_buckets(
            &ohlc,
            10..20,
            (scale, range),
            0.7,
            CandleKind::HeikinAshi,
            &mut panned,
        );
        assert!((full[10].open - panned[0].open).abs() < 1e-9);
        assert!((full[10].close - panned[0].close).abs() < 1e-9);
    }

    #[test]
    fn unsorted_offscreen_outlier_does_not_pollute_bucket_zero() {
        let mut xs: Vec<f64> = (0..500).map(|i| 400.0 + (i as f64) * 0.4).collect();
        let mut ys = vec![5.0_f64; 500];
        xs[1] = 10.0;
        ys[1] = 1e6;
        let xs_s = Scale::from_kind(
            crate::ids::ScaleKind::Linear,
            crate::scale::Domain::normalized(400.0, 600.0),
            1.0,
        );
        let ys_s = Scale::from_kind(
            crate::ids::ScaleKind::Linear,
            crate::scale::Domain::normalized(0.0, 10.0),
            1.0,
        );
        let mut scratch = RenderScratch::default();
        decimate_xy_to_scratch(
            &xs,
            &ys,
            0..500,
            (
                xs_s,
                PixelRange {
                    start: 0.0,
                    end: 200.0,
                },
            ),
            (
                ys_s,
                PixelRange {
                    start: 100.0,
                    end: 0.0,
                },
            ),
            &mut scratch,
        );
        let bucket0_peaks = scratch
            .points
            .iter()
            .filter(|p| p[0] >= 0.0 && p[0] < 4.0)
            .any(|p| p[1] < -1000.0);
        assert!(!bucket0_peaks, "offscreen outlier polluted bucket 0");
    }
}
