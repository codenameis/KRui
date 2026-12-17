//! Slim `#[state_holder]` for Tab 2 (`Style Packs & Markers`) option controls.

use crate::services::{
    ChartMinimapMode, ShowcaseChartDataService, StyleCurveKind, StyleMarkerMode, StyleThemePreset,
    StyleTooltipMode,
};
use krui::{state_holder, Signal};
use std::sync::Arc;

const THRESHOLD_MIN: f64 = -30.0;
const THRESHOLD_MAX: f64 = 30.0;
const THRESHOLD_STEP: f64 = 5.0;

#[state_holder]
pub struct ChartsStyleState {
    pub theme_preset: Signal<StyleThemePreset>,
    pub curve: Signal<StyleCurveKind>,
    pub marker_mode: Signal<StyleMarkerMode>,
    pub tooltip_mode: Signal<StyleTooltipMode>,
    pub minimap_mode: Signal<ChartMinimapMode>,
    pub threshold_baseline: Signal<f64>,
    service: Arc<dyn ShowcaseChartDataService>,
}

impl ChartsStyleState {
    /// Creates [`ChartsStyleState`] wired to [`ShowcaseChartDataService`].
    pub fn new(service: Arc<dyn ShowcaseChartDataService>) -> Self {
        Self {
            theme_preset: Signal::new(StyleThemePreset::Light),
            curve: Signal::new(StyleCurveKind::Linear),
            marker_mode: Signal::new(StyleMarkerMode::Auto),
            tooltip_mode: Signal::new(StyleTooltipMode::Both),
            minimap_mode: Signal::new(ChartMinimapMode::Auto),
            threshold_baseline: Signal::new(0.0),
            service,
        }
    }

    /// Switches the Style Studio chart theme preset.
    pub fn select_preset(&self, preset: StyleThemePreset) {
        self.theme_preset.set(preset);
        let _ = &self.service;
    }

    /// Switches line interpolation curve.
    pub fn set_curve(&self, curve: StyleCurveKind) {
        self.curve.set(curve);
    }

    /// Switches point marker visibility mode.
    pub fn set_marker_vis(&self, mode: StyleMarkerMode) {
        self.marker_mode.set(mode);
    }

    /// Switches tooltip presentation mode.
    pub fn set_tooltip_mode(&self, mode: StyleTooltipMode) {
        self.tooltip_mode.set(mode);
    }

    /// Switches overview minimap visibility.
    pub fn set_minimap_mode(&self, mode: ChartMinimapMode) {
        self.minimap_mode.set(mode);
    }

    /// Shifts threshold baseline down by `THRESHOLD_STEP`.
    pub fn threshold_down(&self) {
        self.threshold_baseline
            .update(|v| *v = (*v - THRESHOLD_STEP).clamp(THRESHOLD_MIN, THRESHOLD_MAX));
    }

    /// Shifts threshold baseline up by `THRESHOLD_STEP`.
    pub fn threshold_up(&self) {
        self.threshold_baseline
            .update(|v| *v = (*v + THRESHOLD_STEP).clamp(THRESHOLD_MIN, THRESHOLD_MAX));
    }
}
