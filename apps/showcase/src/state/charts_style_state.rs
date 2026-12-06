//! Track 1 state holder for Tab 2 (`Style Packs & Markers`) on the `Chart` page.

use super::charts_demo_data::build_style_showcase_model;
use super::enums::{
    ChartMinimapMode, StyleCurveKind, StyleCurveOptionRow, StyleMarkerMode, StyleMarkerOptionRow,
    StyleThemeOptionRow, StyleThemePreset, StyleTooltipMode, StyleTooltipOptionRow,
};
use krui::charts::*;
use krui::*;

const THRESHOLD_MIN: f64 = -30.0;
const THRESHOLD_MAX: f64 = 30.0;
const THRESHOLD_STEP: f64 = 5.0;
const AUTO_MARKER_MIN_GAP_PX: f32 = 20.0;

fn build_theme_options() -> Vec<StyleThemeOptionRow> {
    [
        ("Light", StyleThemePreset::Light),
        ("Dark", StyleThemePreset::Dark),
        ("Trading KR", StyleThemePreset::TradingKr),
        ("Trading US", StyleThemePreset::TradingUs),
        ("Minimal Print", StyleThemePreset::MinimalPrint),
        ("High Contrast", StyleThemePreset::HighContrast),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| StyleThemeOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

fn build_curve_options() -> Vec<StyleCurveOptionRow> {
    [
        ("Linear", StyleCurveKind::Linear),
        ("StepAfter", StyleCurveKind::StepAfter),
        ("MonotoneCubic", StyleCurveKind::MonotoneCubic),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| StyleCurveOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

fn build_marker_options() -> Vec<StyleMarkerOptionRow> {
    [
        ("Markers Auto", StyleMarkerMode::Auto),
        ("Always", StyleMarkerMode::Always),
        ("Extrema", StyleMarkerMode::Extrema),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| StyleMarkerOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

fn build_tooltip_options() -> Vec<StyleTooltipOptionRow> {
    [
        ("Both", StyleTooltipMode::Both),
        ("Floating", StyleTooltipMode::Floating),
        ("Docked", StyleTooltipMode::Docked),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (label, value))| StyleTooltipOptionRow {
        id: id as i32,
        label: label.to_string(),
        value,
    })
    .collect()
}

/// Style Packs, threshold color split, curve interpolation, donut & radar charts state holder.
#[state_holder]
#[derive(Clone)]
pub struct StylePackChartState {
    pub main_chart: ChartController,
    pub donut_chart: ChartController,
    pub radar_chart: ChartController,
    pub theme_preset: Signal<StyleThemePreset>,
    pub curve: Signal<StyleCurveKind>,
    pub marker_mode: Signal<StyleMarkerMode>,
    pub tooltip_mode: Signal<StyleTooltipMode>,
    pub minimap_mode: Signal<ChartMinimapMode>,
    pub threshold_baseline: Signal<f64>,
    pub theme_options: Signal<Vec<StyleThemeOptionRow>>,
    pub curve_options: Signal<Vec<StyleCurveOptionRow>>,
    pub marker_options: Signal<Vec<StyleMarkerOptionRow>>,
    pub tooltip_options: Signal<Vec<StyleTooltipOptionRow>>,
}

impl StylePackChartState {
    /// Wraps initialized Style, Donut, and Radar `ChartController`s.
    #[must_use]
    pub fn from_controllers(
        main_chart: ChartController,
        donut_chart: ChartController,
        radar_chart: ChartController,
    ) -> Self {
        Self {
            main_chart,
            donut_chart,
            radar_chart,
            theme_preset: Signal::new(StyleThemePreset::Light),
            curve: Signal::new(StyleCurveKind::Linear),
            marker_mode: Signal::new(StyleMarkerMode::Auto),
            tooltip_mode: Signal::new(StyleTooltipMode::Both),
            minimap_mode: Signal::new(ChartMinimapMode::Auto),
            threshold_baseline: Signal::new(0.0),
            theme_options: Signal::new(build_theme_options()),
            curve_options: Signal::new(build_curve_options()),
            marker_options: Signal::new(build_marker_options()),
            tooltip_options: Signal::new(build_tooltip_options()),
        }
    }

    /// Clears active hover tooltips across all 3 charts in the tab.
    pub fn clear_hover(&self) {
        self.main_chart.clear_hover();
        self.donut_chart.clear_hover();
        self.radar_chart.clear_hover();
    }

    /// Synchronizes all 3 charts with active showcase color pack base theme.
    pub fn sync_base_theme(&self, base_theme: ChartTheme) {
        for chart in [&self.main_chart, &self.donut_chart, &self.radar_chart] {
            let conv = chart.theme.get_untracked().financial.convention;
            chart.apply_chart_theme(base_theme.with_market_convention(conv));
        }
    }

    fn rebuild_model(&self) {
        let curve = match self.curve.get_untracked() {
            StyleCurveKind::Linear => CurveKind::Linear,
            StyleCurveKind::StepAfter => CurveKind::StepAfter,
            StyleCurveKind::MonotoneCubic => CurveKind::MonotoneCubic,
        };
        let marker_vis = match self.marker_mode.get_untracked() {
            StyleMarkerMode::Always => MarkerVisibility::Always,
            StyleMarkerMode::Extrema => MarkerVisibility::ExtremaOnly,
            StyleMarkerMode::Auto => MarkerVisibility::Auto {
                min_gap_px: AUTO_MARKER_MIN_GAP_PX,
            },
        };
        let tt_mode = match self.tooltip_mode.get_untracked() {
            StyleTooltipMode::Floating => TooltipMode::Floating,
            StyleTooltipMode::Docked => TooltipMode::Docked,
            StyleTooltipMode::Both => TooltipMode::Both,
        };
        let baseline = self.threshold_baseline.get_untracked();
        let theme = self.main_chart.theme.get_untracked();
        let (mut sp, ds) = build_style_showcase_model(curve, marker_vis, tt_mode, baseline, &theme);
        sp.minimap = self.minimap_mode.get_untracked().to_chart_minimap();
        self.main_chart.set_model(sp, ds, true);
    }
}

#[state_holder]
impl StylePackChartState {
    /// Switches Style Studio theme preset across all 6 built-in themes.
    pub fn set_theme(&self, preset_choice: StyleThemePreset) {
        self.theme_preset.set(preset_choice);
        let preset = match preset_choice {
            StyleThemePreset::Light => ThemePresetKind::Light,
            StyleThemePreset::Dark => ThemePresetKind::Dark,
            StyleThemePreset::TradingKr => ThemePresetKind::TradingDarkKr,
            StyleThemePreset::TradingUs => ThemePresetKind::TradingDarkUs,
            StyleThemePreset::MinimalPrint => ThemePresetKind::MinimalPrint,
            StyleThemePreset::HighContrast => ThemePresetKind::HighContrast,
        };
        let theme = ChartTheme::from_preset(preset);
        self.donut_chart.apply_chart_theme(theme);
        self.radar_chart.apply_chart_theme(theme);
        self.main_chart.apply_chart_theme(theme);
        self.rebuild_model();
    }

    /// Switches line interpolation curve.
    pub fn set_curve(&self, curve: StyleCurveKind) {
        self.curve.set(curve);
        self.rebuild_model();
    }

    /// Switches point marker visibility mode.
    pub fn set_marker_vis(&self, mode: StyleMarkerMode) {
        self.marker_mode.set(mode);
        self.rebuild_model();
    }

    /// Switches tooltip presentation mode.
    pub fn set_tooltip_mode(&self, mode: StyleTooltipMode) {
        self.tooltip_mode.set(mode);
        self.rebuild_model();
    }

    /// Switches overview minimap visibility.
    pub fn set_minimap_mode(&self, mode: ChartMinimapMode) {
        self.minimap_mode.set(mode);
        self.main_chart.set_minimap_mode(mode.to_chart_minimap());
    }

    /// Shifts Style Studio threshold baseline down by `THRESHOLD_STEP`.
    pub fn threshold_down(&self) {
        self.threshold_baseline
            .update(|v| *v = (*v - THRESHOLD_STEP).clamp(THRESHOLD_MIN, THRESHOLD_MAX));
        self.rebuild_model();
    }

    /// Shifts Style Studio threshold baseline up by `THRESHOLD_STEP`.
    pub fn threshold_up(&self) {
        self.threshold_baseline
            .update(|v| *v = (*v + THRESHOLD_STEP).clamp(THRESHOLD_MIN, THRESHOLD_MAX));
        self.rebuild_model();
    }
}
