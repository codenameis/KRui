//! Slim `#[state_holder]` for Tab 3 (`BI Pivot Studio`) dimension, aggregation, norm, and view selectors.

use crate::services::{
    PivotAggKind, PivotColPreset, PivotNormKind, PivotRowPreset, PivotViewKind,
    ShowcaseChartDataService,
};
use krui::{state_holder, Signal};
use std::sync::Arc;

#[state_holder]
pub struct ChartsPivotState {
    pub row_preset: Signal<PivotRowPreset>,
    pub col_preset: Signal<PivotColPreset>,
    pub agg: Signal<PivotAggKind>,
    pub norm: Signal<PivotNormKind>,
    pub view: Signal<PivotViewKind>,
    service: Arc<dyn ShowcaseChartDataService>,
}

impl ChartsPivotState {
    /// Creates [`ChartsPivotState`] wired to [`ShowcaseChartDataService`].
    pub fn new(service: Arc<dyn ShowcaseChartDataService>) -> Self {
        Self {
            row_preset: Signal::new(PivotRowPreset::RegionQuarter),
            col_preset: Signal::new(PivotColPreset::Category),
            agg: Signal::new(PivotAggKind::Sum),
            norm: Signal::new(PivotNormKind::Raw),
            view: Signal::new(PivotViewKind::Grouped),
            service,
        }
    }

    /// Switches BI Pivot row hierarchy preset.
    pub fn set_row_preset(&self, preset: PivotRowPreset) {
        self.row_preset.set(preset);
        let _ = &self.service;
    }

    /// Switches BI Pivot column split dimension preset.
    pub fn set_col_preset(&self, preset: PivotColPreset) {
        self.col_preset.set(preset);
    }

    /// Switches BI Pivot value aggregation operator.
    pub fn set_agg(&self, agg_kind: PivotAggKind) {
        self.agg.set(agg_kind);
    }

    /// Switches BI Pivot normalization mode.
    pub fn set_normalize(&self, norm_kind: PivotNormKind) {
        self.norm.set(norm_kind);
    }

    /// Switches BI Pivot chart visualization kind.
    pub fn set_view(&self, view_kind: PivotViewKind) {
        self.view.set(view_kind);
    }
}
