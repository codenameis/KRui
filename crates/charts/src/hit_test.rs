//! O(log N) crosshair hit testing and Pie/Radar hover picking.

use crate::data::{ChartDataset, SeriesData};
use crate::ids::{SeriesId, TooltipTrigger};
use crate::pane::ComputedChartLayout;
use crate::style::SeriesStyle;
use crate::theme::ChartTheme;
use crate::viewport::HoverHit;
use krui_ui_types::Size;
use std::f32::consts::FRAC_PI_2;

/// Evaluates pointer hit testing against the current [`ComputedChartLayout`] and `ChartSpec`.
pub fn hit_test_chart(
    spec: &crate::pane::ChartSpec,
    dataset: &ChartDataset,
    layout: &ComputedChartLayout,
    cursor_px: [f32; 2],
    _theme: &ChartTheme,
) -> Option<HoverHit> {
    if let Some(non_cart) = hit_test_non_cartesian(spec, dataset, layout.canvas_size, cursor_px) {
        return Some(non_cart);
    }
    let pane = layout.pane_at_px(cursor_px[0], cursor_px[1])?;
    let x_range = layout.domain_range_for_pane(pane);
    let target_x = layout
        .x_scale
        .from_px(layout.domain_px_at(cursor_px), x_range);

    match spec.tooltip_trigger {
        TooltipTrigger::NearestPoint => {
            hit_test_nearest_point(spec, dataset, layout, pane, cursor_px)
        }
        TooltipTrigger::Item => {
            hit_test_item_or_axis(spec, dataset, layout, pane, cursor_px, target_x)
        }
        TooltipTrigger::AxisX => hit_test_axis_x(spec, dataset, layout, pane, cursor_px, target_x),
    }
}

fn screen_anchor_for(layout: &ComputedChartLayout, dom_px: f32, val_px: f32) -> [f32; 2] {
    if layout.orientation.is_horizontal() {
        [val_px, dom_px]
    } else {
        [dom_px, val_px]
    }
}

/// Binary searches `xs` (sorted ascending) for the closest index to `target_x`.
pub fn nearest_sorted_index(xs: &[f64], target_x: f64) -> Option<usize> {
    if xs.is_empty() {
        return None;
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

fn hit_test_axis_x(
    spec: &crate::pane::ChartSpec,
    dataset: &ChartDataset,
    layout: &ComputedChartLayout,
    pane: &crate::pane::PaneRects,
    cursor_px: [f32; 2],
    target_x: f64,
) -> Option<HoverHit> {
    if let Some(hm) = hit_test_heatmap_2d(spec, dataset, layout, pane, cursor_px, target_x) {
        return Some(hm);
    }
    let mut fallback: Option<HoverHit> = None;
    for s in &spec.series {
        if s.pane != pane.id || !s.visibility.is_visible() {
            continue;
        }
        let Some(ax) = pane.axes.iter().find(|a| a.id == s.y_axis) else {
            continue;
        };
        let Some((idx, xv, yv)) = dataset
            .get(s.id)
            .and_then(|d| sample_series_at_x(d, target_x))
        else {
            continue;
        };
        let hit = HoverHit {
            pane: pane.id,
            series: s.id,
            index: idx,
            x_value: xv,
            y_value: yv,
            anchor_px: screen_anchor_for(
                layout,
                layout.x_scale.to_px(xv, layout.domain_range_for_pane(pane)),
                ax.scale.to_px(yv, ax.y_range),
            ),
        };
        if matches!(s.style, SeriesStyle::Candle(_) | SeriesStyle::Line(_)) {
            return Some(hit);
        }
        if fallback.is_none() {
            fallback = Some(hit);
        }
    }
    fallback
}

fn sample_series_at_x(data: &SeriesData, target_x: f64) -> Option<(usize, f64, f64)> {
    match data {
        SeriesData::Xy(c) => {
            let i = nearest_sorted_index(c.x(), target_x)?;
            let y = c.y().get(i).copied()?;
            Some((i, c.x()[i], if y.is_finite() { y } else { 0.0 }))
        }
        SeriesData::Ohlc(o) => {
            let i = nearest_sorted_index(o.time(), target_x)?;
            Some((i, o.time()[i], *o.close().get(i)?))
        }
        SeriesData::Band(b) => {
            let i = nearest_sorted_index(b.x(), target_x)?;
            Some((i, b.x()[i], *b.upper().get(i)?))
        }
        SeriesData::Heatmap(_) | SeriesData::Pie(_) | SeriesData::Radar(_) => None,
    }
}

fn hit_test_nearest_point(
    spec: &crate::pane::ChartSpec,
    dataset: &ChartDataset,
    layout: &ComputedChartLayout,
    pane: &crate::pane::PaneRects,
    cursor_px: [f32; 2],
) -> Option<HoverHit> {
    let x_range = layout.domain_range_for_pane(pane);
    let target_x = layout
        .x_scale
        .from_px(layout.domain_px_at(cursor_px), x_range);
    let mut best: Option<(f32, HoverHit)> = None;
    for s in &spec.series {
        if s.pane != pane.id || !s.visibility.is_visible() {
            continue;
        }
        let Some(ax) = pane.axes.iter().find(|a| a.id == s.y_axis) else {
            continue;
        };
        let Some(data) = dataset.get(s.id) else {
            continue;
        };
        if let SeriesData::Heatmap(grid) = data {
            if let Some(hm) =
                sample_heatmap_2d_hit(grid, s.id, (layout, pane, ax), (cursor_px, target_x))
            {
                let dist2 = (hm.anchor_px[0] - cursor_px[0]).powi(2)
                    + (hm.anchor_px[1] - cursor_px[1]).powi(2);
                if best.as_ref().is_none_or(|(d, _)| dist2 < *d) {
                    best = Some((dist2, hm));
                }
            }
            continue;
        }
        if let Some((idx, xv, yv)) = sample_series_at_x(data, target_x) {
            let [px, py] = screen_anchor_for(
                layout,
                layout.x_scale.to_px(xv, x_range),
                ax.scale.to_px(yv, ax.y_range),
            );
            let dist2 = (px - cursor_px[0]).powi(2) + (py - cursor_px[1]).powi(2);
            let candidate = HoverHit {
                pane: pane.id,
                series: s.id,
                index: idx,
                x_value: xv,
                y_value: yv,
                anchor_px: [px, py],
            };
            if best.as_ref().is_none_or(|(d, _)| dist2 < *d) {
                best = Some((dist2, candidate));
            }
        }
    }
    best.map(|(_, h)| h)
}

fn hit_test_item_or_axis(
    spec: &crate::pane::ChartSpec,
    dataset: &ChartDataset,
    layout: &ComputedChartLayout,
    pane: &crate::pane::PaneRects,
    cursor_px: [f32; 2],
    target_x: f64,
) -> Option<HoverHit> {
    if let Some(hm) = hit_test_heatmap_2d(spec, dataset, layout, pane, cursor_px, target_x) {
        return Some(hm);
    }
    hit_test_nearest_point(spec, dataset, layout, pane, cursor_px)
}

fn hit_test_heatmap_2d(
    spec: &crate::pane::ChartSpec,
    dataset: &ChartDataset,
    layout: &ComputedChartLayout,
    pane: &crate::pane::PaneRects,
    cursor_px: [f32; 2],
    target_x: f64,
) -> Option<HoverHit> {
    for s in &spec.series {
        if s.pane != pane.id || !s.visibility.is_visible() {
            continue;
        }
        if let (Some(SeriesData::Heatmap(grid)), Some(ax)) = (
            dataset.get(s.id),
            pane.axes.iter().find(|a| a.id == s.y_axis),
        ) {
            if let Some(hm) =
                sample_heatmap_2d_hit(grid, s.id, (layout, pane, ax), (cursor_px, target_x))
            {
                return Some(hm);
            }
        }
    }
    None
}

fn sample_heatmap_2d_hit(
    grid: &crate::data::HeatmapGrid,
    series_id: SeriesId,
    (layout, pane, ax): (
        &ComputedChartLayout,
        &crate::pane::PaneRects,
        &crate::pane::ResolvedAxisLayout,
    ),
    (cursor_px, target_x): ([f32; 2], f64),
) -> Option<HoverHit> {
    if grid.rows == 0 || grid.cols == 0 || grid.values.is_empty() {
        return None;
    }
    let val_px = if layout.orientation.is_horizontal() {
        cursor_px[0]
    } else {
        cursor_px[1]
    };
    let target_y = ax.scale.from_px(val_px, ax.y_range);
    let col = target_x
        .round()
        .clamp(0.0, grid.cols.saturating_sub(1) as f64) as usize;
    let row = target_y
        .round()
        .clamp(0.0, grid.rows.saturating_sub(1) as f64) as usize;
    let cell_idx = row * grid.cols.max(1) + col;
    let val = grid.values.get(cell_idx).copied().unwrap_or(0.0);
    Some(HoverHit {
        pane: pane.id,
        series: series_id,
        index: cell_idx,
        x_value: col as f64,
        y_value: val,
        anchor_px: screen_anchor_for(
            layout,
            layout
                .x_scale
                .to_px(col as f64, layout.domain_range_for_pane(pane)),
            ax.scale.to_px(row as f64, ax.y_range),
        ),
    })
}

fn hit_test_non_cartesian(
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
    let total: f64 = slices.iter().map(|s| s.value.max(0.0)).sum();
    if total <= 1e-9 {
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
        let sweep = ((sl.value.max(0.0) / total) as f32) * std::f32::consts::TAU;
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
    let n = radars
        .first()
        .map_or(0, |(_, r)| r.axes.len().min(r.values.len()));
    if n < 3 {
        return None;
    }
    let max_val = radars
        .iter()
        .filter_map(|(_, r)| r.max_value)
        .chain(radars.iter().flat_map(|(_, r)| r.values.iter().copied()))
        .fold(1.0_f64, f64::max)
        .max(1e-6);
    let (cx, cy) = (size.width * 0.5, size.height * 0.5);
    let radius = (size.width.min(size.height) * 0.35).max(24.0);
    let (dx, dy) = (cursor_px[0] - cx, cursor_px[1] - cy);
    if dx.hypot(dy) > radius * 1.18 {
        return None;
    }
    let raw_ang = (dy.atan2(dx) + FRAC_PI_2).rem_euclid(std::f32::consts::TAU);
    let step = std::f32::consts::TAU / n as f32;
    let idx = ((raw_ang / step).round() as usize) % n;
    let ang = (idx as f32) * step - FRAC_PI_2;
    let mut best: Option<(f32, HoverHit)> = None;
    for (s, rd) in &radars {
        let Some(&val) = rd.values.get(idx) else {
            continue;
        };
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
        if best.as_ref().is_none_or(|(pd, _)| d2 < *pd) {
            best = Some((d2, cand));
        }
    }
    best.map(|(_, h)| h)
}
