//! O(log N) crosshair hit testing and Pie/Radar hover picking.

mod non_cartesian;
use self::non_cartesian::hit_test_non_cartesian;

use crate::data::{ChartDataset, SeriesData};
use crate::decimate::nearest_index_ordered;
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
    let has_xy_bars = spec.series.iter().any(|s| {
        s.pane == pane.id
            && s.visibility.is_visible()
            && matches!(
                (&s.style, dataset.get(s.id)),
                (SeriesStyle::Bar(_), Some(SeriesData::Xy(_)))
            )
    });
    if has_xy_bars {
        return hit_test_bar_rects(spec, dataset, layout, pane, cursor_px);
    }
    hit_test_nearest_point(spec, dataset, layout, pane, cursor_px)
}

fn hit_test_bar_rects(
    spec: &crate::pane::ChartSpec,
    dataset: &ChartDataset,
    layout: &ComputedChartLayout,
    pane: &crate::pane::PaneRects,
    cursor_px: [f32; 2],
) -> Option<HoverHit> {
    let bars = crate::render_bars_candles::collect_bar_hit_rects(spec, dataset, layout, pane.id);
    if bars.is_empty() {
        return None;
    }
    // Pass 1: exact rect containment (topmost bar wins).
    for b in bars.iter().rev() {
        let r = b.rect;
        if cursor_px[0] >= r.x - 1.0
            && cursor_px[0] <= r.x + r.width + 1.0
            && cursor_px[1] >= r.y - 1.0
            && cursor_px[1] <= r.y + r.height + 1.0
        {
            return Some(HoverHit {
                pane: b.pane,
                series: b.series,
                index: b.index,
                x_value: b.x_value,
                y_value: b.y_value,
                anchor_px: b.anchor_px,
            });
        }
    }
    // Pass 2: nearest bar rect edge, preferring bars spanning the cursor along the domain axis.
    let horiz = layout.orientation.is_horizontal();
    let max_edge_d2 = 28.0_f32 * 28.0_f32;
    let mut best_span: Option<(f32, &crate::render_bars_candles::BarHitCandidate)> = None;
    let mut best_any: Option<(f32, &crate::render_bars_candles::BarHitCandidate)> = None;
    for b in &bars {
        let r = b.rect;
        let cx = cursor_px[0].clamp(r.x, r.x + r.width);
        let cy = cursor_px[1].clamp(r.y, r.y + r.height);
        let d2 = (cursor_px[0] - cx).powi(2) + (cursor_px[1] - cy).powi(2);
        let in_span = if horiz {
            cursor_px[1] >= r.y - 1.0 && cursor_px[1] <= r.y + r.height + 1.0
        } else {
            cursor_px[0] >= r.x - 1.0 && cursor_px[0] <= r.x + r.width + 1.0
        };
        if in_span && best_span.is_none_or(|(bd, _)| d2 < bd) {
            best_span = Some((d2, b));
        }
        if d2 <= max_edge_d2 && best_any.is_none_or(|(bd, _)| d2 < bd) {
            best_any = Some((d2, b));
        }
    }
    best_span.or(best_any).map(|(_, b)| HoverHit {
        pane: b.pane,
        series: b.series,
        index: b.index,
        x_value: b.x_value,
        y_value: b.y_value,
        anchor_px: b.anchor_px,
    })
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
        ) && let Some(hm) =
            sample_heatmap_2d_hit(grid, s.id, (layout, pane, ax), (cursor_px, target_x))
        {
            return Some(hm);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::XyColumns;
    use crate::ids::{AxisId, BarMode, ChartOrientation, PaneId, VisibilityMode};
    use crate::pane::{ChartPaneSpec, ChartSpec, YAxisSpec, compute_chart_layout_for_viewport};
    use crate::style::{BarStyle, SeriesSpec};
    use crate::viewport::ViewportState;
    use krui_ui_types::Size;

    #[test]
    fn grouped_bar_hit_test_picks_exact_bar_body_not_shortest_neighbor() {
        let xs = vec![0.0, 1.0];
        let mut ds = ChartDataset::new();
        let s0 = ds.push_series(SeriesData::Xy(XyColumns::new(xs.clone(), vec![90.0, 40.0])));
        let s1 = ds.push_series(SeriesData::Xy(XyColumns::new(xs.clone(), vec![55.0, 70.0])));
        let s2 = ds.push_series(SeriesData::Xy(XyColumns::new(xs, vec![20.0, 85.0])));
        let bar_spec = |id, pal| SeriesSpec {
            id,
            name: format!("S{}", id.0),
            pane: PaneId::new(0),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: pal,
            style: SeriesStyle::Bar(BarStyle {
                mode: BarMode::Grouped,
                width_ratio: 0.8,
                ..BarStyle::default()
            }),
        };
        let spec = ChartSpec {
            panes: vec![ChartPaneSpec {
                id: PaneId::new(0),
                title: "bars".into(),
                weight: 1.0,
                y_axes: vec![YAxisSpec::default()],
            }],
            series: vec![bar_spec(s0, 0), bar_spec(s1, 1), bar_spec(s2, 2)],
            x_categories: vec!["A".into(), "B".into()],
            tooltip_trigger: TooltipTrigger::Item,
            ..ChartSpec::default()
        };
        let mut vp = ViewportState::default();
        vp.sync_full_domain(crate::viewport::compute_full_x_domain(
            &spec.series,
            &ds,
            &spec.x_categories,
        ));
        let layout = compute_chart_layout_for_viewport(&spec, &ds, &vp, Size::new(480.0, 320.0));
        let rects =
            crate::render_bars_candles::collect_bar_hit_rects(&spec, &ds, &layout, PaneId::new(0));
        let theme = ChartTheme::light();
        for expected in &rects {
            // Click near the bottom of each bar body (where top-center distance fails).
            let pt = [
                expected.rect.x + expected.rect.width * 0.5,
                expected.rect.y + expected.rect.height * 0.85,
            ];
            let hit = hit_test_chart(&spec, &ds, &layout, pt, &theme).expect("bar hit");
            assert_eq!(hit.series, expected.series);
            assert_eq!(hit.index, expected.index);
        }
    }

    #[test]
    fn stacked_bar_hit_test_distinguishes_segments_vertical_and_horizontal() {
        for orient in [ChartOrientation::Vertical, ChartOrientation::Horizontal] {
            let mut ds = ChartDataset::new();
            let s0 = ds.push_series(SeriesData::Xy(XyColumns::new(vec![0.0], vec![40.0])));
            let s1 = ds.push_series(SeriesData::Xy(XyColumns::new(vec![0.0], vec![60.0])));
            let bar_spec = |id| SeriesSpec {
                id,
                name: format!("S{}", id.0),
                pane: PaneId::new(0),
                y_axis: AxisId::new(0),
                visibility: VisibilityMode::Visible,
                palette_index: id.0 as usize,
                style: SeriesStyle::Bar(BarStyle {
                    mode: BarMode::Stacked,
                    width_ratio: 0.7,
                    ..BarStyle::default()
                }),
            };
            let spec = ChartSpec {
                panes: vec![ChartPaneSpec {
                    id: PaneId::new(0),
                    title: "stack".into(),
                    weight: 1.0,
                    y_axes: vec![YAxisSpec::default()],
                }],
                series: vec![bar_spec(s0), bar_spec(s1)],
                x_categories: vec!["Q1".into()],
                orientation: orient,
                tooltip_trigger: TooltipTrigger::Item,
                ..ChartSpec::default()
            };
            let mut vp = ViewportState::default();
            vp.sync_full_domain(crate::viewport::compute_full_x_domain(
                &spec.series,
                &ds,
                &spec.x_categories,
            ));
            let layout =
                compute_chart_layout_for_viewport(&spec, &ds, &vp, Size::new(400.0, 300.0));
            let rects = crate::render_bars_candles::collect_bar_hit_rects(
                &spec,
                &ds,
                &layout,
                PaneId::new(0),
            );
            assert_eq!(rects.len(), 2);
            let theme = ChartTheme::light();
            for expected in &rects {
                let pt = [
                    expected.rect.x + expected.rect.width * 0.5,
                    expected.rect.y + expected.rect.height * 0.5,
                ];
                let hit = hit_test_chart(&spec, &ds, &layout, pt, &theme).expect("segment hit");
                assert_eq!(hit.series, expected.series);
            }
        }
    }
}
