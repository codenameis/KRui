//! Track 1 state holder for Tab 3 (`BI Pivot Studio`) on the `Chart` page.

use super::enums::{
    PivotAggKind, PivotAggOptionRow, PivotColOptionRow, PivotColPreset, PivotNormKind,
    PivotNormOptionRow, PivotRowOptionRow, PivotRowPreset, PivotViewKind, PivotViewOptionRow,
};
use krui::charts::*;
use krui::*;

fn build_row_options() -> Vec<PivotRowOptionRow> {
    [
        ("Region / Quarter", PivotRowPreset::RegionQuarter),
        ("Category / Region", PivotRowPreset::CategoryRegion),
        ("Channel / Category", PivotRowPreset::ChannelCategory),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| PivotRowOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

fn build_col_options() -> Vec<PivotColOptionRow> {
    [
        ("Category", PivotColPreset::Category),
        ("Quarter", PivotColPreset::Quarter),
        ("Channel", PivotColPreset::Channel),
        ("None", PivotColPreset::None),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| PivotColOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

fn build_agg_options() -> Vec<PivotAggOptionRow> {
    [
        ("Sum", PivotAggKind::Sum),
        ("Avg", PivotAggKind::Avg),
        ("Count", PivotAggKind::Count),
        ("Min", PivotAggKind::Min),
        ("Max", PivotAggKind::Max),
        ("Median", PivotAggKind::Median),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| PivotAggOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

fn build_norm_options() -> Vec<PivotNormOptionRow> {
    [
        ("Raw", PivotNormKind::Raw),
        ("% Row", PivotNormKind::PctRow),
        ("% Total", PivotNormKind::PctTotal),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| PivotNormOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

fn build_view_options() -> Vec<PivotViewOptionRow> {
    [
        ("Grouped", PivotViewKind::Grouped),
        ("Stacked", PivotViewKind::Stacked),
        ("100%", PivotViewKind::Stacked100),
        ("Line", PivotViewKind::Line),
        ("Area", PivotViewKind::Area),
        ("Heatmap", PivotViewKind::Heatmap),
        ("Pie", PivotViewKind::Pie),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| PivotViewOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

/// Interactive BI Pivot Engine tab state holder.
#[state_holder]
#[derive(Clone)]
pub struct PivotChartState {
    pub controller: PivotChartController,
    pub row_preset: Signal<PivotRowPreset>,
    pub col_preset: Signal<PivotColPreset>,
    pub agg: Signal<PivotAggKind>,
    pub norm: Signal<PivotNormKind>,
    pub view: Signal<PivotViewKind>,
    pub axis_flipped: Signal<bool>,
    pub row_options: Signal<Vec<PivotRowOptionRow>>,
    pub col_options: Signal<Vec<PivotColOptionRow>>,
    pub agg_options: Signal<Vec<PivotAggOptionRow>>,
    pub norm_options: Signal<Vec<PivotNormOptionRow>>,
    pub view_options: Signal<Vec<PivotViewOptionRow>>,
}

impl PivotChartState {
    /// Wraps an initialized [`PivotChartController`].
    #[must_use]
    pub fn from_controller(controller: PivotChartController) -> Self {
        Self {
            controller,
            row_preset: Signal::new(PivotRowPreset::RegionQuarter),
            col_preset: Signal::new(PivotColPreset::Category),
            agg: Signal::new(PivotAggKind::Sum),
            norm: Signal::new(PivotNormKind::Raw),
            view: Signal::new(PivotViewKind::Grouped),
            axis_flipped: Signal::new(false),
            row_options: Signal::new(build_row_options()),
            col_options: Signal::new(build_col_options()),
            agg_options: Signal::new(build_agg_options()),
            norm_options: Signal::new(build_norm_options()),
            view_options: Signal::new(build_view_options()),
        }
    }
}

#[state_holder]
impl PivotChartState {
    /// Toggles visibility of a BI Pivot chart series by legend ID.
    pub fn toggle_series(&self, id: u32) {
        self.controller.chart.toggle_series(id);
    }

    /// Switches BI Pivot row hierarchy preset.
    pub fn set_row_preset(&self, preset: PivotRowPreset) {
        self.row_preset.set(preset);
        let dims = match preset {
            PivotRowPreset::CategoryRegion => vec!["Category".to_string(), "Region".to_string()],
            PivotRowPreset::ChannelCategory => vec!["Channel".to_string(), "Category".to_string()],
            PivotRowPreset::RegionQuarter | PivotRowPreset::Custom => {
                vec!["Region".to_string(), "Quarter".to_string()]
            }
        };
        self.controller.set_row_dims(dims);
    }

    /// Switches BI Pivot column split dimension preset.
    pub fn set_col_preset(&self, preset: PivotColPreset) {
        self.col_preset.set(preset);
        let col = match preset {
            PivotColPreset::Quarter => Some("Quarter".to_string()),
            PivotColPreset::Channel => Some("Channel".to_string()),
            PivotColPreset::None => None,
            PivotColPreset::Category | PivotColPreset::Custom => Some("Category".to_string()),
        };
        self.controller.set_col_dim(col);
    }

    /// Switches BI Pivot aggregation operator.
    pub fn set_agg(&self, agg_kind: PivotAggKind) {
        self.agg.set(agg_kind);
        let agg = match agg_kind {
            PivotAggKind::Sum => AggFn::Sum,
            PivotAggKind::Avg => AggFn::Avg,
            PivotAggKind::Count => AggFn::Count,
            PivotAggKind::Min => AggFn::Min,
            PivotAggKind::Max => AggFn::Max,
            PivotAggKind::Median => AggFn::Median,
        };
        self.controller.set_agg(agg);
    }

    /// Switches BI Pivot chart visualization.
    pub fn set_view(&self, view_kind: PivotViewKind) {
        self.view.set(view_kind);
        self.controller
            .set_view(PivotChartView::from_code(view_kind as u8 as i32));
    }

    /// Switches BI Pivot normalization mode.
    pub fn set_normalize(&self, norm_kind: PivotNormKind) {
        self.norm.set(norm_kind);
        let mode = match norm_kind {
            PivotNormKind::Raw => NormalizeMode::None,
            PivotNormKind::PctRow => NormalizeMode::PercentOfRow,
            PivotNormKind::PctTotal => NormalizeMode::PercentOfTotal,
        };
        self.controller.set_normalize(mode);
    }

    /// 1-click BI Pivot Transpose synced to preset highlight pills.
    pub fn transpose(&self) {
        self.controller.transpose();
        let sp = self.controller.spec.get_untracked();
        let row_preset = match sp.row_dims.first().map(String::as_str) {
            Some("Region") => PivotRowPreset::RegionQuarter,
            Some("Category") => PivotRowPreset::CategoryRegion,
            Some("Channel") => PivotRowPreset::ChannelCategory,
            _ => PivotRowPreset::Custom,
        };
        let col_preset = match sp.col_dim.as_deref() {
            Some("Category") => PivotColPreset::Category,
            Some("Quarter") => PivotColPreset::Quarter,
            Some("Channel") => PivotColPreset::Channel,
            None => PivotColPreset::None,
            _ => PivotColPreset::Custom,
        };
        let this = self.clone();
        batch(move || {
            this.row_preset.set(row_preset);
            this.col_preset.set(col_preset);
        });
    }

    /// Flips BI Pivot chart X and Y axes (`Vertical` <-> `Horizontal`).
    pub fn toggle_axis_flip(&self) {
        self.controller.toggle_axis_flip();
        self.axis_flipped
            .set(self.controller.axis_flipped.get_untracked());
    }

    /// Expands BI Pivot row grouping one hierarchy level deeper.
    pub fn drill_down(&self) {
        self.controller.drill_down();
    }

    /// Collapses BI Pivot row grouping one level higher.
    pub fn roll_up(&self) {
        self.controller.roll_up();
    }
}
