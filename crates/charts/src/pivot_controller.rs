//! Reactive [`PivotChartController`] linking [`PivotTable`] + [`PivotSpec`] directly to [`ChartController`].

use crate::controller::ChartController;
use crate::pivot_engine::{DataPivotEngine, PivotResult};
use crate::pivot_model::{
    AggFn, NormalizeMode, PivotChartView, PivotFilter, PivotSpec, PivotTable, SortOrder,
};
use crate::theme::ChartTheme;
use crate::tooltip::format_scalar_compact;
use krui_signals::{Signal, batch};
use krui_style::ColorScheme;

/// Interactive BI pivot controller wrapping [`ChartController`] (`0` `Rc<RefCell>`, `0` `Arc<Mutex>`).
#[derive(Clone)]
pub struct PivotChartController {
    /// Relational input table.
    pub table: Signal<PivotTable>,
    /// Active pivot dimensions, filters, sort, aggregation, and view selection.
    pub spec: Signal<PivotSpec>,
    /// Latest computed pivot matrix.
    pub result: Signal<PivotResult>,
    /// Underlying 3-layer chart controller driven automatically by pivot re-evaluation.
    pub chart: ChartController,
    /// Human-readable active row dimensions summary.
    pub row_dim_label: Signal<String>,
    /// Human-readable active column split dimension summary.
    pub col_dim_label: Signal<String>,
    /// Active aggregation name (`Sum`, `Avg`, `Median`, ...).
    pub agg_label: Signal<String>,
    /// Active visualization label (`Grouped Bar`, `Heatmap`, ...).
    pub view_label: Signal<String>,
    /// Active normalization mode (`Raw`, `% Row`, `% Total`).
    pub normalize_label: Signal<String>,
    /// Drilldown status label (`Level 1/2`).
    pub drill_label: Signal<String>,
    /// Summary status badge (`N rows × M cols · Total ...`).
    pub summary_label: Signal<String>,
    /// `true` when X and Y axes are flipped horizontally.
    pub axis_flipped: Signal<bool>,
}

impl PivotChartController {
    /// Creates a new [`PivotChartController`] from `table`, `spec`, and `theme`.
    pub fn new(table: PivotTable, spec: PivotSpec, theme: ChartTheme) -> Self {
        let initial_res = DataPivotEngine::evaluate(&table, &spec);
        let pct_y = spec.normalize != NormalizeMode::None;
        let title = build_pivot_title(&spec);
        let (chart_spec, chart_data) =
            initial_res.to_chart_model_themed(spec.view, &title, pct_y, spec.orientation, &theme);
        let chart = ChartController::new(chart_spec, chart_data, theme);

        let sig_table = Signal::new(table);
        let sig_spec = Signal::new(spec.clone());
        let sig_res = Signal::new(initial_res.clone());
        let (r_lbl, c_lbl, a_lbl, v_lbl, n_lbl, d_lbl, s_lbl) =
            format_pivot_labels(&spec, &initial_res);
        let flipped = spec.orientation.is_horizontal();

        Self {
            table: sig_table,
            spec: sig_spec,
            result: sig_res,
            chart,
            row_dim_label: Signal::new(r_lbl),
            col_dim_label: Signal::new(c_lbl),
            agg_label: Signal::new(a_lbl),
            view_label: Signal::new(v_lbl),
            normalize_label: Signal::new(n_lbl),
            drill_label: Signal::new(d_lbl),
            summary_label: Signal::new(s_lbl),
            axis_flipped: Signal::new(flipped),
        }
    }

    /// Re-evaluates pivot result and pushes the updated chart model into [`Self::chart`].
    pub fn recompute(&self) {
        let spec = self.spec.get_untracked();
        let res = self
            .table
            .with_untracked(|tbl| DataPivotEngine::evaluate(tbl, &spec));
        let pct_y = spec.normalize != NormalizeMode::None;
        let title = build_pivot_title(&spec);
        let theme = self.chart.theme.get_untracked();
        let (chart_spec, chart_data) =
            res.to_chart_model_themed(spec.view, &title, pct_y, spec.orientation, &theme);
        let labels = format_pivot_labels(&spec, &res);
        let flipped = spec.orientation.is_horizontal();

        self.chart.set_model(chart_spec, chart_data, true);
        let this = self.clone();
        batch(move || {
            this.result.set(res);
            this.row_dim_label.set(labels.0);
            this.col_dim_label.set(labels.1);
            this.agg_label.set(labels.2);
            this.view_label.set(labels.3);
            this.normalize_label.set(labels.4);
            this.drill_label.set(labels.5);
            this.summary_label.set(labels.6);
            this.axis_flipped.set(flipped);
        });
    }

    /// Replaces row grouping dimensions and recomputes.
    pub fn set_row_dims(&self, dims: Vec<String>) {
        self.spec.update(|s| {
            s.row_dims = dims;
            s.drill_depth = s.drill_depth.min(s.row_dims.len().saturating_sub(1));
        });
        self.recompute();
    }

    /// Sets column split dimension (`None` = single series) and recomputes.
    pub fn set_col_dim(&self, dim: Option<String>) {
        self.spec.update(|s| s.col_dim = dim);
        self.recompute();
    }

    /// Changes numeric value measure column and recomputes.
    pub fn set_value_field(&self, field: impl Into<String>) {
        let field = field.into();
        self.spec.update(|s| s.value_field = field);
        self.recompute();
    }

    /// Sets aggregation operator and recomputes.
    pub fn set_agg(&self, agg: AggFn) {
        self.spec.update(|s| s.agg = agg);
        self.recompute();
    }

    /// Sets chart visualization type (`GroupedBar`/`StackedBar`/`Line`/`Heatmap`/`Pie`, etc.).
    pub fn set_view(&self, view: PivotChartView) {
        self.spec.update(|s| s.view = view);
        self.recompute();
    }

    /// Sets normalization mode (`Raw` / `% Row` / `% Total`).
    pub fn set_normalize(&self, mode: NormalizeMode) {
        self.spec.update(|s| s.normalize = mode);
        self.recompute();
    }

    /// Sets row sort order.
    pub fn set_sort(&self, sort: SortOrder) {
        self.spec.update(|s| s.sort = sort);
        self.recompute();
    }

    /// Sets active row inclusion filters and recomputes.
    pub fn set_filters(&self, filters: Vec<PivotFilter>) {
        self.spec.update(|s| s.filters = filters);
        self.recompute();
    }

    /// Flips X and Y axes (`Vertical` <-> `Horizontal`) without altering row/column aggregation.
    pub fn toggle_axis_flip(&self) {
        self.spec
            .update(|s| s.orientation = s.orientation.toggled());
        self.recompute();
    }

    /// Swaps primary row dimension ↔ column dimension cleanly in one click.
    pub fn transpose(&self) {
        self.spec.update(|s| s.transpose());
        self.recompute();
    }

    /// Expands hierarchical row grouping one level deeper.
    pub fn drill_down(&self) {
        self.spec.update(|s| {
            let max_d = s.row_dims.len().saturating_sub(1);
            s.drill_depth = (s.drill_depth + 1).min(max_d);
        });
        self.recompute();
    }

    /// Collapses hierarchical row grouping one level up.
    pub fn roll_up(&self) {
        self.spec
            .update(|s| s.drill_depth = s.drill_depth.saturating_sub(1));
        self.recompute();
    }

    /// Updates underlying chart theme and refreshes theme-derived heatmap ramps.
    pub fn apply_chart_theme(&self, theme: ChartTheme) {
        self.chart.apply_chart_theme(theme);
        self.refresh_heatmap_ramp(&theme);
    }

    /// Syncs light/dark theme to KRui `ColorScheme` and refreshes theme-derived heatmap ramps.
    pub fn sync_color_scheme(&self, scheme: ColorScheme) {
        self.chart.sync_color_scheme(scheme);
        let theme = self.chart.theme.get_untracked();
        self.refresh_heatmap_ramp(&theme);
    }

    fn refresh_heatmap_ramp(&self, theme: &ChartTheme) {
        if self
            .spec
            .with_untracked(|s| s.view != PivotChartView::Heatmap)
        {
            return;
        }
        self.chart.spec.update(|sp| {
            for s in &mut sp.series {
                if let crate::style::SeriesStyle::Heatmap(hm) = &mut s.style {
                    hm.low_color = theme.surface.plot_background;
                    hm.mid_color = theme.series_color(0);
                    hm.high_color = theme.series_color(1);
                }
            }
        });
    }
}

fn build_pivot_title(spec: &PivotSpec) -> String {
    let depth = spec.drill_depth.min(spec.row_dims.len().saturating_sub(1));
    let rows = spec
        .row_dims
        .iter()
        .take(depth + 1)
        .cloned()
        .collect::<Vec<_>>()
        .join(" / ");
    let cols = spec.col_dim.as_deref().unwrap_or("—");
    format!(
        "{} ({}) by {} × {}",
        spec.value_field,
        spec.agg.label(),
        rows,
        cols
    )
}

fn format_pivot_labels(
    spec: &PivotSpec,
    res: &PivotResult,
) -> (String, String, String, String, String, String, String) {
    let depth = spec.drill_depth.min(spec.row_dims.len().saturating_sub(1));
    let rows_active = spec
        .row_dims
        .iter()
        .take(depth + 1)
        .cloned()
        .collect::<Vec<_>>()
        .join(" > ");
    let col_str = spec.col_dim.clone().unwrap_or_else(|| "None".to_string());
    let total_levels = spec.row_dims.len().max(1);
    let drill = format!("Drill {}/{total_levels}", depth + 1);
    let summary = format!(
        "{}×{} matrix · Total {} ({})",
        res.row_labels.len(),
        res.col_labels.len(),
        format_scalar_compact(res.grand_total),
        spec.normalize.label()
    );
    (
        rows_active,
        col_str,
        spec.agg.label().to_string(),
        spec.view.label().to_string(),
        spec.normalize.label().to_string(),
        drill,
        summary,
    )
}
