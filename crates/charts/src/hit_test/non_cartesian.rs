//! Non-cartesian Pie/Donut and Radar/Spider pointer hit testing.

use crate::data::{ChartDataset, SeriesData};
use crate::ids::SeriesId;
use crate::style::SeriesStyle;
use crate::viewport::HoverHit;
use krui_ui_types::Size;
use std::f32::consts::FRAC_PI_2;

pub(super) fn hit_test_non_cartesian(
    spec: &crate::pane::ChartSpec,
    dataset: &ChartDataset,
    size: Size,
    cursor_px: [f32; 2],
) -> Option<HoverHit> {
    for s in &spec.series {
        if !s.visibility.is_visible() {
            continue;
        }
        if let (Some(SeriesData::Pie(slices)), SeriesStyle::Pie(ps)) = (dataset.get(s.id), &s.style)
        {
            return hit_test_pie(s.pane, s.id, slices, ps.inner_radius_ratio, size, cursor_px);
        }
    }
    hit_test_radar(spec, dataset, size, cursor_px)
}

fn hit_test_pie(
    pane: crate::ids::PaneId,
    series: SeriesId,
    slices: &[crate::data::PieSlice],
    inner_ratio: f32,
    size: Size,
    cursor_px: [f32; 2],
) -> Option<HoverHit> {
    let cx = size.width * 0.5;
    let cy = size.height * 0.5;
    let outer_r = (size.width.min(size.height) * 0.40).max(24.0);
    let inner_r = outer_r * inner_ratio.clamp(0.0, 0.85);
    let min_r = if inner_r > 2.0 { inner_r * 0.94 } else { 3.0 };
    let dx = cursor_px[0] - cx;
    let dy = cursor_px[1] - cy;
    let dist = dx.hypot(dy);
    if dist > outer_r * 1.02 || dist < min_r {
        return None;
    }
    let total: f64 = slices
        .iter()
        .map(crate::data::PieSlice::finite_positive_value)
        .sum();
    if !(total.is_finite() && total > 1e-9) {
        return None;
    }
    let mid_r = if inner_r > 2.0 {
        (inner_r + outer_r) * 0.5
    } else {
        outer_r * 0.62
    };
    let ang = (dy.atan2(dx) + FRAC_PI_2).rem_euclid(std::f32::consts::TAU);
    let mut acc = 0.0_f32;
    for (i, sl) in slices.iter().enumerate() {
        let sweep = ((sl.finite_positive_value() / total) as f32) * std::f32::consts::TAU;
        if sweep <= 0.0 {
            continue;
        }
        if ang >= acc && ang <= acc + sweep {
            let mid = acc + sweep * 0.5 - FRAC_PI_2;
            let anchor = [cx + mid.cos() * mid_r, cy + mid.sin() * mid_r];
            return Some(HoverHit {
                pane,
                series,
                index: i,
                x_value: i as f64,
                y_value: sl.value,
                anchor_px: anchor,
            });
        }
        acc += sweep;
    }
    None
}

fn hit_test_radar(
    spec: &crate::pane::ChartSpec,
    dataset: &ChartDataset,
    size: Size,
    cursor_px: [f32; 2],
) -> Option<HoverHit> {
    let radars: Vec<(&crate::style::SeriesSpec, &crate::data::RadarData)> = spec
        .series
        .iter()
        .filter(|s| s.visibility.is_visible())
        .filter_map(|s| match (&s.style, dataset.get(s.id)) {
            (SeriesStyle::Radar(_), Some(SeriesData::Radar(rd))) => Some((s, rd)),
            _ => None,
        })
        .collect();
    let n = radars.first().map_or(0, |(_, r)| r.len());
    if n < 3 {
        return None;
    }
    let max_val = radars
        .iter()
        .filter_map(|(_, r)| r.max_value())
        .chain(radars.iter().flat_map(|(_, r)| r.values().iter().copied()))
        .filter(|v| v.is_finite())
        .fold(1.0_f64, f64::max)
        .max(1e-6);
    let (cx, cy) = (size.width * 0.5, size.height * 0.5);
    let radius = (size.width.min(size.height) * 0.35).max(24.0);
    if !cursor_px[0].is_finite() || !cursor_px[1].is_finite() {
        return None;
    }
    let (dx, dy) = (cursor_px[0] - cx, cursor_px[1] - cy);
    if !dx.hypot(dy).is_finite() || dx.hypot(dy) > radius * 1.18 {
        return None;
    }
    let raw_ang = (dy.atan2(dx) + FRAC_PI_2).rem_euclid(std::f32::consts::TAU);
    let step = std::f32::consts::TAU / n as f32;
    let idx = ((raw_ang / step).round() as usize) % n;
    let ang = (idx as f32) * step - FRAC_PI_2;
    let mut best: Option<(f32, HoverHit)> = None;
    for (s, rd) in &radars {
        let Some(&val) = rd.values().get(idx) else {
            continue;
        };
        if !val.is_finite() {
            continue;
        }
        let vr = radius * (val / max_val).clamp(0.0, 1.0) as f32;
        let anchor = [cx + ang.cos() * vr, cy + ang.sin() * vr];
        let d2 = (anchor[0] - cursor_px[0]).powi(2) + (anchor[1] - cursor_px[1]).powi(2);
        let cand = HoverHit {
            pane: s.pane,
            series: s.id,
            index: idx,
            x_value: idx as f64,
            y_value: val,
            anchor_px: anchor,
        };
        if d2.is_finite() && best.as_ref().is_none_or(|(pd, _)| d2 < *pd) {
            best = Some((d2, cand));
        }
    }
    best.map(|(_, h)| h)
}
