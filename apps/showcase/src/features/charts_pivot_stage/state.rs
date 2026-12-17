//! Slim `#[state_holder]` holding `PivotChartControl` spec and `AsyncQuery` evaluation telemetry.

use crate::services::{chart_color_pack_for_state, PivotQuerySummary, ShowcaseChartDataService};
use krui::charts::{ChartOrientation, ChartTheme, PivotChartView, PivotSpec, PivotTable};
use krui::{state_holder, AsyncQuery, ColorScheme, Effect, Signal};
use krui_ui::PivotSummarySnapshot;
use std::sync::Arc;

#[state_holder]
pub struct ChartsPivotStageState {
    pub spec: Signal<PivotSpec>,
    pub theme: Signal<ChartTheme>,
    pub pivot_query: AsyncQuery<PivotQuerySummary, String>,
    pub axis_flipped: Signal<bool>,
    pub dim_summary: Signal<String>,
    pub metric_summary: Signal<String>,
    service: Arc<dyn ShowcaseChartDataService>,
}

impl ChartsPivotStageState {
    /// Creates [`ChartsPivotStageState`] and initiates initial async pivot evaluation.
    pub fn new(service: Arc<dyn ShowcaseChartDataService>) -> Self {
        let initial_spec = PivotSpec {
            row_dims: vec!["Region".to_string(), "Quarter".to_string()],
            col_dim: Some("Category".to_string()),
            value_field: "Revenue".to_string(),
            view: PivotChartView::GroupedBar,
            ..PivotSpec::default()
        };
        let sync = service.current_color_pack_event();
        let pack = chart_color_pack_for_state(sync.pack_index, sync.custom_hue);
        let scheme = if sync.dark_mode {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        let initial_theme = ChartTheme::from_color_pack(pack, scheme);
        let pivot_query = AsyncQuery::with_initial(PivotQuerySummary::default());
        pivot_query.fetch(service.evaluate_pivot_async(initial_spec.clone(), 1));

        let metric_summary = Signal::new("AsyncQuery evaluating pivot cube...".to_string());
        let pq_data = pivot_query.data;
        Effect::new(move || {
            let s = pq_data.get();
            if s.revision > 0 {
                metric_summary.set(format!(
                    "Cube: {} rows x {} cols · Total {:.0} (rev #{})",
                    s.rows, s.cols, s.grand_total, s.revision
                ));
            }
        });

        Self {
            spec: Signal::new(initial_spec),
            theme: Signal::new(initial_theme),
            pivot_query,
            axis_flipped: Signal::new(false),
            dim_summary: Signal::new("Region, Quarter".to_string()),
            metric_summary,
            service,
        }
    }

    /// Returns static clone of pivot source table for `<PivotChartControl />`.
    #[must_use]
    pub fn table_arg(&self) -> PivotTable {
        self.service.pivot_table()
    }

    /// Returns injected chart data service reference.
    #[must_use]
    pub fn service_ref(&self) -> &Arc<dyn ShowcaseChartDataService> {
        &self.service
    }

    /// Triggers 1-click Transpose on current `PivotSpec` and re-runs `AsyncQuery`.
    pub fn transpose(&self) {
        self.spec.update(PivotSpec::transpose);
        self.trigger_eval();
    }

    /// Flips chart axis orientation (`Vertical` <-> `Horizontal`).
    pub fn toggle_axis_flip(&self) {
        let mut flipped = false;
        self.spec.update(|s| {
            s.orientation = match s.orientation {
                ChartOrientation::Vertical => {
                    flipped = true;
                    ChartOrientation::Horizontal
                }
                ChartOrientation::Horizontal => {
                    flipped = false;
                    ChartOrientation::Vertical
                }
            };
        });
        self.axis_flipped.set(flipped);
        self.trigger_eval();
    }

    /// Expands BI Pivot row hierarchy one level deeper.
    pub fn drill_down(&self) {
        self.spec.update(|s| {
            if s.drill_depth + 1 < s.row_dims.len() {
                s.drill_depth += 1;
            }
        });
        self.trigger_eval();
    }

    /// Collapses BI Pivot row hierarchy one level higher.
    pub fn roll_up(&self) {
        self.spec.update(|s| {
            s.drill_depth = s.drill_depth.saturating_sub(1);
        });
        self.trigger_eval();
    }

    /// Receives updated summary snapshot from `<PivotChartControl />`.
    pub fn on_summary_changed(&self, snap: PivotSummarySnapshot) {
        self.dim_summary.set(format!(
            "{} / {} · {}",
            snap.row_dim_label, snap.col_dim_label, snap.drill_label
        ));
        self.axis_flipped.set(snap.axis_flipped);
    }

    fn trigger_eval(&self) {
        let sp = self.spec.get_untracked();
        let next_rev = self.pivot_query.data.get_untracked().revision + 1;
        self.pivot_query
            .fetch(self.service.evaluate_pivot_async(sp, next_rev));
    }
}
