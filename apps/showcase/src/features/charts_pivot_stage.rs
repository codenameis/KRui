//! BI Pivot Studio `PivotChartControl` stage + `AsyncQuery` evaluation sub-slice.

mod state;

use crate::services::{
    chart_color_pack_for_state, PivotAggKind, PivotColPreset, PivotNormKind, PivotRowPreset,
    PivotViewKind, ShowcaseServices,
};
use krui::charts::{AggFn, ChartTheme, NormalizeMode, PivotChartView};
use krui::{
    component, include_krui, try_use_service, AsyncWatch, ColorScheme, Effect, Element, ReadSignal,
};
use krui_ui::PivotChartControl;
use state::ChartsPivotStageState;
use std::cell::Cell;
use std::rc::Rc;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/charts_pivot_stage/view.krui";

/// Standalone BI Pivot stage wrapping [`PivotChartControl`] and async cube evaluation.
#[component]
pub fn ChartsPivotStageFeature(
    #[prop] row_preset: ReadSignal<PivotRowPreset>,
    #[prop] col_preset: ReadSignal<PivotColPreset>,
    #[prop] agg: ReadSignal<PivotAggKind>,
    #[prop] norm: ReadSignal<PivotNormKind>,
    #[prop] view: ReadSignal<PivotViewKind>,
) -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = ChartsPivotStageState::new(services.charts.clone());

    wire_color_sync(&state);
    wire_option_effects(&state, row_preset, col_preset, agg, norm, view);

    include_krui!("src/features/charts_pivot_stage/view.krui")
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(ChartsPivotStageState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_unit, overlay_methods};
    let st = ChartsPivotStageState::new(services.charts.clone());
    overlay_methods(
        st,
        &[
            ("transpose", 0),
            ("toggle_axis_flip", 0),
            ("drill_down", 0),
            ("roll_up", 0),
        ],
        |s, name, args| match name {
            "transpose" => Some(expect_unit(name, args).map(|()| {
                s.transpose();
                krui::Value::Unit
            })),
            "toggle_axis_flip" => Some(expect_unit(name, args).map(|()| {
                s.toggle_axis_flip();
                krui::Value::Unit
            })),
            "drill_down" => Some(expect_unit(name, args).map(|()| {
                s.drill_down();
                krui::Value::Unit
            })),
            "roll_up" => Some(expect_unit(name, args).map(|()| {
                s.roll_up();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}

fn wire_color_sync(state: &ChartsPivotStageState) {
    let svc = state.service_ref().clone();
    let sync = AsyncWatch::from_stream(
        svc.current_color_pack_event(),
        svc.subscribe_color_pack_sync(),
    );
    let theme_sig = state.theme;
    let first = Rc::new(Cell::new(true));
    Effect::new(move || {
        let ev = sync.get();
        if first.replace(false) {
            return;
        }
        let pack = chart_color_pack_for_state(ev.pack_index, ev.custom_hue);
        let scheme = if ev.dark_mode {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        theme_sig.set(ChartTheme::from_color_pack(pack, scheme));
    });
}

fn wire_option_effects(
    state: &ChartsPivotStageState,
    row_preset: ReadSignal<PivotRowPreset>,
    col_preset: ReadSignal<PivotColPreset>,
    agg: ReadSignal<PivotAggKind>,
    norm: ReadSignal<PivotNormKind>,
    view: ReadSignal<PivotViewKind>,
) {
    let svc = state.service_ref().clone();
    let spec_sig = state.spec;
    let query = state.pivot_query;
    let first = Rc::new(Cell::new(true));
    Effect::new(move || {
        let rp = row_preset.get();
        let cp = col_preset.get();
        let ak = agg.get();
        let nk = norm.get();
        let vk = view.get();
        if first.replace(false) {
            return;
        }
        let mut next = spec_sig.get_untracked();
        apply_preset_fields(&mut next, rp, cp, ak, nk, vk);
        spec_sig.set(next.clone());
        let rev = query.data.get_untracked().revision + 1;
        query.fetch(svc.evaluate_pivot_async(next, rev));
    });
}

fn apply_preset_fields(
    spec: &mut krui::charts::PivotSpec,
    rp: PivotRowPreset,
    cp: PivotColPreset,
    ak: PivotAggKind,
    nk: PivotNormKind,
    vk: PivotViewKind,
) {
    spec.row_dims = match rp {
        PivotRowPreset::CategoryRegion => vec!["Category".into(), "Region".into()],
        PivotRowPreset::ChannelCategory => vec!["Channel".into(), "Category".into()],
        PivotRowPreset::RegionQuarter | PivotRowPreset::Custom => {
            vec!["Region".into(), "Quarter".into()]
        }
    };
    spec.col_dim = match cp {
        PivotColPreset::Quarter => Some("Quarter".into()),
        PivotColPreset::Channel => Some("Channel".into()),
        PivotColPreset::None => None,
        PivotColPreset::Category | PivotColPreset::Custom => Some("Category".into()),
    };
    spec.agg = match ak {
        PivotAggKind::Sum => AggFn::Sum,
        PivotAggKind::Avg => AggFn::Avg,
        PivotAggKind::Count => AggFn::Count,
        PivotAggKind::Min => AggFn::Min,
        PivotAggKind::Max => AggFn::Max,
        PivotAggKind::Median => AggFn::Median,
    };
    spec.normalize = match nk {
        PivotNormKind::Raw => NormalizeMode::None,
        PivotNormKind::PctRow => NormalizeMode::PercentOfRow,
        PivotNormKind::PctTotal => NormalizeMode::PercentOfTotal,
    };
    spec.view = PivotChartView::from_code(vk as u8 as i32);
    spec.drill_depth = spec.drill_depth.min(spec.row_dims.len().saturating_sub(1));
}
