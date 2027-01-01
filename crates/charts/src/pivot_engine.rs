//! Deterministic BI Pivot aggregation, sorting, normalization, and chart projection engine.

use crate::data::{ChartDataset, HeatmapGrid, PieSlice, SeriesData, XyColumns};
use crate::ids::{
    AxisId, AxisSide, BarMode, MarkerShape, MarkerVisibility, PaneId, ScaleKind, SeriesId,
    StrokeColor, TooltipTrigger, VisibilityMode,
};
use crate::pane::{ChartPaneSpec, ChartSpec, YAxisSpec};
use crate::pivot_model::{AggFn, NormalizeMode, PivotChartView, PivotSpec, PivotTable, SortOrder};
use crate::style::{
    AreaStyle, BarStyle, HeatmapStyle, LineStyle, PieStyle, PointMarker, SeriesSpec, SeriesStyle,
};
use crate::theme::{ChartTheme, rgba};
use krui_style::Color;
use std::collections::HashMap;

/// Evaluated 2D pivot matrix output (`row_labels.len() × col_labels.len()`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PivotResult {
    /// Ordered row dimension labels (`row_dims[0..=drill_depth]` joined with `" / "`).
    pub row_labels: Vec<String>,
    /// Ordered column series labels.
    pub col_labels: Vec<String>,
    /// Row-major matrix cells `[row_idx][col_idx]`.
    pub cells: Vec<Vec<f64>>,
    /// Matrix grand total across all aggregated cells.
    pub grand_total: f64,
}

/// Stateless BI pivot evaluator transforming tabular records into [`PivotResult`] and chart specs.
pub struct DataPivotEngine;

impl DataPivotEngine {
    /// Evaluates `table` under `spec`: filters -> hierarchical grouping -> aggregate -> normalize -> sort.
    pub fn evaluate(table: &PivotTable, spec: &PivotSpec) -> PivotResult {
        let Some(val_idx) = table.col_index(&spec.value_field) else {
            return PivotResult::default();
        };
        let depth = spec.drill_depth.min(spec.row_dims.len().saturating_sub(1));
        let row_cols: Option<Vec<usize>> = spec
            .row_dims
            .iter()
            .take(depth + 1)
            .map(|name| table.col_index(name))
            .collect();
        let Some(row_cols) = row_cols.filter(|c| !c.is_empty()) else {
            return PivotResult::default();
        };
        let col_idx = match spec.col_dim.as_deref() {
            Some(c) => match table.col_index(c) {
                Some(idx) => Some(idx),
                None => return PivotResult::default(),
            },
            None => None,
        };
        let Some(filter_idxs) = resolve_filters(table, spec) else {
            return PivotResult::default();
        };

        let mut row_map: HashMap<Vec<String>, usize> = HashMap::new();
        let mut col_map: HashMap<String, usize> = HashMap::new();
        let mut row_labels = Vec::new();
        let mut col_labels = Vec::new();
        let mut buckets: HashMap<(usize, usize), Vec<f64>> = HashMap::new();
        let mut all_vals = Vec::new();

        for row in &table.rows {
            if !row_matches_filters(row, &filter_idxs) {
                continue;
            }
            let val = match row.get(val_idx).and_then(|c| c.as_f64()) {
                Some(v) => v,
                None if spec.agg == AggFn::Count => 1.0,
                None => continue,
            };
            let r_parts = build_row_key_parts(row, &row_cols);
            let r_key = r_parts.join(" / ");
            let c_key = col_idx
                .and_then(|ci| row.get(ci))
                .map_or_else(|| spec.value_field.clone(), |c| c.as_dim_str());

            let r_id = *row_map.entry(r_parts).or_insert_with(|| {
                let id = row_labels.len();
                row_labels.push(r_key);
                id
            });
            let c_id = *col_map.entry(c_key.clone()).or_insert_with(|| {
                let id = col_labels.len();
                col_labels.push(c_key);
                id
            });
            buckets.entry((r_id, c_id)).or_default().push(val);
            all_vals.push(val);
        }

        if row_labels.is_empty() || col_labels.is_empty() {
            return PivotResult::default();
        }
        let mut cells = vec![vec![0.0_f64; col_labels.len()]; row_labels.len()];
        for (r, row_cells) in cells.iter_mut().enumerate().take(row_labels.len()) {
            for (c, cell) in row_cells.iter_mut().enumerate().take(col_labels.len()) {
                if let Some(vals) = buckets.get_mut(&(r, c)) {
                    *cell = reduce_bucket(vals, spec.agg);
                }
            }
        }
        let grand_total = reduce_bucket(&mut all_vals, spec.agg);

        sort_pivot_rows(&mut row_labels, &mut cells, spec.sort);
        apply_normalization(&mut cells, grand_total, spec.normalize);

        PivotResult {
            row_labels,
            col_labels,
            cells,
            grand_total,
        }
    }
}

fn resolve_filters<'a>(
    table: &PivotTable,
    spec: &'a PivotSpec,
) -> Option<Vec<(usize, &'a [String])>> {
    let mut out = Vec::new();
    for f in &spec.filters {
        if f.allowed.is_empty() {
            continue;
        }
        let ci = table.col_index(&f.column)?;
        out.push((ci, f.allowed.as_slice()));
    }
    Some(out)
}

fn row_matches_filters(
    row: &[crate::pivot_model::PivotCell],
    filters: &[(usize, &[String])],
) -> bool {
    for &(ci, allowed) in filters {
        let Some(cell) = row.get(ci) else {
            return false;
        };
        let text = cell.as_dim_str();
        if !allowed.iter().any(|a| a == &text) {
            return false;
        }
    }
    true
}

fn build_row_key_parts(row: &[crate::pivot_model::PivotCell], cols: &[usize]) -> Vec<String> {
    cols.iter()
        .map(|&ci| row.get(ci).map_or_else(String::new, |c| c.as_dim_str()))
        .collect()
}

fn reduce_bucket(vals: &mut [f64], agg: AggFn) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    match agg {
        AggFn::Sum => vals.iter().sum(),
        AggFn::Avg => vals.iter().sum::<f64>() / vals.len() as f64,
        AggFn::Count => vals.len() as f64,
        AggFn::Min => vals.iter().copied().fold(f64::INFINITY, f64::min),
        AggFn::Max => vals.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        AggFn::Median => {
            vals.sort_by(f64::total_cmp);
            let mid = vals.len() / 2;
            if vals.len() % 2 == 1 {
                vals[mid]
            } else {
                0.5 * (vals[mid - 1] + vals[mid])
            }
        }
    }
}

fn apply_normalization(cells: &mut [Vec<f64>], grand_total: f64, mode: NormalizeMode) {
    match mode {
        NormalizeMode::None => {}
        NormalizeMode::PercentOfRow => {
            for row in cells {
                let r_sum: f64 = row.iter().map(|v| v.abs()).sum();
                if r_sum > 1e-12 {
                    for cell in row {
                        *cell = (*cell / r_sum) * 100.0;
                    }
                }
            }
        }
        NormalizeMode::PercentOfTotal => {
            let abs_total: f64 = cells.iter().flatten().map(|v| v.abs()).sum();
            let denom = if abs_total > 1e-12 {
                abs_total
            } else {
                grand_total.abs()
            };
            if denom > 1e-12 {
                for row in cells {
                    for cell in row {
                        *cell = (*cell / denom) * 100.0;
                    }
                }
            }
        }
    }
}

fn sort_pivot_rows(row_labels: &mut Vec<String>, cells: &mut Vec<Vec<f64>>, sort: SortOrder) {
    if sort == SortOrder::None || row_labels.len() <= 1 {
        return;
    }
    let mut order: Vec<usize> = (0..row_labels.len()).collect();
    order.sort_by(|&a, &b| match sort {
        SortOrder::None => std::cmp::Ordering::Equal,
        SortOrder::LabelAsc => row_labels[a].cmp(&row_labels[b]),
        SortOrder::LabelDesc => row_labels[b].cmp(&row_labels[a]),
        SortOrder::ValueAsc => {
            let sa: f64 = cells[a].iter().sum();
            let sb: f64 = cells[b].iter().sum();
            sa.total_cmp(&sb)
        }
        SortOrder::ValueDesc => {
            let sa: f64 = cells[a].iter().sum();
            let sb: f64 = cells[b].iter().sum();
            sb.total_cmp(&sa)
        }
    });
    let mut old_labels: Vec<_> = std::mem::take(row_labels).into_iter().map(Some).collect();
    let mut old_cells: Vec<_> = std::mem::take(cells).into_iter().map(Some).collect();
    *row_labels = order.iter().filter_map(|&i| old_labels[i].take()).collect();
    *cells = order.iter().filter_map(|&i| old_cells[i].take()).collect();
}

impl PivotResult {
    /// Projects this pivot matrix into a renderable `(ChartSpec, ChartDataset)` for `view`.
    pub fn to_chart_model(
        &self,
        view: PivotChartView,
        title: &str,
        percent_y: bool,
    ) -> (ChartSpec, ChartDataset) {
        self.to_chart_model_oriented(
            view,
            title,
            percent_y,
            crate::ids::ChartOrientation::Vertical,
        )
    }

    /// Projects this pivot matrix with explicit axis `orientation` (`Vertical` or X↔Y `Horizontal`).
    pub fn to_chart_model_oriented(
        &self,
        view: PivotChartView,
        title: &str,
        percent_y: bool,
        orientation: crate::ids::ChartOrientation,
    ) -> (ChartSpec, ChartDataset) {
        self.to_chart_model_inner(view, title, percent_y, orientation, None)
    }

    /// Projects this pivot matrix with explicit axis `orientation` and active [`ChartTheme`] colors.
    pub fn to_chart_model_themed(
        &self,
        view: PivotChartView,
        title: &str,
        percent_y: bool,
        orientation: crate::ids::ChartOrientation,
        theme: &ChartTheme,
    ) -> (ChartSpec, ChartDataset) {
        let hm_colors = [
            theme.surface.plot_background,
            theme.series_color(0),
            theme.series_color(1),
        ];
        self.to_chart_model_inner(view, title, percent_y, orientation, Some(hm_colors))
    }

    fn to_chart_model_inner(
        &self,
        view: PivotChartView,
        title: &str,
        percent_y: bool,
        orientation: crate::ids::ChartOrientation,
        heatmap_colors: Option<[Color; 3]>,
    ) -> (ChartSpec, ChartDataset) {
        let mut dataset = ChartDataset::new();
        let pane_id = PaneId::new(0);
        let y_id = AxisId::new(0);

        match view {
            PivotChartView::Heatmap => self.build_heatmap_model(
                (pane_id, y_id),
                orientation,
                title,
                heatmap_colors,
                &mut dataset,
            ),
            PivotChartView::Pie => self.build_pie_model(pane_id, y_id, title, &mut dataset),
            _ => self.build_cartesian_model(
                view,
                (pane_id, y_id),
                (orientation, percent_y),
                title,
                &mut dataset,
            ),
        }
    }

    fn build_cartesian_model(
        &self,
        view: PivotChartView,
        (pane_id, y_id): (PaneId, AxisId),
        (orientation, percent_y): (crate::ids::ChartOrientation, bool),
        title: &str,
        dataset: &mut ChartDataset,
    ) -> (ChartSpec, ChartDataset) {
        let mut series = Vec::with_capacity(self.col_labels.len());
        let xs: Vec<f64> = (0..self.row_labels.len()).map(|i| i as f64).collect();
        for (c_idx, c_name) in self.col_labels.iter().enumerate() {
            let ys: Vec<f64> = self
                .cells
                .iter()
                .map(|r| r.get(c_idx).copied().unwrap_or(0.0))
                .collect();
            let sid = dataset.push_series(SeriesData::Xy(XyColumns::new(xs.clone(), ys)));
            let style = series_style_for_pivot_view(view, c_idx);
            series.push(SeriesSpec {
                id: sid,
                name: c_name.clone(),
                pane: pane_id,
                y_axis: y_id,
                visibility: VisibilityMode::Visible,
                palette_index: c_idx,
                style,
            });
        }
        let spec = ChartSpec {
            title: title.to_string(),
            panes: vec![ChartPaneSpec {
                id: pane_id,
                title: String::new(),
                weight: 1.0,
                y_axes: vec![YAxisSpec {
                    id: y_id,
                    side: AxisSide::Left,
                    scale_kind: ScaleKind::Linear,
                    value_suffix: if percent_y || view == PivotChartView::Stacked100Bar {
                        "%"
                    } else {
                        ""
                    },
                    ..YAxisSpec::default()
                }],
            }],
            series,
            x_categories: self.row_labels.clone(),
            orientation,
            tooltip_trigger: if matches!(
                view,
                PivotChartView::GroupedBar
                    | PivotChartView::StackedBar
                    | PivotChartView::Stacked100Bar
            ) {
                TooltipTrigger::Item
            } else {
                TooltipTrigger::AxisX
            },
            ..ChartSpec::default()
        };
        (spec, std::mem::take(dataset))
    }

    fn build_heatmap_model(
        &self,
        (pane_id, y_id): (PaneId, AxisId),
        orientation: crate::ids::ChartOrientation,
        title: &str,
        heatmap_colors: Option<[Color; 3]>,
        dataset: &mut ChartDataset,
    ) -> (ChartSpec, ChartDataset) {
        let rows = self.row_labels.len();
        let cols = self.col_labels.len();
        let mut flat = Vec::with_capacity(rows * cols);
        flat.extend(self.cells.iter().flat_map(|r| r.iter().copied()));
        let [low_color, mid_color, high_color] = heatmap_colors.unwrap_or([
            rgba(0xdb, 0xea, 0xfe, 0xff),
            rgba(0x3b, 0x82, 0xf6, 0xff),
            rgba(0x1e, 0x3a, 0x8a, 0xff),
        ]);
        let sid = dataset.push_series(SeriesData::Heatmap(
            HeatmapGrid::new(
                rows,
                cols,
                self.col_labels.clone(),
                self.row_labels.clone(),
                flat,
            )
            .with_revision(1),
        ));
        let spec = ChartSpec {
            title: title.to_string(),
            panes: vec![ChartPaneSpec {
                id: pane_id,
                title: String::new(),
                weight: 1.0,
                y_axes: vec![YAxisSpec {
                    id: y_id,
                    side: AxisSide::Left,
                    scale_kind: ScaleKind::Linear,
                    ..YAxisSpec::default()
                }],
            }],
            series: vec![SeriesSpec {
                id: sid,
                name: "Matrix".to_string(),
                pane: pane_id,
                y_axis: y_id,
                visibility: VisibilityMode::Visible,
                palette_index: 0,
                style: SeriesStyle::Heatmap(HeatmapStyle {
                    low_color,
                    mid_color,
                    high_color,
                    show_values: VisibilityMode::Visible,
                }),
            }],
            x_categories: self.col_labels.clone(),
            y_categories: self.row_labels.clone(),
            orientation,
            ..ChartSpec::default()
        };
        (spec, std::mem::take(dataset))
    }

    fn build_pie_model(
        &self,
        pane_id: PaneId,
        y_id: AxisId,
        title: &str,
        dataset: &mut ChartDataset,
    ) -> (ChartSpec, ChartDataset) {
        let slices: Vec<PieSlice> = self
            .row_labels
            .iter()
            .zip(self.cells.iter())
            .map(|(lbl, row)| PieSlice {
                label: lbl.clone(),
                value: row.iter().copied().sum::<f64>().max(0.0),
                color: None,
            })
            .collect();
        let sid: SeriesId = dataset.push_series(SeriesData::Pie(slices));
        let spec = ChartSpec {
            title: title.to_string(),
            series: vec![SeriesSpec {
                id: sid,
                name: "Distribution".to_string(),
                pane: pane_id,
                y_axis: y_id,
                visibility: VisibilityMode::Visible,
                palette_index: 0,
                style: SeriesStyle::Pie(PieStyle::default()),
            }],
            ..ChartSpec::default()
        };
        (spec, std::mem::take(dataset))
    }
}

fn series_style_for_pivot_view(view: PivotChartView, c_idx: usize) -> SeriesStyle {
    match view {
        PivotChartView::GroupedBar => SeriesStyle::Bar(BarStyle {
            color: StrokeColor::ThemePalette(c_idx),
            mode: BarMode::Grouped,
            ..BarStyle::default()
        }),
        PivotChartView::StackedBar => SeriesStyle::Bar(BarStyle {
            color: StrokeColor::ThemePalette(c_idx),
            mode: BarMode::Stacked,
            ..BarStyle::default()
        }),
        PivotChartView::Stacked100Bar => SeriesStyle::Bar(BarStyle {
            color: StrokeColor::ThemePalette(c_idx),
            mode: BarMode::Stacked100Pct,
            ..BarStyle::default()
        }),
        PivotChartView::Line => SeriesStyle::Line(LineStyle {
            color: StrokeColor::ThemePalette(c_idx),
            marker: PointMarker {
                shape: MarkerShape::Circle,
                radius: 4.0,
                visibility: MarkerVisibility::Always,
                ..PointMarker::default()
            },
            ..LineStyle::default()
        }),
        PivotChartView::Area | PivotChartView::Heatmap | PivotChartView::Pie => {
            SeriesStyle::Area(AreaStyle {
                color: StrokeColor::ThemePalette(c_idx),
                fill_alpha: 0.24,
                marker: PointMarker {
                    shape: MarkerShape::Circle,
                    radius: 3.5,
                    visibility: MarkerVisibility::Always,
                    ..PointMarker::default()
                },
                ..AreaStyle::default()
            })
        }
    }
}
