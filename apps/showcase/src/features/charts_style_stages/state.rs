//! Slim `#[state_holder]` holding Style Packs main, donut, and synced CSS color pack theme.

use crate::services::{chart_color_pack_for_state, ColorPackSyncEvent, ShowcaseChartDataService};
use krui::charts::{ChartDataset, ChartSpec, ChartTheme};
use krui::{state_holder, AsyncWatch, Signal};
use std::sync::Arc;

#[state_holder]
pub struct ChartsStyleStagesState {
    pub main_spec: Signal<ChartSpec>,
    pub main_dataset: Signal<ChartDataset>,
    pub theme: Signal<ChartTheme>,
    pub donut_spec: Signal<ChartSpec>,
    pub donut_dataset: Signal<ChartDataset>,
    pub color_sync: AsyncWatch<ColorPackSyncEvent>,
    service: Arc<dyn ShowcaseChartDataService>,
}

impl ChartsStyleStagesState {
    /// Creates [`ChartsStyleStagesState`] and returns initial radar chart spec/dataset.
    pub fn new(service: Arc<dyn ShowcaseChartDataService>) -> (Self, ChartSpec, ChartDataset) {
        let ev = service.current_color_pack_event();
        let pack = chart_color_pack_for_state(ev.pack_index, ev.custom_hue);
        let bundle = service.initial_style_bundle(pack, ev.dark_mode);
        let color_sync = AsyncWatch::from_stream(ev, service.subscribe_color_pack_sync());
        let state = Self {
            main_spec: Signal::new(bundle.main_spec),
            main_dataset: Signal::new(bundle.main_data),
            theme: Signal::new(bundle.theme),
            donut_spec: Signal::new(bundle.donut_spec),
            donut_dataset: Signal::new(bundle.donut_data),
            color_sync,
            service,
        };
        (state, bundle.radar_spec, bundle.radar_data)
    }

    /// Returns injected chart service reference.
    #[must_use]
    pub fn service_ref(&self) -> &Arc<dyn ShowcaseChartDataService> {
        &self.service
    }
}
