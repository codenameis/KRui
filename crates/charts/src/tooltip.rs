//! Chrome Layer tooltip formatting, docked summary builder, legend items, and edge-flip layout.

use crate::data::{ChartDataset, SeriesData};
use crate::decimate::nearest_index_ordered;
use crate::ids::{ScaleKind, StrokeColor, VisibilityMode};
use crate::pane::ChartSpec;
use crate::scale::format_tick_value;
use crate::style::{SeriesSpec, SeriesStyle};
use crate::theme::{ChartTheme, color_to_css};
use crate::viewport::HoverHit;
use krui_style::Color;
use krui_ui_types::Size;

/// Legend pill entry bound in `.krui` UI via `<for each={item in chart.legend_items} key={item.id}>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegendItem {
    /// Stable series slot index.
    pub id: u32,
    /// Series display label.
    pub name: String,
    /// CSS color string for the swatch dot.
    pub color_css: String,
    /// `true` when series is currently visible.
    pub visible: bool,
}

/// Single series row inside a floating tooltip card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TooltipItem {
    /// Stable row index for `<for>`.
    pub id: u32,
    /// Series name.
    pub label: String,
    /// Formatted value string (OHLCV or scalar).
    pub value: String,
    /// CSS swatch color.
    pub color_css: String,
}

/// Snapshot emitted for Chrome Layer floating tooltip + docked bar (updated only when hover target changes).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TooltipSnapshot {
    /// Header string (`X` / category label).
    pub title: String,
    /// Per-series rows under cursor X / point.
    pub items: Vec<TooltipItem>,
    /// Single-line docked OHLC/summary readout with monospace digits (`tabular-nums`).
    pub docked_summary: String,
    /// Deduplication key `(hovered_index, hovered_series_id)` to skip redundant string clones.
    pub hover_key: Option<(usize, u32)>,
}

/// Computes Chrome floating tooltip coordinates `(x, y)` flipping left/up near viewport edges.
pub fn compute_tooltip_position(
    cursor: [f32; 2],
    stage: Size,
    card_w: f32,
    card_h: f32,
) -> [f32; 2] {
    let offset = 14.0_f32;
    let mut tx = cursor[0] + offset;
    if tx + card_w > stage.width - 8.0 {
        tx = (cursor[0] - card_w - offset).max(8.0);
    }
    let mut ty = cursor[1] + offset;
    if ty + card_h > stage.height - 8.0 {
        ty = (cursor[1] - card_h - offset).max(8.0);
    }
    [tx, ty]
}

pub(crate) fn compute_smart_tooltip_position(
    spec: &ChartSpec,
    hit: Option<&HoverHit>,
    cursor: [f32; 2],
    stage: Size,
    [card_w, card_h]: [f32; 2],
) -> [f32; 2] {
    let mut pos = compute_tooltip_position(cursor, stage, card_w, card_h);
    let Some(h) = hit else {
        return pos;
    };
    let Some(ratio) = spec.series.iter().find_map(|s| match &s.style {
        SeriesStyle::Pie(ps) if s.id == h.series && ps.inner_radius_ratio > 0.1 => {
            Some(ps.inner_radius_ratio)
        }
        _ => None,
    }) else {
        return pos;
    };
    let (dcx, dcy) = (stage.width * 0.5, stage.height * 0.5);
    let outer_r = (stage.width.min(stage.height) * 0.40).max(24.0);
    let inner_r = outer_r * ratio.clamp(0.0, 0.85) + 4.0;
    let fits_x_overlap = pos[0] < dcx + inner_r && pos[0] + card_w > dcx - inner_r;
    let fits_y_overlap = pos[1] < dcy + inner_r && pos[1] + card_h > dcy - inner_r;
    if fits_x_overlap && fits_y_overlap {
        let right_x = dcx + inner_r + 10.0;
        let left_x = dcx - inner_r - card_w - 10.0;
        if cursor[0] >= dcx && right_x + card_w <= stage.width - 8.0 {
            pos[0] = right_x;
        } else if cursor[0] < dcx && left_x >= 8.0 {
            pos[0] = left_x;
        } else {
            let above_y = dcy - inner_r - card_h - 8.0;
            let below_y = dcy + inner_r + 8.0;
            pos[1] = if cursor[1] <= dcy && above_y >= 6.0 {
                above_y
            } else if below_y + card_h <= stage.height - 6.0 {
                below_y
            } else {
                above_y.max(6.0)
            };
        }
    }
    pos
}

/// Builds a [`TooltipSnapshot`] for `hit` (returning empty summary when no active hover).
pub fn build_tooltip_snapshot(
    spec: &ChartSpec,
    dataset: &ChartDataset,
    hit: Option<&HoverHit>,
    theme: &ChartTheme,
) -> TooltipSnapshot {
    let Some(h) = hit else {
        return TooltipSnapshot::default();
    };
    let hover_key = Some((h.index, h.series.0));
    let title = format_x_title(spec, dataset, h);
    let mut items = Vec::new();
    let mut docked_parts = Vec::new();
    for (row_idx, s) in spec.series.iter().enumerate() {
        if !s.visibility.is_visible() {
            continue;
        }
        let Some(data) = dataset.get(s.id) else {
            continue;
        };
        if let Some((val_str, col)) = format_series_hover(s, data, h, theme) {
            if items.len() < 5 {
                docked_parts.push(format!("{} {}", s.name, val_str));
            }
            items.push(TooltipItem {
                id: row_idx as u32,
                label: s.name.clone(),
                value: val_str,
                color_css: color_to_css(col),
            });
        }
    }
    let docked_summary = if docked_parts.is_empty() {
        title.clone()
    } else {
        format!("{}  |  {}", title, docked_parts.join("   "))
    };
    TooltipSnapshot {
        title,
        items,
        docked_summary,
        hover_key,
    }
}

fn format_x_title(spec: &ChartSpec, dataset: &ChartDataset, hit: &HoverHit) -> String {
    if let Some(SeriesData::Pie(slices)) = dataset.get(hit.series)
        && let Some(sl) = slices.get(hit.index)
    {
        return sl.label.clone();
    }
    if let Some(SeriesData::Radar(rad)) = dataset.get(hit.series)
        && let Some(ax_name) = rad.axes().get(hit.index)
    {
        return ax_name.clone();
    }
    if let Some(SeriesData::Heatmap(grid)) = dataset.get(hit.series) {
        let cols = grid.cols().max(1);
        let r = hit.index / cols;
        let c = hit.index % cols;
        let col_lbl = spec
            .x_categories
            .get(c)
            .or_else(|| grid.x_labels().get(c))
            .cloned()
            .unwrap_or_else(|| format!("C{c}"));
        let row_lbl = spec
            .y_categories
            .get(r)
            .or_else(|| grid.y_labels().get(r))
            .cloned()
            .unwrap_or_else(|| format!("R{r}"));
        return format!("{col_lbl} · {row_lbl}");
    }
    if !hit.x_value.is_finite() {
        return "—".to_string();
    }
    let idx = hit.x_value.round() as isize;
    if idx >= 0
        && let Some(lbl) = spec.x_categories.get(idx as usize)
    {
        return lbl.clone();
    }
    format!(
        "X {}",
        format_tick_value(hit.x_value, 1.0, ScaleKind::Linear)
    )
}

fn format_series_hover(
    spec: &SeriesSpec,
    data: &SeriesData,
    hit: &HoverHit,
    theme: &ChartTheme,
) -> Option<(String, Color)> {
    let base_col = resolve_series_legend_color(spec, theme);
    match data {
        SeriesData::Xy(c) => {
            let idx = nearest_index_ordered(c.x(), c.is_x_sorted_finite(), hit.x_value)?;
            let y = c.y().get(idx).copied()?;
            let s = if y.is_finite() {
                format_scalar_compact(y)
            } else {
                "—".to_string()
            };
            Some((s, base_col))
        }
        SeriesData::Ohlc(o) => {
            let idx = nearest_index_ordered(o.time(), o.is_time_sorted_finite(), hit.x_value)?;
            if matches!(spec.style, SeriesStyle::Bar(_)) {
                return Some((
                    format_scalar_compact(o.volume().get(idx).copied()?),
                    base_col,
                ));
            }
            let (op, hi, lo, cl) = (
                o.open().get(idx).copied()?,
                o.high().get(idx).copied()?,
                o.low().get(idx).copied()?,
                o.close().get(idx).copied()?,
            );
            let col = if cl >= op {
                theme.financial.bullish
            } else {
                theme.financial.bearish
            };
            Some((
                format!(
                    "O {}  H {}  L {}  C {}",
                    format_scalar_compact(op),
                    format_scalar_compact(hi),
                    format_scalar_compact(lo),
                    format_scalar_compact(cl)
                ),
                col,
            ))
        }
        SeriesData::Band(b) => {
            let idx = nearest_index_ordered(b.x(), b.is_x_sorted_finite(), hit.x_value)?;
            Some((
                format!(
                    "{}..{}",
                    format_scalar_compact(b.lower().get(idx).copied()?),
                    format_scalar_compact(b.upper().get(idx).copied()?)
                ),
                base_col,
            ))
        }
        SeriesData::Heatmap(g) if spec.id == hit.series => {
            let v = g.values().get(hit.index).copied()?;
            Some((format_scalar_compact(v), base_col))
        }
        SeriesData::Pie(slices) if spec.id == hit.series => {
            format_pie_hover(slices, hit.index, theme)
        }
        SeriesData::Radar(r) if spec.id == hit.series => {
            let v = r.values().get(hit.index).copied()?;
            Some((format_scalar_compact(v), base_col))
        }
        _ => None,
    }
}

fn format_pie_hover(
    slices: &[crate::data::PieSlice],
    index: usize,
    theme: &ChartTheme,
) -> Option<(String, Color)> {
    let sl = slices.get(index)?;
    let total: f64 = slices
        .iter()
        .map(crate::data::PieSlice::finite_positive_value)
        .sum();
    let pct = if total.is_finite() && total > 1e-9 {
        sl.finite_positive_value() / total * 100.0
    } else {
        0.0
    };
    let col = sl.color.unwrap_or_else(|| theme.series_color(index));
    Some((
        format!("{} ({pct:.1}%)", format_scalar_compact(sl.value)),
        col,
    ))
}

/// Estimates floating tooltip card dimensions `(width, height)` to prevent right/bottom clipping.
pub fn estimate_tooltip_card_size(title: &str, items: &[TooltipItem]) -> [f32; 2] {
    let mut max_chars = title.chars().count();
    for item in items {
        let row_chars = item.label.chars().count() + item.value.chars().count() + 4;
        max_chars = max_chars.max(row_chars);
    }
    let card_w = (max_chars as f32 * 6.8 + 34.0).clamp(176.0, 356.0);
    let card_h = (40.0 + items.len().max(1) as f32 * 19.0).clamp(60.0, 224.0);
    [card_w, card_h]
}

/// Resolves swatch color for legend pills and tooltips.
pub fn resolve_series_legend_color(spec: &SeriesSpec, theme: &ChartTheme) -> Color {
    match &spec.style {
        SeriesStyle::Line(l) => match &l.color {
            StrokeColor::Solid(c) => *c,
            StrokeColor::ThemePalette(i) => theme.series_color(*i),
            StrokeColor::Threshold { above, .. } => *above,
            StrokeColor::Gradient(_) => theme.series_color(spec.palette_index),
        },
        SeriesStyle::Area(a) => match &a.color {
            StrokeColor::Solid(c) => *c,
            StrokeColor::ThemePalette(i) => theme.series_color(*i),
            StrokeColor::Threshold { above, .. } => *above,
            StrokeColor::Gradient(_) => theme.series_color(spec.palette_index),
        },
        SeriesStyle::Bar(b) => match &b.color {
            StrokeColor::Solid(c) => *c,
            StrokeColor::ThemePalette(i) => theme.series_color(*i),
            _ => theme.series_color(spec.palette_index),
        },
        SeriesStyle::Candle(_) => theme.financial.bullish,
        SeriesStyle::Band(b) => b.stroke.unwrap_or(b.fill),
        SeriesStyle::Scatter(sc) => sc.color,
        SeriesStyle::Heatmap(h) => h.high_color,
        SeriesStyle::Pie(_) => theme.series_color(spec.palette_index),
        SeriesStyle::Radar(r) => match &r.color {
            StrokeColor::Solid(c) => *c,
            StrokeColor::ThemePalette(i) => theme.series_color(*i),
            _ => theme.series_color(spec.palette_index),
        },
    }
}

/// Builds legend items for every configured series in `spec`.
pub fn build_legend_items(spec: &ChartSpec, theme: &ChartTheme) -> Vec<LegendItem> {
    spec.series
        .iter()
        .map(|s| LegendItem {
            id: s.id.0,
            name: s.name.clone(),
            color_css: color_to_css(resolve_series_legend_color(s, theme)),
            visible: s.visibility == VisibilityMode::Visible,
        })
        .collect()
}

/// Formats numeric tooltip scalars concisely with clean precision.
pub fn format_scalar_compact(v: f64) -> String {
    if !v.is_finite() {
        return "—".to_string();
    }
    let abs = v.abs();
    let step = if abs >= 1000.0 {
        1.0
    } else if abs >= 10.0 {
        0.1
    } else {
        0.01
    };
    format_tick_value(v, step, ScaleKind::Linear)
}
