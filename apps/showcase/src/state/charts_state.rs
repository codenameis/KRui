//! Showcase `Chart` page Track 1 coordinator delegating per-tab state to
//! [`StockChartState`], [`StylePackChartState`], [`PivotChartState`], and [`Chart3dTabState`].

use super::app_state::{ChartDemoTab, ShowcaseAppState};
use super::charts_3d_state::Chart3dTabState;
use super::charts_live_and_3d::build_init_charts;
use super::charts_pivot_state::PivotChartState;
use super::charts_stock_state::StockChartState;
use super::charts_style_state::StylePackChartState;
use krui::charts::*;
use krui::*;

/// Interactive Track 1 coordinator state holder for the showcase `Chart` page.
#[state_holder]
#[derive(Clone)]
pub struct ChartsPageState {
    /// Active chart studio tab (`Stock50k` | `StylePacks` | `BiPivot` | `Charts3d`).
    pub active_demo: Signal<ChartDemoTab>,
    /// Tab 1 (`Stock 50K Multi-Pane`) state holder.
    pub stock: StockChartState,
    /// Tab 2 (`Style Packs & Markers`) state holder.
    pub style: StylePackChartState,
    /// Tab 3 (`BI Pivot Studio`) state holder.
    pub pivot: PivotChartState,
    /// Tab 4 (`3D Surface · Bar · Scatter`) state holder.
    pub chart3d: Chart3dTabState,
}

impl FromAppState<ShowcaseAppState> for ChartsPageState {
    fn from_app_state(_app: &ShowcaseAppState) -> Self {
        let (stock_ctrl, style_ctrl, donut_ctrl, radar_ctrl, pivot_ctrl, chart3d_ctrl) =
            build_init_charts();
        Self {
            active_demo: Signal::new(ChartDemoTab::Stock50k),
            stock: StockChartState::from_controller(stock_ctrl),
            style: StylePackChartState::from_controllers(style_ctrl, donut_ctrl, radar_ctrl),
            pivot: PivotChartState::from_controller(pivot_ctrl),
            chart3d: Chart3dTabState::from_controller(chart3d_ctrl),
        }
    }
}

#[state_holder]
impl ChartsPageState {
    /// Switches showcase chart studio tab and clears transient hover tooltips.
    pub fn set_tab(&self, tab: ChartDemoTab) {
        self.active_demo.set(tab);
        self.stock.chart.clear_hover();
        self.style.clear_hover();
        self.pivot.controller.chart.clear_hover();
        self.chart3d.controller.clear_hover();
    }
}

impl ChartsPageState {
    /// Synchronizes all 2D/Pivot/3D charts with the active [`ChartColorPack`] and dark flag.
    pub fn sync_color_pack(&self, pack: ChartColorPack, is_dark: bool) {
        let scheme = if is_dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        let base_theme = ChartTheme::from_color_pack(pack, scheme);
        self.style.sync_base_theme(base_theme);
        let pivot_conv = self
            .pivot
            .controller
            .chart
            .theme
            .get_untracked()
            .financial
            .convention;
        self.pivot
            .controller
            .chart
            .apply_chart_theme(base_theme.with_market_convention(pivot_conv));
        self.stock.sync_color_pack(pack);
        self.chart3d.sync_color_pack(pack);
    }

    /// Advances live market streaming (`Stock50k`) or 3D animation (`Charts3d`).
    pub fn tick_live_stream(&self, dt_secs: f32) -> bool {
        if !dt_secs.is_finite() {
            return false;
        }
        match self.active_demo.get_untracked() {
            ChartDemoTab::Charts3d => self.chart3d.controller.tick_animation(dt_secs),
            ChartDemoTab::Stock50k => self.stock.tick_live(dt_secs),
            ChartDemoTab::StylePacks | ChartDemoTab::BiPivot => false,
        }
    }

    /// Returns `true` when the active chart demo needs continuous 120Hz frame ticks.
    #[must_use]
    pub fn has_active_stream_or_3d(&self) -> bool {
        match self.active_demo.get_untracked() {
            ChartDemoTab::Stock50k => self.stock.live_streaming.get_untracked(),
            ChartDemoTab::Charts3d => {
                self.chart3d.controller.auto_orbit.get_untracked()
                    || self.chart3d.controller.live_wave.get_untracked()
            }
            ChartDemoTab::StylePacks | ChartDemoTab::BiPivot => false,
        }
    }
}
