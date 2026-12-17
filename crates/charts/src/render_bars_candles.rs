//! Financial `Candle` (`Solid`/`Hollow`/`HeikinAshi`), grouped/stacked `Bar`, and `Heatmap`.

use crate::data::{ChartDataset, OhlcColumns, SeriesData, XyColumns};
use crate::decimate::{decimate_ohlc_buckets, visible_index_range};
use crate::ids::{BarMode, CandleKind, StrokeColor};
use crate::pane::{ChartSpec, ComputedChartLayout, PlotRenderTarget, ResolvedAxisLayout};
use crate::render_heatmap::draw_heatmap;
use crate::scratch::{MergedOhlc, RenderScratch};
use crate::style::{BarStyle, CandleStyleConfig, SeriesSpec, SeriesStyle};
use crate::theme::ChartTheme;
use krui_style::Color;
use krui_ui_types::{BatchRect, BatchSegment, CanvasContext2D};
use std::collections::HashMap;

/// Draws all visible `Candle`, `Bar`, and `Heatmap` series using batched rect/segment primitives.
pub fn render_bars_candles_heatmaps(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    dataset: &ChartDataset,
    layout: &ComputedChartLayout,
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) {
    render_stacked_or_grouped_bars(ctx, spec, dataset, layout, theme, scratch);

    for s in &spec.series {
        if !s.visibility.is_visible() {
            continue;
        }
        let Some((pane, ax)) = layout.pane_axis(s.pane, s.y_axis) else {
            continue;
        };
        let Some(data) = dataset.get(s.id) else {
            continue;
        };
        match (&s.style, data) {
            (SeriesStyle::Candle(style), SeriesData::Ohlc(ohlc)) => {
                draw_candles(
                    ctx,
                    ohlc,
                    style,
                    PlotRenderTarget {
                        layout,
                        pane,
                        axis: ax,
                    },
                    theme,
                    scratch,
                );
            }
            (SeriesStyle::Bar(style), SeriesData::Ohlc(ohlc)) => {
                draw_ohlc_volume_bars(
                    ctx,
                    ohlc,
                    style,
                    PlotRenderTarget {
                        layout,
                        pane,
                        axis: ax,
                    },
                    theme,
                    scratch,
                );
            }
            (SeriesStyle::Heatmap(style), SeriesData::Heatmap(grid)) => {
                draw_heatmap(
                    ctx,
                    grid,
                    style,
                    PlotRenderTarget {
                        layout,
                        pane,
                        axis: ax,
                    },
                    theme,
                    scratch,
                );
            }
            _ => {}
        }
    }
}

fn draw_candles(
    ctx: &mut CanvasContext2D,
    ohlc: &OhlcColumns,
    style: &CandleStyleConfig,
    target: PlotRenderTarget<'_>,
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) {
    let PlotRenderTarget {
        layout,
        pane,
        axis: ax,
    } = target;
    let vis = visible_index_range(&ohlc.time, layout.x_domain.min, layout.x_domain.max);
    if vis.is_empty() {
        return;
    }
    decimate_ohlc_buckets(
        ohlc,
        vis,
        (layout.x_scale, layout.x_range),
        style.width_ratio,
        style.kind,
        &mut scratch.ohlc_buckets,
    );
    scratch.rects.clear();
    scratch.segments.clear();
    let top = pane.plot.y;
    let bot = pane.plot.y + pane.plot.height;

    let buckets = std::mem::take(&mut scratch.ohlc_buckets);
    for b in &buckets {
        push_single_candle_geometry(b, style, ax, theme, (top, bot), scratch);
    }
    scratch.ohlc_buckets = buckets;

    ctx.stroke_segments_batch(
        std::mem::take(&mut scratch.segments),
        style.wick_width.max(1.0),
    );
    ctx.fill_rects_batch(std::mem::take(&mut scratch.rects));
}

fn push_single_candle_geometry(
    b: &MergedOhlc,
    style: &CandleStyleConfig,
    ax: &ResolvedAxisLayout,
    theme: &ChartTheme,
    (plot_top, plot_bot): (f32, f32),
    scratch: &mut RenderScratch,
) {
    let up = b.close > b.open;
    let down = b.close < b.open;
    let col = if up {
        theme.financial.bullish
    } else if down {
        theme.financial.bearish
    } else {
        theme.financial.neutral
    };
    let y_high = ax.scale.to_px(b.high, ax.y_range).clamp(plot_top, plot_bot);
    let y_low = ax.scale.to_px(b.low, ax.y_range).clamp(plot_top, plot_bot);
    let y_open = ax.scale.to_px(b.open, ax.y_range).clamp(plot_top, plot_bot);
    let y_close = ax
        .scale
        .to_px(b.close, ax.y_range)
        .clamp(plot_top, plot_bot);
    let body_top = y_open.min(y_close);
    let body_bot = y_open.max(y_close);
    let body_h = (body_bot - body_top).max(1.25);

    if style.kind == CandleKind::Hollow && up && b.width_px >= 2.5 {
        push_hollow_candle_parts(
            b,
            (y_high, y_low, body_top, body_h),
            (col, theme.surface.plot_background),
            scratch,
        );
    } else {
        scratch.segments.push(BatchSegment {
            x1: b.x_px,
            y1: y_high,
            x2: b.x_px,
            y2: y_low,
            color: col,
        });
        scratch.rects.push(BatchRect {
            x: b.x_px - b.width_px * 0.5,
            y: body_top,
            w: b.width_px,
            h: body_h,
            color: col,
        });
    }
}

fn push_hollow_candle_parts(
    b: &MergedOhlc,
    (y_high, y_low, body_top, body_h): (f32, f32, f32, f32),
    (col, bg): (Color, Color),
    scratch: &mut RenderScratch,
) {
    if y_high < body_top {
        scratch.segments.push(BatchSegment {
            x1: b.x_px,
            y1: y_high,
            x2: b.x_px,
            y2: body_top,
            color: col,
        });
    }
    if y_low > body_top + body_h {
        scratch.segments.push(BatchSegment {
            x1: b.x_px,
            y1: body_top + body_h,
            x2: b.x_px,
            y2: y_low,
            color: col,
        });
    }
    let x0 = b.x_px - b.width_px * 0.5;
    let x1 = x0 + b.width_px;
    let y1 = body_top + body_h;
    scratch.rects.push(BatchRect {
        x: x0,
        y: body_top,
        w: b.width_px,
        h: body_h,
        color: bg,
    });
    scratch.segments.extend_from_slice(&[
        BatchSegment {
            x1: x0,
            y1: body_top,
            x2: x1,
            y2: body_top,
            color: col,
        },
        BatchSegment {
            x1,
            y1: body_top,
            x2: x1,
            y2: y1,
            color: col,
        },
        BatchSegment {
            x1,
            y1,
            x2: x0,
            y2: y1,
            color: col,
        },
        BatchSegment {
            x1: x0,
            y1,
            x2: x0,
            y2: body_top,
            color: col,
        },
    ]);
}

fn draw_ohlc_volume_bars(
    ctx: &mut CanvasContext2D,
    ohlc: &OhlcColumns,
    style: &BarStyle,
    target: PlotRenderTarget<'_>,
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) {
    let PlotRenderTarget {
        layout,
        pane,
        axis: ax,
    } = target;
    let vis = visible_index_range(&ohlc.time, layout.x_domain.min, layout.x_domain.max);
    if vis.is_empty() {
        return;
    }
    decimate_ohlc_buckets(
        ohlc,
        vis,
        (layout.x_scale, layout.x_range),
        style.width_ratio,
        CandleKind::Solid,
        &mut scratch.ohlc_buckets,
    );
    let top = pane.plot.y;
    let bot = pane.plot.y + pane.plot.height;
    let zero_y = ax.scale.to_px(0.0, ax.y_range).clamp(top, bot);
    scratch.rects.clear();
    for b in &scratch.ohlc_buckets {
        let vy = ax.scale.to_px(b.volume, ax.y_range).clamp(top, bot);
        let col = if b.close >= b.open {
            theme.financial.volume_bullish
        } else {
            theme.financial.volume_bearish
        };
        let rh = (zero_y - vy).abs().max(1.0);
        scratch.rects.push(BatchRect {
            x: b.x_px - b.width_px * 0.5,
            y: vy.min(zero_y),
            w: b.width_px,
            h: rh,
            color: col,
        });
    }
    ctx.fill_rects_batch(std::mem::take(&mut scratch.rects));
}

fn render_stacked_or_grouped_bars(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    dataset: &ChartDataset,
    layout: &ComputedChartLayout,
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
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
    scratch.rects.clear();
    let grouped_count = xy_bars
        .iter()
        .filter(|(_, b, _)| b.mode == BarMode::Grouped)
        .count()
        .max(1);
    let stacked_totals = compute_stack_totals(&xy_bars);
    let mut stack = BarStackAcc {
        totals: &stacked_totals,
        pos: HashMap::new(),
        neg: HashMap::new(),
    };
    let mut grouped_ordinal = 0_usize;

    for (s, bs, cols) in &xy_bars {
        let Some((pane, ax)) = layout.pane_axis(s.pane, s.y_axis) else {
            continue;
        };
        let color = resolve_bar_base_color(s, bs, theme);
        let bw_off =
            bar_series_width_and_offset(cols, bs, grouped_count, &mut grouped_ordinal, layout);
        emit_xy_bar_series(
            cols,
            XyBarDraw {
                style: bs,
                color,
                bar_w: bw_off.0,
                x_offset: bw_off.1,
            },
            PlotRenderTarget {
                layout,
                pane,
                axis: ax,
            },
            &mut stack,
            scratch,
        );
    }
    ctx.fill_rects_batch(std::mem::take(&mut scratch.rects));
}

struct BarStackAcc<'a> {
    totals: &'a HashMap<u64, f64>,
    pos: HashMap<u64, f64>,
    neg: HashMap<u64, f64>,
}

fn bar_series_width_and_offset(
    cols: &XyColumns,
    bs: &BarStyle,
    grouped_count: usize,
    grouped_ordinal: &mut usize,
    layout: &ComputedChartLayout,
) -> (f32, f32) {
    let vis = visible_index_range(&cols.x, layout.x_domain.min, layout.x_domain.max);
    let slot_px = compute_slot_width(cols, &vis, layout);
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
    bar_w: f32,
    x_offset: f32,
}

fn emit_xy_bar_series(
    cols: &XyColumns,
    bar: XyBarDraw<'_>,
    target: PlotRenderTarget<'_>,
    stack: &mut BarStackAcc<'_>,
    scratch: &mut RenderScratch,
) {
    let XyBarDraw {
        style: bs,
        color,
        bar_w,
        x_offset,
    } = bar;
    let PlotRenderTarget {
        layout,
        pane,
        axis: ax,
    } = target;
    let vis = visible_index_range(&cols.x, layout.x_domain.min, layout.x_domain.max);
    let horiz = layout.orientation.is_horizontal();
    let (left, right) = (pane.plot.x, pane.plot.x + pane.plot.width);
    let (top, bot) = (pane.plot.y, pane.plot.y + pane.plot.height);
    for i in vis {
        let (x, raw_y) = (cols.x[i], cols.y[i]);
        if !x.is_finite() || !raw_y.is_finite() {
            continue;
        }
        let center = layout.x_scale.to_px(x, layout.x_range) + x_offset;
        let (v0, v1) = resolve_bar_interval(x, raw_y, bs, stack);
        if horiz {
            let x0 = ax.scale.to_px(v0, ax.y_range).clamp(left, right);
            let x1 = ax.scale.to_px(v1, ax.y_range).clamp(left, right);
            scratch.rects.push(BatchRect {
                x: x0.min(x1),
                y: center - bar_w * 0.5,
                w: (x1 - x0).abs().max(1.0),
                h: bar_w,
                color,
            });
        } else {
            let y0 = ax.scale.to_px(v0, ax.y_range).clamp(top, bot);
            let y1 = ax.scale.to_px(v1, ax.y_range).clamp(top, bot);
            scratch.rects.push(BatchRect {
                x: center - bar_w * 0.5,
                y: y0.min(y1),
                w: bar_w,
                h: (y1 - y0).abs().max(1.0),
                color,
            });
        }
    }
}

fn resolve_bar_interval(
    x: f64,
    raw_y: f64,
    bs: &BarStyle,
    stack: &mut BarStackAcc<'_>,
) -> (f64, f64) {
    match bs.mode {
        BarMode::Stacked | BarMode::Stacked100Pct => {
            let key = x.to_bits() ^ ((bs.stack_group as u64) << 56);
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

fn compute_stack_totals(bars: &[(&SeriesSpec, &BarStyle, &XyColumns)]) -> HashMap<u64, f64> {
    let mut totals = HashMap::new();
    for (_, bs, cols) in bars {
        if bs.mode != BarMode::Stacked100Pct {
            continue;
        }
        for (&x, &y) in cols.x.iter().zip(cols.y.iter()) {
            if x.is_finite() && y.is_finite() {
                let key = x.to_bits() ^ ((bs.stack_group as u64) << 56);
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
) -> f32 {
    if vis.len() >= 2 {
        let p0 = layout.x_scale.to_px(cols.x[vis.start], layout.x_range);
        let p1 = layout.x_scale.to_px(cols.x[vis.start + 1], layout.x_range);
        (p1 - p0).abs().clamp(4.0, 96.0)
    } else {
        (layout.x_range.span().abs() / (cols.len().max(1) as f32)).clamp(8.0, 80.0)
    }
}
