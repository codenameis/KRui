//! Stacked, grouped, and single XY bar series rendering with optional OHLC volume coloring.

use crate::data::{ChartDataset, OhlcColumns, SeriesData, XyColumns};
use crate::decimate::visible_index_range_ordered;
use crate::ids::{AxisId, BarMode, PaneId, StrokeColor};
use crate::pane::{ChartSpec, ComputedChartLayout, PlotRenderTarget};
use crate::scale::PixelRange;
use crate::style::{BarStyle, SeriesSpec, SeriesStyle};
use crate::theme::ChartTheme;
use krui_style::Color;
use krui_ui_types::{BatchRect, CanvasContext2D};
use std::collections::HashMap;

pub(super) fn render_stacked_or_grouped_bars(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    dataset: &ChartDataset,
    layout: &ComputedChartLayout,
    theme: &ChartTheme,
) {
    let xy_bars: Vec<(&SeriesSpec, &BarStyle, &XyColumns)> = spec
        .series
        .iter()
        .filter(|s| s.visibility.is_visible())
        .filter_map(|s| match (&s.style, dataset.get(s.id)) {
            (SeriesStyle::Bar(bs), Some(SeriesData::Xy(cols))) => Some((s, bs, cols)),
            _ => None,
        })
        .collect();
    if xy_bars.is_empty() {
        return;
    }
    let mut rects = Vec::new();
    let mut grouped_counts: HashMap<PaneId, usize> = HashMap::new();
    for (s, bs, _) in &xy_bars {
        if bs.mode == BarMode::Grouped {
            *grouped_counts.entry(s.pane).or_default() += 1;
        }
    }
    let stacked_totals = compute_stack_totals(&xy_bars);
    let mut stack = BarStackAcc {
        totals: &stacked_totals,
        pos: HashMap::new(),
        neg: HashMap::new(),
    };
    let mut grouped_ordinals: HashMap<PaneId, usize> = HashMap::new();

    for (s, bs, cols) in &xy_bars {
        let Some((pane, ax)) = layout.pane_axis(s.pane, s.y_axis) else {
            continue;
        };
        let color = resolve_bar_base_color(s, bs, theme);
        let linked_ohlc = bs.volume_linked_ohlc.and_then(|id| match dataset.get(id) {
            Some(SeriesData::Ohlc(o)) => Some((
                o,
                theme.financial.volume_bullish,
                theme.financial.volume_bearish,
            )),
            _ => None,
        });
        let x_range = layout.domain_range_for_pane(pane);
        let grouped_count = grouped_counts.get(&s.pane).copied().unwrap_or(1).max(1);
        let ordinal = grouped_ordinals.entry(s.pane).or_default();
        let bw_off =
            bar_series_width_and_offset(cols, bs, grouped_count, ordinal, (layout, x_range));
        emit_xy_bar_series(
            cols,
            (s.pane, s.y_axis),
            XyBarDraw {
                style: bs,
                color,
                linked_ohlc,
                bar_w: bw_off.0,
                x_offset: bw_off.1,
            },
            PlotRenderTarget {
                layout,
                pane,
                axis: ax,
            },
            &mut stack,
            &mut rects,
        );
    }
    ctx.fill_rects_batch(rects);
}

struct BarStackAcc<'a> {
    totals: &'a HashMap<(PaneId, AxisId, u8, u64), f64>,
    pos: HashMap<(PaneId, AxisId, u8, u64), f64>,
    neg: HashMap<(PaneId, AxisId, u8, u64), f64>,
}

fn bar_series_width_and_offset(
    cols: &XyColumns,
    bs: &BarStyle,
    grouped_count: usize,
    grouped_ordinal: &mut usize,
    (layout, x_range): (&ComputedChartLayout, PixelRange),
) -> (f32, f32) {
    let vis = visible_index_range_ordered(
        cols.x(),
        cols.is_x_sorted_finite(),
        layout.x_domain.min(),
        layout.x_domain.max(),
    );
    let slot_px = compute_slot_width(cols, &vis, layout, x_range);
    match bs.mode {
        BarMode::Grouped => {
            let total_w = slot_px * bs.width_ratio.clamp(0.2, 0.92);
            let bw = (total_w / grouped_count as f32).max(2.0);
            let off = -total_w * 0.5 + (*grouped_ordinal as f32 + 0.5) * bw;
            *grouped_ordinal += 1;
            (bw, off)
        }
        _ => ((slot_px * bs.width_ratio.clamp(0.2, 0.92)).max(2.0), 0.0),
    }
}

struct XyBarDraw<'a> {
    style: &'a BarStyle,
    color: Color,
    linked_ohlc: Option<(&'a OhlcColumns, Color, Color)>,
    bar_w: f32,
    x_offset: f32,
}

fn emit_xy_bar_series(
    cols: &XyColumns,
    pane_axis: (PaneId, AxisId),
    bar: XyBarDraw<'_>,
    target: PlotRenderTarget<'_>,
    stack: &mut BarStackAcc<'_>,
    rects: &mut Vec<BatchRect>,
) {
    let XyBarDraw {
        style: bs,
        color,
        linked_ohlc,
        bar_w,
        x_offset,
    } = bar;
    let PlotRenderTarget {
        layout,
        pane,
        axis: ax,
    } = target;
    let x_range = layout.domain_range_for_pane(pane);
    let vis = visible_index_range_ordered(
        cols.x(),
        cols.is_x_sorted_finite(),
        layout.x_domain.min(),
        layout.x_domain.max(),
    );
    let horiz = layout.orientation.is_horizontal();
    let (left, right) = (pane.plot.x, pane.plot.x + pane.plot.width);
    let (top, bot) = (pane.plot.y, pane.plot.y + pane.plot.height);
    for i in vis {
        let (Some(&x), Some(&raw_y)) = (cols.x().get(i), cols.y().get(i)) else {
            continue;
        };
        if !x.is_finite() || !raw_y.is_finite() {
            continue;
        }
        let bar_color = linked_ohlc.map_or(color, |(ohlc, bull, bear)| {
            match (ohlc.open().get(i), ohlc.close().get(i)) {
                (Some(&open), Some(&close)) if open.is_finite() && close.is_finite() => {
                    if close >= open {
                        bull
                    } else {
                        bear
                    }
                }
                _ => color,
            }
        });
        let center = layout.x_scale.to_px(x, x_range) + x_offset;
        let (v0, v1) = resolve_bar_interval(pane_axis, x, raw_y, bs, stack);
        if horiz {
            let x0 = ax.scale.to_px(v0, ax.y_range).clamp(left, right);
            let x1 = ax.scale.to_px(v1, ax.y_range).clamp(left, right);
            rects.push(BatchRect {
                x: x0.min(x1),
                y: center - bar_w * 0.5,
                w: (x1 - x0).abs().max(1.0),
                h: bar_w,
                color: bar_color,
            });
        } else {
            let y0 = ax.scale.to_px(v0, ax.y_range).clamp(top, bot);
            let y1 = ax.scale.to_px(v1, ax.y_range).clamp(top, bot);
            rects.push(BatchRect {
                x: center - bar_w * 0.5,
                y: y0.min(y1),
                w: bar_w,
                h: (y1 - y0).abs().max(1.0),
                color: bar_color,
            });
        }
    }
}

#[inline]
fn canonical_f64_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

fn resolve_bar_interval(
    (pane_id, axis_id): (PaneId, AxisId),
    x: f64,
    raw_y: f64,
    bs: &BarStyle,
    stack: &mut BarStackAcc<'_>,
) -> (f64, f64) {
    match bs.mode {
        BarMode::Stacked | BarMode::Stacked100Pct => {
            let key = (pane_id, axis_id, bs.stack_group, canonical_f64_bits(x));
            let denom = if bs.mode == BarMode::Stacked100Pct {
                stack.totals.get(&key).copied().unwrap_or(1.0).max(1e-9)
            } else {
                1.0
            };
            let val = if bs.mode == BarMode::Stacked100Pct {
                raw_y / denom * 100.0
            } else {
                raw_y
            };
            let acc = if val >= 0.0 {
                stack.pos.entry(key).or_insert(0.0)
            } else {
                stack.neg.entry(key).or_insert(0.0)
            };
            let prev = *acc;
            *acc += val;
            (prev, *acc)
        }
        _ => (0.0, raw_y),
    }
}

fn compute_stack_totals(
    bars: &[(&SeriesSpec, &BarStyle, &XyColumns)],
) -> HashMap<(PaneId, AxisId, u8, u64), f64> {
    let mut totals = HashMap::new();
    for (s, bs, cols) in bars {
        if bs.mode != BarMode::Stacked100Pct {
            continue;
        }
        for (&x, &y) in cols.x().iter().zip(cols.y().iter()) {
            if x.is_finite() && y.is_finite() {
                let key = (s.pane, s.y_axis, bs.stack_group, canonical_f64_bits(x));
                *totals.entry(key).or_insert(0.0) += y.abs();
            }
        }
    }
    totals
}

fn resolve_bar_base_color(spec: &SeriesSpec, bs: &BarStyle, theme: &ChartTheme) -> Color {
    match bs.color {
        StrokeColor::Solid(c) => c,
        StrokeColor::ThemePalette(i) => theme.series_color(i),
        _ => theme.series_color(spec.palette_index),
    }
}

fn compute_slot_width(
    cols: &XyColumns,
    vis: &std::ops::Range<usize>,
    layout: &ComputedChartLayout,
    x_range: PixelRange,
) -> f32 {
    if vis.len() >= 2 {
        let p0 = layout.x_scale.to_px(cols.x()[vis.start], x_range);
        let p1 = layout.x_scale.to_px(cols.x()[vis.start + 1], x_range);
        (p1 - p0).abs().clamp(4.0, 96.0)
    } else {
        (x_range.span().abs() / (cols.len().max(1) as f32)).clamp(8.0, 80.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{AxisId, SeriesId, VisibilityMode};
    use crate::pane::{compute_chart_layout_for_viewport, ChartPaneSpec, YAxisSpec};
    use crate::viewport::ViewportState;
    use krui_ui_types::{CanvasCommand, Size};

    fn make_bar_series(id: u32, pane: u32, width_ratio: f32) -> SeriesSpec {
        SeriesSpec {
            id: SeriesId::new(id),
            name: format!("s{id}"),
            pane: PaneId::new(pane),
            y_axis: AxisId::new(0),
            visibility: VisibilityMode::Visible,
            palette_index: id as usize,
            style: SeriesStyle::Bar(BarStyle {
                mode: BarMode::Grouped,
                width_ratio,
                ..BarStyle::default()
            }),
        }
    }

    #[test]
    fn grouped_bars_count_and_index_independently_per_pane() {
        let spec = ChartSpec {
            panes: vec![
                ChartPaneSpec {
                    id: PaneId::new(0),
                    title: "p0".into(),
                    weight: 1.0,
                    y_axes: vec![YAxisSpec::default()],
                },
                ChartPaneSpec {
                    id: PaneId::new(1),
                    title: "p1".into(),
                    weight: 1.0,
                    y_axes: vec![YAxisSpec::default()],
                },
            ],
            series: vec![
                make_bar_series(0, 0, 0.8),
                make_bar_series(1, 1, 0.8),
                make_bar_series(2, 1, 0.8),
            ],
            ..ChartSpec::default()
        };
        let mut dataset = ChartDataset::default();
        for _ in 0..3 {
            let _ = dataset.push_series(SeriesData::Xy(XyColumns::new(
                vec![0.0, 1.0, 2.0],
                vec![10.0, 20.0, 30.0],
            )));
        }
        let vp = ViewportState::default();
        let layout =
            compute_chart_layout_for_viewport(&spec, &dataset, &vp, Size::new(400.0, 300.0));
        let mut ctx = CanvasContext2D::with_size(400.0, 300.0);
        render_stacked_or_grouped_bars(&mut ctx, &spec, &dataset, &layout, &ChartTheme::dark());
        let rects: Vec<BatchRect> = ctx
            .into_commands()
            .into_iter()
            .flat_map(|cmd| match cmd {
                CanvasCommand::FillRectsBatch { rects } => rects,
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(rects.len(), 9);
        let p0_w = rects[0].w;
        let p1_a_w = rects[3].w;
        let p1_b_w = rects[6].w;
        assert!(
            (p0_w - p1_a_w * 2.0).abs() < 0.05,
            "pane 0 single grouped bar ({p0_w}) should be 2x pane 1 dual grouped bar ({p1_a_w})"
        );
        assert!((p1_a_w - p1_b_w).abs() < 0.05);
        assert!(
            rects[6].x > rects[3].x,
            "second grouped bar in pane 1 must sit right of first"
        );
    }

    #[test]
    fn stacked_bars_merge_positive_and_negative_zero_x_keys() {
        assert_eq!(canonical_f64_bits(0.0), canonical_f64_bits(-0.0));
        assert_ne!(canonical_f64_bits(0.0), canonical_f64_bits(1.0));
        let mut s0 = make_bar_series(0, 0, 0.8);
        let mut s1 = make_bar_series(1, 0, 0.8);
        s0.style = SeriesStyle::Bar(BarStyle {
            mode: BarMode::Stacked,
            stack_group: 1,
            ..BarStyle::default()
        });
        s1.style = SeriesStyle::Bar(BarStyle {
            mode: BarMode::Stacked,
            stack_group: 1,
            ..BarStyle::default()
        });
        let spec = ChartSpec {
            series: vec![s0, s1],
            ..ChartSpec::default()
        };
        let mut dataset = ChartDataset::default();
        let _ = dataset.push_series(SeriesData::Xy(XyColumns::new(vec![0.0], vec![10.0])));
        let _ = dataset.push_series(SeriesData::Xy(XyColumns::new(vec![-0.0], vec![15.0])));
        let vp = ViewportState::default();
        let layout =
            compute_chart_layout_for_viewport(&spec, &dataset, &vp, Size::new(400.0, 300.0));
        let mut ctx = CanvasContext2D::with_size(400.0, 300.0);
        render_stacked_or_grouped_bars(&mut ctx, &spec, &dataset, &layout, &ChartTheme::dark());
        let rects: Vec<BatchRect> = ctx
            .into_commands()
            .into_iter()
            .flat_map(|cmd| match cmd {
                CanvasCommand::FillRectsBatch { rects } => rects,
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(rects.len(), 2);
        assert!(
            (rects[1].y + rects[1].h - rects[0].y).abs() < 1.0,
            "bar at -0.0 must stack directly atop bar at +0.0: {rects:?}"
        );
    }
}
