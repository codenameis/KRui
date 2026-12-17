//! Slim `#[state_holder]` for the Charts Studio tab switcher.

use crate::services::{ChartDemoTab, ShowcaseShellService};
use krui::{state_holder, AsyncWatch};
use std::sync::Arc;

#[state_holder]
pub struct ChartsNavState {
    pub active_demo: AsyncWatch<ChartDemoTab>,
    service: Arc<dyn ShowcaseShellService>,
}

impl ChartsNavState {
    /// Creates [`ChartsNavState`] subscribed to shell chart-tab changes.
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        Self {
            active_demo: AsyncWatch::from_stream(
                service.active_chart_tab(),
                service.subscribe_chart_tab(),
            ),
            service,
        }
    }

    /// Switches active Chart Studio tab (`Stock 50K`, `Style Packs`, `BI Pivot`, `3D Charts`).
    pub fn set_tab(&self, tab: ChartDemoTab) {
        self.service.select_chart_tab(tab);
        self.service
            .publish_status(format!("차트 스튜디오 탭: {}", tab.slug()));
    }
}
