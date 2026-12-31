//! Financial `Candle` (`Solid`/`Hollow`/`HeikinAshi`), grouped/stacked `Bar`, and `Heatmap`.

mod bars;
pub(crate) use self::bars::{BarHitCandidate, collect_bar_hit_rects};

use crate::data::{ChartDataset, OhlcColumns, SeriesData};
use crate::decimate::{decimate_ohlc_buckets, visible_index_range_ordered};
use crate::ids::CandleKind;
use crate::pane::{ChartSpec, ComputedChartLayout, PlotRenderTarget};
use crate::render_heatmap::draw_heatmap;
use crate::scratch::{MergedOhlc, RenderScratch};
use crate::style::{BarStyle, CandleStyleConfig, SeriesStyle};
use crate::theme::ChartTheme;
use bars::render_stacked_or_grouped_bars;
use krui_style::Color;
use krui_ui_types::{BatchRect, BatchSegment, CanvasContext2D};

/// Draws all visible `Candle`, `Bar`, and `Heatmap` series using batched rect/segment primitives.
pub fn render_bars_candles_heatmaps(
    ctx: &mut CanvasContext2D,
    spec: &ChartSpec,
    dataset: &ChartDataset,
    layout: &ComputedChartLayout,
    theme: &ChartTheme,
    scratch: &mut RenderScratch,
) {
    render_stacked_or_grouped_bars(ctx, spec, dataset, layout, theme);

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
    let PlotRenderTarget { layout, pane, .. } = target;
    let vis = visible_index_range_ordered(
        ohlc.time(),
        ohlc.is_time_sorted_finite(),
        layout.x_domain.min(),
        layout.x_domain.max(),
    );
    if vis.is_empty() {
        return;
    }
    let x_range = layout.domain_range_for_pane(pane);
    decimate_ohlc_buckets(
        ohlc,
        vis,
        (layout.x_scale, x_range),
        style.width_ratio,
        style.kind,
        &mut scratch.ohlc_buckets,
    );
    let mut rects = Vec::with_capacity(scratch.ohlc_buckets.len());
    let mut wick_segments = Vec::with_capacity(scratch.ohlc_buckets.len().saturating_mul(2));
    let mut outline_segments = Vec::new();

    for b in &scratch.ohlc_buckets {
        push_single_candle_geometry(
            b,
            style,
            target,
            theme,
            (&mut rects, &mut wick_segments, &mut outline_segments),
        );
    }

    let stroke_w = style.wick_width.max(1.0);
    ctx.stroke_segments_batch(wick_segments, stroke_w);
    ctx.fill_rects_batch(rects);
    if !outline_segments.is_empty() {
        ctx.stroke_segments_batch(outline_segments, stroke_w);
    }
}

fn push_single_candle_geometry(
    b: &MergedOhlc,
    style: &CandleStyleConfig,
    target: PlotRenderTarget<'_>,
    theme: &ChartTheme,
    (rects, wicks, outlines): (
        &mut Vec<BatchRect>,
        &mut Vec<BatchSegment>,
        &mut Vec<BatchSegment>,
    ),
) {
    if !(b.x_px.is_finite()
        && b.width_px.is_finite()
        && b.open.is_finite()
        && b.high.is_finite()
        && b.low.is_finite()
        && b.close.is_finite())
    {
        return;
    }
    let ax = target.axis;
    let horiz = target.is_horizontal();
    let (v_min, v_max) = target.value_bounds();
    let up = b.close > b.open;
    let down = b.close < b.open;
    let col = if up {
        theme.financial.bullish
    } else if down {
        theme.financial.bearish
    } else {
        theme.financial.neutral
    };
    let v_high = ax.scale.to_px(b.high, ax.y_range).clamp(v_min, v_max);
    let v_low = ax.scale.to_px(b.low, ax.y_range).clamp(v_min, v_max);
    let v_open = ax.scale.to_px(b.open, ax.y_range).clamp(v_min, v_max);
    let v_close = ax.scale.to_px(b.close, ax.y_range).clamp(v_min, v_max);
    let body_lo = v_open.min(v_close);
    let body_span = (v_open.max(v_close) - body_lo).max(1.25);

    if style.kind == CandleKind::Hollow && up && b.width_px >= 2.5 {
        push_hollow_candle_parts(
            (b.x_px, b.width_px),
            (v_high, v_low, body_lo, body_span),
            (col, theme.surface.plot_background),
            horiz,
            (rects, wicks, outlines),
        );
    } else if horiz {
        wicks.push(BatchSegment {
            x1: v_high,
            y1: b.x_px,
            x2: v_low,
            y2: b.x_px,
            color: col,
        });
        rects.push(BatchRect {
            x: body_lo,
            y: b.x_px - b.width_px * 0.5,
            w: body_span,
            h: b.width_px,
            color: col,
        });
    } else {
        wicks.push(BatchSegment {
            x1: b.x_px,
            y1: v_high,
            x2: b.x_px,
            y2: v_low,
            color: col,
        });
        rects.push(BatchRect {
            x: b.x_px - b.width_px * 0.5,
            y: body_lo,
            w: b.width_px,
            h: body_span,
            color: col,
        });
    }
}

fn push_hollow_candle_parts(
    (dom_px, width_px): (f32, f32),
    (v_high, v_low, body_lo, body_span): (f32, f32, f32, f32),
    (col, bg): (Color, Color),
    horiz: bool,
    (rects, wicks, outlines): (
        &mut Vec<BatchRect>,
        &mut Vec<BatchSegment>,
        &mut Vec<BatchSegment>,
    ),
) {
    let body_hi = body_lo + body_span;
    let w_lo = v_high.min(v_low);
    let w_hi = v_high.max(v_low);
    let c0 = dom_px - width_px * 0.5;
    let c1 = c0 + width_px;
    let map = |d: f32, v: f32| if horiz { (v, d) } else { (d, v) };
    if w_lo < body_lo {
        let (x1, y1) = map(dom_px, w_lo);
        let (x2, y2) = map(dom_px, body_lo);
        wicks.push(BatchSegment {
            x1,
            y1,
            x2,
            y2,
            color: col,
        });
    }
    if w_hi > body_hi {
        let (x1, y1) = map(dom_px, body_hi);
        let (x2, y2) = map(dom_px, w_hi);
        wicks.push(BatchSegment {
            x1,
            y1,
            x2,
            y2,
            color: col,
        });
    }
    let (rx, ry) = map(c0, body_lo);
    let (rw, rh) = if horiz {
        (body_span, width_px)
    } else {
        (width_px, body_span)
    };
    rects.push(BatchRect {
        x: rx,
        y: ry,
        w: rw,
        h: rh,
        color: bg,
    });
    let corners = [
        map(c0, body_lo),
        map(c1, body_lo),
        map(c1, body_hi),
        map(c0, body_hi),
    ];
    for (a, b) in [
        (corners[0], corners[1]),
        (corners[1], corners[2]),
        (corners[2], corners[3]),
        (corners[3], corners[0]),
    ] {
        outlines.push(BatchSegment {
            x1: a.0,
            y1: a.1,
            x2: b.0,
            y2: b.1,
            color: col,
        });
    }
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
    let vis = visible_index_range_ordered(
        ohlc.time(),
        ohlc.is_time_sorted_finite(),
        layout.x_domain.min(),
        layout.x_domain.max(),
    );
    if vis.is_empty() {
        return;
    }
    let x_range = layout.domain_range_for_pane(pane);
    decimate_ohlc_buckets(
        ohlc,
        vis,
        (layout.x_scale, x_range),
        style.width_ratio,
        CandleKind::Solid,
        &mut scratch.ohlc_buckets,
    );
    let horiz = target.is_horizontal();
    let (v_min, v_max) = target.value_bounds();
    let zero_v = ax.scale.to_px(0.0, ax.y_range).clamp(v_min, v_max);
    let mut rects = Vec::with_capacity(scratch.ohlc_buckets.len());
    for b in &scratch.ohlc_buckets {
        if !(b.x_px.is_finite() && b.width_px.is_finite() && b.volume.is_finite()) {
            continue;
        }
        let vol_v = ax.scale.to_px(b.volume, ax.y_range).clamp(v_min, v_max);
        let col = if b.close >= b.open {
            theme.financial.volume_bullish
        } else {
            theme.financial.volume_bearish
        };
        let span = (zero_v - vol_v).abs().max(1.0);
        let (x, y, w, h) = if horiz {
            (
                vol_v.min(zero_v),
                b.x_px - b.width_px * 0.5,
                span,
                b.width_px,
            )
        } else {
            (
                b.x_px - b.width_px * 0.5,
                vol_v.min(zero_v),
                b.width_px,
                span,
            )
        };
        rects.push(BatchRect {
            x,
            y,
            w,
            h,
            color: col,
        });
    }
    ctx.fill_rects_batch(rects);
}
