//! O(log N) crosshair hit testing and Pie/Radar hover picking.

mod non_cartesian;
use self::non_cartesian::hit_test_non_cartesian;

use crate::data::{ChartDataset, SeriesData};
use crate::ids::{SeriesId, TooltipTrigger};
use crate::pane::ComputedChartLayout;
use crate::style::SeriesStyle;
use crate::theme::ChartTheme;
use crate::viewport::HoverHit;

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

/// Binary searches sorted finite `xs` for the closest index to `target_x`, falling back to a
/// linear finite scan when `xs` is unsorted or contains non-finite values.
pub fn nearest_sorted_index(xs: &[f64], target_x: f64) -> Option<usize> {
    nearest_index_ordered(xs, crate::data::is_monotonic_finite(xs), target_x)
}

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
    if !target_x.is_finite() {
        return None;
    }
    match data {
        SeriesData::Xy(c) => {
            let i = nearest_index_ordered(c.x(), c.is_x_sorted_finite(), target_x)?;
            let x = c.x().get(i).copied()?;
            let y = c.y().get(i).copied()?;
            (x.is_finite() && y.is_finite()).then_some((i, x, y))
        }
        SeriesData::Ohlc(o) => {
            let i = nearest_index_ordered(o.time(), o.is_time_sorted_finite(), target_x)?;
            let t = o.time().get(i).copied()?;
            let cl = o.close().get(i).copied()?;
            (t.is_finite() && cl.is_finite()).then_some((i, t, cl))
        }
        SeriesData::Band(b) => {
            let i = nearest_index_ordered(b.x(), b.is_x_sorted_finite(), target_x)?;
            let x = b.x().get(i).copied()?;
            let u = b.upper().get(i).copied()?;
            (x.is_finite() && u.is_finite()).then_some((i, x, u))
        }
        SeriesData::Heatmap(_) | SeriesData::Pie(_) | SeriesData::Radar(_) => None,
    }
}

fn nearest_xy_2d_hit(
    (xs, ys, sorted): (&[f64], &[f64], bool),
    series: SeriesId,
    (layout, pane, ax): (
        &ComputedChartLayout,
        &crate::pane::PaneRects,
        &crate::pane::ResolvedAxisLayout,
    ),
    (cursor_px, target_x): ([f32; 2], f64),
    mut best_d2: f32,
) -> Option<(f32, HoverHit)> {
    let n = xs.len().min(ys.len());
    if n == 0 || !target_x.is_finite() {
        return None;
    }
    let (x_range, dom_cur) = (
        layout.domain_range_for_pane(pane),
        layout.domain_px_at(cursor_px),
    );
    let mut best: Option<(f32, HoverHit)> = None;
    let mut eval = |i: usize| -> Option<(f32, f32)> {
        let (xv, yv) = (xs[i], ys[i]);
        if !xv.is_finite() || !yv.is_finite() {
            return None;
        }
        let dom_px = layout.x_scale.to_px(xv, x_range);
        let [px, py] = screen_anchor_for(layout, dom_px, ax.scale.to_px(yv, ax.y_range));
        let d2 = (px - cursor_px[0]).powi(2) + (py - cursor_px[1]).powi(2);
        if d2.is_finite() && d2 < best_d2 {
            best_d2 = d2;
            best = Some((
                d2,
                HoverHit {
                    pane: pane.id,
                    series,
                    index: i,
                    x_value: xv,
                    y_value: yv,
                    anchor_px: [px, py],
                },
            ));
        }
        Some(((dom_px - dom_cur).powi(2), best_d2))
    };
    if sorted {
        let pos = xs[..n].partition_point(|&v| v < target_x);
        for i in pos..n {
            if eval(i).is_some_and(|(dd2, bd2)| dd2 >= bd2) {
                break;
            }
        }
        for i in (0..pos).rev() {
            if eval(i).is_some_and(|(dd2, bd2)| dd2 >= bd2) {
                break;
            }
        }
    } else {
        for i in 0..n {
            let _ = eval(i);
        }
    }
    best
}

fn hit_test_nearest_point(
    spec: &crate::pane::ChartSpec,
    dataset: &ChartDataset,
    layout: &ComputedChartLayout,
    pane: &crate::pane::PaneRects,
    cursor_px: [f32; 2],
) -> Option<HoverHit> {
    let target_x = layout.x_scale.from_px(
        layout.domain_px_at(cursor_px),
        layout.domain_range_for_pane(pane),
    );
    let mut best: Option<(f32, HoverHit)> = None;
    for s in &spec.series {
        if s.pane != pane.id || !s.visibility.is_visible() {
            continue;
        }
        let (Some(ax), Some(data)) = (
            pane.axes.iter().find(|a| a.id == s.y_axis),
            dataset.get(s.id),
        ) else {
            continue;
        };
        let best_d2 = best.as_ref().map_or(f32::INFINITY, |(d, _)| *d);
        let cand = match data {
            SeriesData::Heatmap(grid) => {
                sample_heatmap_2d_hit(grid, s.id, (layout, pane, ax), (cursor_px, target_x)).map(
                    |hm| {
                        let d2 = (hm.anchor_px[0] - cursor_px[0]).powi(2)
                            + (hm.anchor_px[1] - cursor_px[1]).powi(2);
                        (d2, hm)
                    },
                )
            }
            SeriesData::Xy(c) => nearest_xy_2d_hit(
                (c.x(), c.y(), c.is_x_sorted_finite()),
                s.id,
                (layout, pane, ax),
                (cursor_px, target_x),
                best_d2,
            ),
            SeriesData::Ohlc(o) => nearest_xy_2d_hit(
                (o.time(), o.close(), o.is_time_sorted_finite()),
                s.id,
                (layout, pane, ax),
                (cursor_px, target_x),
                best_d2,
            ),
            SeriesData::Band(b) => nearest_xy_2d_hit(
                (b.x(), b.upper(), b.is_x_sorted_finite()),
                s.id,
                (layout, pane, ax),
                (cursor_px, target_x),
                best_d2,
            ),
            SeriesData::Pie(_) | SeriesData::Radar(_) => None,
        };
        if let Some((d2, hit)) = cand.filter(|(d, _)| *d < best_d2) {
            best = Some((d2, hit));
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
    if grid.rows() == 0 || grid.cols() == 0 || grid.values().is_empty() {
        return None;
    }
    let val_px = if layout.orientation.is_horizontal() {
        cursor_px[0]
    } else {
        cursor_px[1]
    };
    let target_y = ax.scale.from_px(val_px, ax.y_range);
    if !target_x.is_finite() || !target_y.is_finite() {
        return None;
    }
    let col = target_x
        .round()
        .clamp(0.0, grid.cols().saturating_sub(1) as f64) as usize;
    let row = target_y
        .round()
        .clamp(0.0, grid.rows().saturating_sub(1) as f64) as usize;
    let cell_idx = row * grid.cols().max(1) + col;
    let val = grid.values().get(cell_idx).copied()?;
    if !val.is_finite() {
        return None;
    }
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
