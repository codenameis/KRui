//! Style Packs main, donut, and radar chart stage components.

mod state;

use crate::services::{
    chart_color_pack_for_state, ChartMinimapMode, ShowcaseServices, StyleCurveKind,
    StyleMarkerMode, StyleModelRequest, StyleThemePreset, StyleTooltipMode,
};
use krui::charts::{ChartColorPack, ChartTheme};
use krui::{
    batch, component, include_krui, krui, try_use_service, Effect, Element, ReadSignal, Signal,
};
use krui_ui::Chart2dControl;
use state::ChartsStyleStagesState;
use std::cell::Cell;
use std::rc::Rc;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/charts_style_stages/view.krui";

/// Renders Main Threshold, Donut, and Radar charts synchronized with style & global color packs.
#[component]
pub fn ChartsStyleStagesFeature(
    #[prop] theme_preset: ReadSignal<StyleThemePreset>,
    #[prop] curve: ReadSignal<StyleCurveKind>,
    #[prop] marker_mode: ReadSignal<StyleMarkerMode>,
    #[prop] tooltip_mode: ReadSignal<StyleTooltipMode>,
    #[prop] minimap_mode: ReadSignal<ChartMinimapMode>,
    #[prop] threshold_baseline: ReadSignal<f64>,
) -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let (state, _, _) = ChartsStyleStagesState::new(services.charts.clone());

    wire_color_pack_sync(&state);
    wire_preset_sync(&state, theme_preset);
    wire_model_effects(
        &state,
        curve,
        marker_mode,
        tooltip_mode,
        minimap_mode,
        threshold_baseline,
    );

    include_krui!("src/features/charts_style_stages/view.krui")
}

#[component]
fn StyleRadarStage(#[prop] theme: ReadSignal<ChartTheme>) -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let ev = services.charts.current_color_pack_event();
    let bundle = services.charts.initial_style_bundle(
        chart_color_pack_for_state(ev.pack_index, ev.custom_hue),
        ev.dark_mode,
    );
    let spec = Signal::new(bundle.radar_spec);
    let dataset = Signal::new(bundle.radar_data);
    let radar_theme = theme;
    krui! {
        <Chart2dControl
            spec={spec}
            dataset={dataset}
            theme={radar_theme}
            stage_class="krui-chart-half krui-chart-stage-compact"
            with_wheel={false}
            show_docked_bar={false}
            show_legend={false}
            test_id="charts-style-radar"
        />
    }
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ChartsStyleStagesState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    let (st, _, _) = ChartsStyleStagesState::new(services.charts.clone());
    std::rc::Rc::new(st)
}

fn wire_color_pack_sync(state: &ChartsStyleStagesState) {
    let sync_watch = state.color_sync;
    let theme_sig = state.theme;
    let svc = state.service_ref().clone();
    let first = Rc::new(Cell::new(true));
    Effect::new(move || {
        let ev = sync_watch.get();
        if first.replace(false) {
            return;
        }
        let pack = chart_color_pack_for_state(ev.pack_index, ev.custom_hue);
        let scheme = if ev.dark_mode {
            krui::ColorScheme::Dark
        } else {
            krui::ColorScheme::Light
        };
        let next = ChartTheme::from_color_pack(pack, scheme);
        record_accent(&svc, &next, pack, ev.dark_mode);
        theme_sig.set(next);
    });
}

fn wire_preset_sync(state: &ChartsStyleStagesState, theme_preset: ReadSignal<StyleThemePreset>) {
    let svc = state.service_ref().clone();
    let theme_sig = state.theme;
    let first = Rc::new(Cell::new(true));
    Effect::new(move || {
        let preset = theme_preset.get();
        if first.replace(false) {
            return;
        }
        let next = svc.style_preset_theme(preset);
        let accent = next.palette[0];
        svc.record_style_accent_rgb([accent.r, accent.g, accent.b]);
        theme_sig.set(next);
    });
}

fn wire_model_effects(
    state: &ChartsStyleStagesState,
    curve: ReadSignal<StyleCurveKind>,
    marker_mode: ReadSignal<StyleMarkerMode>,
    tooltip_mode: ReadSignal<StyleTooltipMode>,
    minimap_mode: ReadSignal<ChartMinimapMode>,
    threshold_baseline: ReadSignal<f64>,
) {
    let svc = state.service_ref().clone();
    let theme_sig = state.theme;
    let spec_sig = state.main_spec;
    let ds_sig = state.main_dataset;
    let first = Rc::new(Cell::new(true));
    Effect::new(move || {
        let c = curve.get();
        let m = marker_mode.get();
        let t = tooltip_mode.get();
        let mm = minimap_mode.get();
        let base = threshold_baseline.get();
        let current_theme = theme_sig.get();
        if first.replace(false) {
            return;
        }
        let (sp, ds) = svc.build_style_model(
            StyleModelRequest {
                curve: c,
                marker: m,
                tooltip: t,
                minimap: mm,
                baseline: base,
            },
            &current_theme,
        );
        batch(move || {
            spec_sig.set(sp);
            ds_sig.set(ds);
        });
    });
}

fn record_accent(
    svc: &std::sync::Arc<dyn crate::services::ShowcaseChartDataService>,
    theme: &ChartTheme,
    pack: ChartColorPack,
    dark_mode: bool,
) {
    let _ = pack;
    let _ = dark_mode;
    let c = theme.palette[0];
    svc.record_style_accent_rgb([c.r, c.g, c.b]);
}
