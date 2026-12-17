//! Composite preview [`ScopeRegistry`] assembler for pure-`.krui` live preview parity
//! (`views/component_gallery.krui` and `views/components/*.krui`).

use super::{
    actions, actions_menus, catalog_search, charts_3d, charts_3d_stage, charts_nav, charts_pivot,
    charts_pivot_stage, charts_stock, charts_stock_stage, charts_style, charts_style_stages,
    color_pack, communication, communication_alerts, components_page, containment, hue_control,
    navigation, navigation_tabs, overlays, selection_chips, selection_controls, selection_pickers,
    selection_toggles, shell, text_inputs, theme, viewport_3d, viewport_3d_stage,
};
use crate::features::runtime_bridge::ShowcaseRuntimeBridge;
use crate::services::{
    build_carousel_slides, chart_color_pack_for_state, Chart3dColormapKind, Chart3dModeKind,
    Chart3dModelRequest, ShowcaseServices, StockMarketConv,
};
use krui::charts::{
    CameraPreset3d, Chart3dController, ChartController, ChartTheme, PivotChartController,
    PivotChartView, PivotSpec, VisibilityMode,
};
use krui::{ColorScheme, DynSignal, IntoRegistryValue, ScopeRegistry, Signal, Value};

/// Builds a unified live-preview [`ScopeRegistry`] binding every flat slice presenter
/// (`shell`, `theme`, `color_pack`, `hue`, `overlays`, `search`, `comp_page`, `actions`, ...)
/// plus preview helper adapters for pure-`.krui` component views.
#[must_use]
pub fn build_live_gallery_registry(
    services: &ShowcaseServices,
    _bridge: &ShowcaseRuntimeBridge,
) -> ScopeRegistry {
    let mut reg = ScopeRegistry::new();
    insert_core_slices(&mut reg, services);
    insert_component_slices(&mut reg, services);
    insert_chart_and_3d_slices(&mut reg, services);
    insert_live_controller_adapters(&mut reg, services);
    reg
}

fn insert_core_slices(reg: &mut ScopeRegistry, services: &ShowcaseServices) {
    reg.insert_registry_ref("shell", shell::live_registry(services));
    reg.insert_registry_ref("theme", theme::live_registry(services));
    reg.insert_registry_ref("color_pack", color_pack::live_registry(services));
    reg.insert_registry_ref("hue", hue_control::live_registry(services));
    reg.insert_registry_ref("overlays", overlays::live_registry(services));
    reg.insert_registry_ref("search", catalog_search::live_registry(services));
    reg.insert_registry_ref("comp_page", components_page::live_registry(services));
}

fn insert_component_slices(reg: &mut ScopeRegistry, services: &ShowcaseServices) {
    reg.insert_registry_ref("actions", actions::live_registry(services));
    reg.insert_registry_ref("actions_menus", actions_menus::live_registry(services));
    reg.insert_registry_ref("comm", communication::live_registry());
    reg.insert_registry_ref("comm_alerts", communication_alerts::live_registry(services));
    reg.insert_registry_ref("contain", containment::live_registry(services));
    reg.insert_registry_ref("nav_demo", navigation::live_registry(services));
    reg.insert_registry_ref("nav_tabs", navigation_tabs::live_registry(services));
    reg.insert_registry_ref("sel_toggles", selection_toggles::live_registry());
    reg.insert_registry_ref("sel_controls", selection_controls::live_registry());
    reg.insert_registry_ref("sel_chips", selection_chips::live_registry(services));
    reg.insert_registry_ref("sel_pickers", selection_pickers::live_registry(services));
    reg.insert_registry_ref("inputs", text_inputs::live_registry());
}

fn insert_chart_and_3d_slices(reg: &mut ScopeRegistry, services: &ShowcaseServices) {
    reg.insert_registry_ref("vp3d", viewport_3d::live_registry(services));
    reg.insert_registry_ref("vp3d_stage", viewport_3d_stage::live_registry());
    reg.insert_registry_ref("charts_nav", charts_nav::live_registry(services));
    reg.insert_registry_ref("charts_stock", charts_stock::live_registry(services));
    reg.insert_registry_ref(
        "charts_stock_stage",
        charts_stock_stage::live_registry(services),
    );
    reg.insert_registry_ref("charts_style", charts_style::live_registry(services));
    reg.insert_registry_ref(
        "charts_style_stages",
        charts_style_stages::live_registry(services),
    );
    reg.insert_registry_ref("charts_pivot", charts_pivot::live_registry(services));
    reg.insert_registry_ref(
        "charts_pivot_stage",
        charts_pivot_stage::live_registry(services),
    );
    reg.insert_registry_ref("charts_3d", charts_3d::live_registry(services));
    reg.insert_registry_ref("charts_3d_stage", charts_3d_stage::live_registry(services));
}

fn insert_live_controller_adapters(reg: &mut ScopeRegistry, services: &ShowcaseServices) {
    reg.insert_registry("preview_snackbar", build_preview_snackbar_reg());
    reg.insert_registry("preview_carousel", build_preview_carousel_reg());
    reg.insert_registry("preview_date", build_preview_date_reg());
    reg.insert_registry("preview_time", build_preview_time_reg());

    let ev = services.charts.current_color_pack_event();
    let pack = chart_color_pack_for_state(ev.pack_index, ev.custom_hue);
    let stock_bundle = services
        .charts
        .initial_stock_bundle(pack, StockMarketConv::KrJp);
    let stock_ctrl =
        ChartController::new(stock_bundle.spec, stock_bundle.dataset, stock_bundle.theme);
    reg.insert_registry("preview_stock_ctrl", stock_ctrl);

    let style_bundle = services.charts.initial_style_bundle(pack, ev.dark_mode);
    let main_ctrl = ChartController::new(
        style_bundle.main_spec,
        style_bundle.main_data,
        style_bundle.theme,
    );
    let donut_ctrl = ChartController::new(
        style_bundle.donut_spec,
        style_bundle.donut_data,
        style_bundle.theme,
    );
    let radar_ctrl = ChartController::new(
        style_bundle.radar_spec,
        style_bundle.radar_data,
        style_bundle.theme,
    );
    reg.insert_registry("preview_style_main", main_ctrl);
    reg.insert_registry("preview_style_donut", donut_ctrl);
    reg.insert_registry("preview_style_radar", radar_ctrl);

    let scheme = if ev.dark_mode {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    };
    insert_pivot_and_3d_adapters(reg, services, pack, scheme);
}

fn insert_pivot_and_3d_adapters(
    reg: &mut ScopeRegistry,
    services: &ShowcaseServices,
    pack: krui::charts::ChartColorPack,
    scheme: ColorScheme,
) {
    let pivot_spec = PivotSpec {
        row_dims: vec!["Region".into(), "Quarter".into()],
        col_dim: Some("Category".into()),
        value_field: "Revenue".into(),
        view: PivotChartView::GroupedBar,
        ..PivotSpec::default()
    };
    let pivot_ctrl = PivotChartController::new(
        services.charts.pivot_table(),
        pivot_spec,
        ChartTheme::from_color_pack(pack, scheme),
    );
    reg.insert_registry("preview_pivot_ctrl", pivot_ctrl);

    let (sp3, ds3) = services.charts.build_3d_model(Chart3dModelRequest {
        kind: Chart3dModeKind::Surface,
        cmap: Chart3dColormapKind::SciChart,
        wireframe: VisibilityMode::Hidden,
        contours: VisibilityMode::Visible,
        floor_map: VisibilityMode::Visible,
    });
    let ctrl3d = Chart3dController::new(sp3, ds3, ChartTheme::from_color_pack(pack, scheme));
    let _ = CameraPreset3d::Isometric;
    reg.insert_registry("preview_3d_ctrl", ctrl3d);
}

fn build_preview_snackbar_reg() -> ScopeRegistry {
    let mut r = ScopeRegistry::new();
    r.insert_signal("open", DynSignal::from_signal(Signal::new(false)));
    r.insert_signal(
        "message",
        DynSignal::from_signal(Signal::new(
            "기본 스낵바 알림이 표시되었습니다.".to_string(),
        )),
    );
    r.insert_signal(
        "action_label",
        DynSignal::from_signal(Signal::new("확인".to_string())),
    );
    r
}

fn build_preview_carousel_reg() -> ScopeRegistry {
    let mut r = ScopeRegistry::new();
    r.insert_signal("offset_px", DynSignal::from_signal(Signal::new(0.0_f32)));
    r.insert_signal(
        "indicator_label",
        DynSignal::from_signal(Signal::new("(1 / 4)".to_string())),
    );
    let slides: Vec<Value> = build_carousel_slides()
        .into_iter()
        .map(IntoRegistryValue::into_registry_value)
        .collect();
    r.insert_value("slides", Value::List(slides));
    r
}

fn build_preview_date_reg() -> ScopeRegistry {
    let mut r = ScopeRegistry::new();
    r.insert_signal(
        "headline",
        DynSignal::from_signal(Signal::new("2026년 5월 15일".to_string())),
    );
    r.insert_signal(
        "month_label",
        DynSignal::from_signal(Signal::new("2026년 5월".to_string())),
    );
    r.insert_signal(
        "iso_input",
        DynSignal::from_signal(Signal::new("2026-05-15".to_string())),
    );
    r.insert_value("cells", Value::List(Vec::new()));
    r
}

fn build_preview_time_reg() -> ScopeRegistry {
    let mut r = ScopeRegistry::new();
    r.insert_signal(
        "formatted_label",
        DynSignal::from_signal(Signal::new("오후 02:30".to_string())),
    );
    r.insert_signal(
        "hour_text",
        DynSignal::from_signal(Signal::new("02".to_string())),
    );
    r.insert_signal(
        "minute_text",
        DynSignal::from_signal(Signal::new("30".to_string())),
    );
    r.insert_signal(
        "period_text",
        DynSignal::from_signal(Signal::new("PM".to_string())),
    );
    r.insert_signal("is_pm", DynSignal::from_signal(Signal::new(true)));
    r.insert_signal("is_24h", DynSignal::from_signal(Signal::new(false)));
    r.insert_signal(
        "hm_value",
        DynSignal::from_signal(Signal::new("14:30".to_string())),
    );
    r
}
