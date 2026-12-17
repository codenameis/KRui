//! Slim `#[state_holder]` holding 3D chart spec, dataset, theme, orbit, and live wave flags.

use crate::services::{
    chart_color_pack_for_state, Chart3dColormapKind, Chart3dModeKind, Chart3dModelRequest,
    ShowcaseChartDataService,
};
use krui::charts::{CameraPreset3d, Chart3dDataset, Chart3dSpec, ChartTheme, VisibilityMode};
use krui::{state_holder, ColorScheme, Signal};
use std::sync::Arc;

#[state_holder]
pub struct Charts3dStageState {
    pub spec: Signal<Chart3dSpec>,
    pub dataset: Signal<Chart3dDataset>,
    pub theme: Signal<ChartTheme>,
    pub camera_snap: Signal<(u64, CameraPreset3d)>,
    pub auto_orbit: Signal<bool>,
    pub live_wave: Signal<bool>,
    service: Arc<dyn ShowcaseChartDataService>,
}

impl Charts3dStageState {
    /// Creates [`Charts3dStageState`] initialized with Surface 3D model and active theme.
    pub fn new(service: Arc<dyn ShowcaseChartDataService>) -> Self {
        let sync = service.current_color_pack_event();
        let pack = chart_color_pack_for_state(sync.pack_index, sync.custom_hue);
        let scheme = if sync.dark_mode {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        let (spec, dataset) = service.build_3d_model(Chart3dModelRequest {
            kind: Chart3dModeKind::Surface,
            cmap: Chart3dColormapKind::SciChart,
            wireframe: VisibilityMode::Hidden,
            contours: VisibilityMode::Visible,
            floor_map: VisibilityMode::Visible,
        });
        Self {
            spec: Signal::new(spec),
            dataset: Signal::new(dataset),
            theme: Signal::new(ChartTheme::from_color_pack(pack, scheme)),
            camera_snap: Signal::new((0, CameraPreset3d::Isometric)),
            auto_orbit: Signal::new(false),
            live_wave: Signal::new(false),
            service,
        }
    }

    /// Toggles continuous camera orbit animation on the 3D chart.
    pub fn toggle_orbit(&self) {
        self.auto_orbit.update(|v| *v = !*v);
    }

    /// Toggles animated surface wave displacement.
    pub fn toggle_live_wave(&self) {
        self.live_wave.update(|v| *v = !*v);
    }

    /// Returns injected chart data service reference.
    #[must_use]
    pub fn service_ref(&self) -> &Arc<dyn ShowcaseChartDataService> {
        &self.service
    }
}
