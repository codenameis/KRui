//! Multi-pane chart layout solver and visible-range Y-domain fitting.

use super::{
    ChartPaneSpec, ChartSpec, ComputedChartLayout, PaneRects, ResolvedAxisLayout, YAxisSpec,
};
use crate::data::{ChartDataset, SeriesData};
use crate::decimate::visible_index_range_ordered;
use crate::ids::{AxisId, AxisSide, MinimapMode, PaneId};
use crate::scale::{Domain, PixelRange, Scale};
use crate::style::SeriesStyle;
use crate::theme::ChartTheme;
use crate::viewport::{ViewportState, compute_full_x_domain};
use krui_style::LayoutRect;
use krui_ui_types::Size;
use std::collections::HashMap;

/// Computes full multi-pane layout and auto-fitted Y domains for visible X data.
pub fn compute_chart_layout(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    x_domain: Domain,
    size: Size,
    _theme: &ChartTheme,
) -> ComputedChartLayout {
    let norm_x = Domain::normalized(x_domain.min(), x_domain.max());
    let zoomed = match spec.minimap {
        MinimapMode::Hidden | MinimapMode::Always => false,
        MinimapMode::AutoWhenZoomed => {
            let full = compute_full_x_domain(&spec.series, dataset, &spec.x_categories);
            full.span() > 1e-9 && norm_x.span() < full.span() * 0.995
        }
    };
    compute_chart_layout_inner(spec, dataset, norm_x, zoomed, size)
}

pub(crate) fn compute_chart_layout_for_viewport(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    vp: &ViewportState,
    size: Size,
) -> ComputedChartLayout {
    let norm_x = Domain::normalized(vp.x_domain.min(), vp.x_domain.max());
    compute_chart_layout_inner(spec, dataset, norm_x, vp.is_zoomed(), size)
}

fn compute_chart_layout_inner(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    norm_x: Domain,
    zoomed: bool,
    size: Size,
) -> ComputedChartLayout {
    let w = size.width.max(120.0);
    let h = size.height.max(100.0);
    let show_minimap =
        spec.minimap.is_visible(zoomed) && !spec.orientation.is_horizontal() && h >= 180.0;
    let (left_pad, right_pad, top_pad, mut bottom_pad) = compute_stage_margins(spec);
    if show_minimap {
        bottom_pad += 52.0;
    }
    let pane_gap = 8.0_f32;
    let plot_x = left_pad;
    let plot_w = (w - left_pad - right_pad).max(40.0);
    let avail_h = (h - top_pad - bottom_pad).max(40.0);
    let pane_count = spec.panes.len().max(1);
    let usable_h = (avail_h - pane_gap * (pane_count.saturating_sub(1) as f32)).max(30.0);
    let safe_weight = |w: f32| if w.is_finite() { w.max(0.1) } else { 1.0 };
    let total_weight: f32 = spec
        .panes
        .iter()
        .map(|p| safe_weight(p.weight))
        .sum::<f32>()
        .max(0.1);
    let first_h = spec
        .panes
        .first()
        .map_or(usable_h, |p| {
            usable_h * (safe_weight(p.weight) / total_weight)
        })
        .max(20.0);
    let x_range = if spec.orientation.is_horizontal() {
        PixelRange {
            start: top_pad,
            end: top_pad + first_h,
        }
    } else {
        PixelRange {
            start: plot_x,
            end: plot_x + plot_w,
        }
    };
    let x_scale = Scale::Linear(norm_x);
    let panes_out = build_pane_rects_list(
        spec,
        dataset,
        norm_x,
        (plot_x, top_pad, plot_w, w),
        (usable_h, total_weight, pane_gap),
    );
    let minimap_rect = show_minimap.then_some(LayoutRect {
        x: plot_x,
        y: h - 50.0,
        width: plot_w,
        height: 44.0,
    });
    ComputedChartLayout {
        canvas_size: Size::new(w, h),
        orientation: spec.orientation,
        x_scale,
        x_range,
        x_domain: norm_x,
        minimap_rect,
        panes: panes_out,
    }
}

fn build_pane_rects_list(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    norm_x: Domain,
    (plot_x, top_pad, plot_w, w): (f32, f32, f32, f32),
    (usable_h, total_weight, pane_gap): (f32, f32, f32),
) -> Vec<PaneRects> {
    let mut panes_out = Vec::with_capacity(spec.panes.len());
    let mut cur_y = top_pad;
    let safe_weight = |w: f32| if w.is_finite() { w.max(0.1) } else { 1.0 };
    for pane in &spec.panes {
        let ph = usable_h * (safe_weight(pane.weight) / total_weight);
        let plot_rect = LayoutRect {
            x: plot_x,
            y: cur_y,
            width: plot_w,
            height: ph.max(20.0),
        };
        let outer_rect = LayoutRect {
            x: 0.0,
            y: cur_y,
            width: w,
            height: ph.max(20.0),
        };
        let axes = resolve_pane_axes(spec, dataset, pane, norm_x, plot_rect);
        panes_out.push(PaneRects {
            id: pane.id,
            title: pane.title.clone(),
            outer: outer_rect,
            plot: plot_rect,
            axes,
        });
        cur_y += ph + pane_gap;
    }
    panes_out
}

fn compute_stage_margins(spec: &ChartSpec) -> (f32, f32, f32, f32) {
    let horiz = spec.orientation.is_horizontal();
    let has_left = spec
        .panes
        .iter()
        .any(|p| p.y_axes.iter().any(|a| a.side == AxisSide::Left));
    let has_right = spec
        .panes
        .iter()
        .any(|p| p.y_axes.iter().any(|a| a.side == AxisSide::Right));
    let need_cat_left = !spec.y_categories.is_empty() || (horiz && !spec.x_categories.is_empty());
    let left_pad = if need_cat_left {
        86.0
    } else if has_left || horiz {
        56.0
    } else {
        14.0
    };
    let right_pad = if has_right && !horiz { 62.0 } else { 20.0 };
    (left_pad, right_pad, 12.0, if horiz { 28.0 } else { 26.0 })
}

fn resolve_pane_axes(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    pane: &ChartPaneSpec,
    x_domain: Domain,
    plot_rect: LayoutRect,
) -> Vec<ResolvedAxisLayout> {
    pane.y_axes
        .iter()
        .map(|ax| {
            let r0 = if ax.height_ratio[0].is_finite() {
                ax.height_ratio[0].clamp(0.0, 0.95)
            } else {
                0.0
            };
            let r1 = if ax.height_ratio[1].is_finite() {
                ax.height_ratio[1].clamp(r0 + 0.05, 1.0)
            } else {
                1.0
            };
            let y_range = if spec.orientation.is_horizontal() {
                PixelRange {
                    start: plot_rect.x + plot_rect.width * r0,
                    end: plot_rect.x + plot_rect.width * r1,
                }
            } else {
                let bottom_y = plot_rect.y + plot_rect.height * (1.0 - r0);
                let top_y = plot_rect.y + plot_rect.height * (1.0 - r1);
                PixelRange {
                    start: bottom_y,
                    end: top_y,
                }
            };
            let domain = ax
                .fixed_domain
                .unwrap_or_else(|| compute_axis_y_domain(spec, dataset, pane.id, ax, x_domain));
            let scale = Scale::from_kind(ax.scale_kind, domain, ax.percent_anchor);
            ResolvedAxisLayout {
                id: ax.id,
                side: ax.side,
                scale_kind: ax.scale_kind,
                value_suffix: ax.value_suffix,
                y_range,
                domain,
                scale,
            }
        })
        .collect()
}

fn compute_axis_y_domain(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    pane_id: PaneId,
    ax: &YAxisSpec,
    x_domain: Domain,
) -> Domain {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut include_zero, mut stacked_100) = (false, false);
    let mut stacked_pos: HashMap<(u8, u64), f64> = HashMap::new();
    let mut stacked_neg: HashMap<(u8, u64), f64> = HashMap::new();
    let mut s100_pos: HashMap<(u8, u64), f64> = HashMap::new();
    let mut s100_neg: HashMap<(u8, u64), f64> = HashMap::new();
    for s in &spec.series {
        if s.pane != pane_id || s.y_axis != ax.id || !s.visibility.is_visible() {
            continue;
        }
        let Some(data) = dataset.get(s.id) else {
            continue;
        };
        if let SeriesStyle::Bar(ref b) = s.style {
            include_zero = true;
            if b.mode == crate::ids::BarMode::Stacked100Pct {
                stacked_100 = true;
                if let SeriesData::Xy(col) = data {
                    accumulate_stacked_bar_sums(
                        col,
                        b.stack_group,
                        x_domain,
                        &mut s100_pos,
                        &mut s100_neg,
                    );
                }
                continue;
            }
            if b.mode == crate::ids::BarMode::Stacked
                && let SeriesData::Xy(col) = data
            {
                accumulate_stacked_bar_sums(
                    col,
                    b.stack_group,
                    x_domain,
                    &mut stacked_pos,
                    &mut stacked_neg,
                );
                continue;
            }
        } else if matches!(s.style, SeriesStyle::Area(_)) {
            include_zero = true;
        }
        accumulate_series_y_bounds(data, &s.style, x_domain, &mut lo, &mut hi);
    }
    if stacked_100 {
        return stacked_100_domain(&s100_pos, &s100_neg);
    }
    for v in stacked_pos.values().chain(stacked_neg.values()) {
        if v.is_finite() {
            lo = lo.min(*v);
            hi = hi.max(*v);
        }
    }
    expand_bounds_with_reference_zones(&spec.reference_zones, pane_id, ax.id, &mut lo, &mut hi);
    finalize_axis_domain(lo, hi, ax, include_zero)
}

fn finalize_axis_domain(mut lo: f64, mut hi: f64, ax: &YAxisSpec, include_zero: bool) -> Domain {
    if !lo.is_finite() || !hi.is_finite() {
        return Domain::normalized(0.0, 100.0);
    }
    if ax.scale_kind == crate::ids::ScaleKind::Percent {
        let anchor = if ax.percent_anchor.is_finite() && ax.percent_anchor.abs() > 1e-12 {
            ax.percent_anchor
        } else {
            1.0
        };
        let p_lo = (lo / anchor - 1.0) * 100.0;
        let p_hi = (hi / anchor - 1.0) * 100.0;
        lo = p_lo.min(p_hi);
        hi = p_lo.max(p_hi);
    }
    if include_zero {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    let dom = Domain::normalized(lo, hi).padded(0.06);
    if include_zero && lo >= 0.0 {
        Domain::normalized(0.0, dom.max())
    } else {
        dom
    }
}

fn stacked_100_domain(pos: &HashMap<(u8, u64), f64>, neg: &HashMap<(u8, u64), f64>) -> Domain {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for key in pos.keys().chain(neg.keys()) {
        let p = pos.get(key).copied().unwrap_or(0.0);
        let n = neg.get(key).copied().unwrap_or(0.0);
        let total = p + n.abs();
        if total > 1e-9 && total.is_finite() {
            lo = lo.min((n / total) * 100.0).min(0.0);
            hi = hi.max((p / total) * 100.0).max(0.0);
        }
    }
    if lo.is_finite() && hi.is_finite() {
        Domain::normalized(lo, hi)
    } else {
        Domain::normalized(0.0, 100.0)
    }
}

fn expand_bounds_with_reference_zones(
    zones: &[crate::style::ReferenceZone],
    pane_id: PaneId,
    axis_id: AxisId,
    lo: &mut f64,
    hi: &mut f64,
) {
    for rz in zones {
        if rz.pane != pane_id || rz.y_axis != axis_id {
            continue;
        }
        for bound in [rz.y_min, rz.y_max]
            .into_iter()
            .flatten()
            .filter(|v| v.is_finite())
        {
            *lo = lo.min(bound);
            *hi = hi.max(bound);
        }
    }
}

fn accumulate_stacked_bar_sums(
    col: &crate::data::XyColumns,
    group: u8,
    x_domain: Domain,
    pos: &mut HashMap<(u8, u64), f64>,
    neg: &mut HashMap<(u8, u64), f64>,
) {
    let vis = visible_index_range_ordered(
        col.x(),
        col.is_x_sorted_finite(),
        x_domain.min(),
        x_domain.max(),
    );
    for i in vis {
        let (Some(&x), Some(&y)) = (col.x().get(i), col.y().get(i)) else {
            continue;
        };
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        let bits = if x == 0.0 {
            0.0_f64.to_bits()
        } else {
            x.to_bits()
        };
        let key = (group, bits);
        if y >= 0.0 {
            *pos.entry(key).or_insert(0.0) += y;
        } else {
            *neg.entry(key).or_insert(0.0) += y;
        }
    }
}

fn accumulate_series_y_bounds(
    data: &SeriesData,
    style: &SeriesStyle,
    x_domain: Domain,
    lo: &mut f64,
    hi: &mut f64,
) {
    match data {
        SeriesData::Xy(col) => {
            let vis = visible_index_range_ordered(
                col.x(),
                col.is_x_sorted_finite(),
                x_domain.min(),
                x_domain.max(),
            );
            if let Some((a, b)) = col.y_bounds_in(vis) {
                *lo = lo.min(a);
                *hi = hi.max(b);
            }
        }
        SeriesData::Ohlc(ohlc) => {
            let vis = visible_index_range_ordered(
                ohlc.time(),
                ohlc.is_time_sorted_finite(),
                x_domain.min(),
                x_domain.max(),
            );
            let bounds = match style {
                SeriesStyle::Bar(_) => ohlc.volume_bounds_in(vis),
                _ => ohlc.price_bounds_in(vis),
            };
            if let Some((a, b)) = bounds {
                *lo = lo.min(a);
                *hi = hi.max(b);
            }
        }
        SeriesData::Band(band) => {
            let vis = visible_index_range_ordered(
                band.x(),
                band.is_x_sorted_finite(),
                x_domain.min(),
                x_domain.max(),
            );
            if let Some((a, b)) = band.y_bounds_in(vis) {
                *lo = lo.min(a);
                *hi = hi.max(b);
            }
        }
        SeriesData::Heatmap(g) => {
            *lo = lo.min(-0.5);
            *hi = hi.max((g.rows().max(1) as f64) - 0.5);
        }
        SeriesData::Pie(_) | SeriesData::Radar(_) => {}
    }
}
