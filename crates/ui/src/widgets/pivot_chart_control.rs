//! Interactive BI Pivot Engine `UserControl` (`PivotChartControl`).
//!
//! [`PivotChartController`]와 내부 3계층 차트 컨트롤러는 컴포넌트 `Scope` 안에
//! 캡슐화되며, 외부는 [`PivotTable`]/[`PivotSpec`]/[`ChartTheme`] 입력 시그널과
//! 요약 스냅샷 이벤트([`PivotSummarySnapshot`])만 교환합니다.

use krui::charts::{ChartTheme, PivotChartController, PivotSpec, PivotTable};
use krui::{component, krui, Callback, Effect, Element, KruiValue, ReadSignal};
use std::cell::Cell;
use std::rc::Rc;

/// 외부 Feature 상태가 표시 배지·축 반전 상태를 관찰할 때 사용하는 읽기 전용 요약 스냅샷.
#[derive(KruiValue, Clone, Debug, Default, PartialEq, Eq)]
pub struct PivotSummarySnapshot {
    pub row_dim_label: String,
    pub col_dim_label: String,
    pub agg_label: String,
    pub view_label: String,
    pub normalize_label: String,
    pub drill_label: String,
    pub summary_label: String,
    pub axis_flipped: bool,
}

/// Interactive BI Pivot Engine을 캡슐화한 순수 `PivotChartControl` 부품.
#[expect(
    clippy::too_many_arguments,
    reason = "Declarative #[prop] PivotChartControl exposes table, spec, theme, DOM identifiers, and summary callback"
)]
#[component]
pub fn PivotChartControl(
    #[prop] table: PivotTable,
    #[prop] spec: ReadSignal<PivotSpec>,
    #[prop] theme: ReadSignal<ChartTheme>,
    #[prop(default = "charts-pivot-overlay".to_string())] overlay_id: String,
    #[prop(default)] test_id: String,
    #[prop(default)] class: String,
    #[prop(default = Callback::noop())] on_summary: Callback<PivotSummarySnapshot>,
) -> Element {
    let ctrl = PivotChartController::new(table, spec.get_untracked(), theme.get_untracked());
    on_summary.emit(snapshot_from_ctrl(&ctrl));

    wire_pivot_sync_effects(&ctrl, spec, theme, on_summary);
    render_pivot_view(&ctrl, test_id, class, overlay_id)
}

fn wire_pivot_sync_effects(
    ctrl: &PivotChartController,
    spec: ReadSignal<PivotSpec>,
    theme: ReadSignal<ChartTheme>,
    on_summary: Callback<PivotSummarySnapshot>,
) {
    let ctrl_spec = ctrl.clone();
    let first_spec = Rc::new(Cell::new(true));
    let _ = Effect::new(move || {
        let next_spec = spec.get();
        if first_spec.replace(false) {
            return;
        }
        ctrl_spec.spec.set(next_spec);
        ctrl_spec.recompute();
        on_summary.emit(snapshot_from_ctrl(&ctrl_spec));
    });

    let ctrl_theme = ctrl.clone();
    let first_theme = Rc::new(Cell::new(true));
    let _ = Effect::new(move || {
        let next_theme = theme.get();
        if first_theme.replace(false) {
            return;
        }
        ctrl_theme.apply_chart_theme(next_theme);
    });
}

fn snapshot_from_ctrl(ctrl: &PivotChartController) -> PivotSummarySnapshot {
    PivotSummarySnapshot {
        row_dim_label: ctrl.row_dim_label.get_untracked(),
        col_dim_label: ctrl.col_dim_label.get_untracked(),
        agg_label: ctrl.agg_label.get_untracked(),
        view_label: ctrl.view_label.get_untracked(),
        normalize_label: ctrl.normalize_label.get_untracked(),
        drill_label: ctrl.drill_label.get_untracked(),
        summary_label: ctrl.summary_label.get_untracked(),
        axis_flipped: ctrl.axis_flipped.get_untracked(),
    }
}

fn render_pivot_view(
    ctrl: &PivotChartController,
    test_id: String,
    class: String,
    overlay_id: String,
) -> Element {
    let row_dim_label = ctrl.row_dim_label;
    let col_dim_label = ctrl.col_dim_label;
    let drill_label = ctrl.drill_label;
    let summary_label = ctrl.summary_label;
    let chart = &ctrl.chart;
    let data_draw = chart.data_draw.clone();
    let overlay_draw = chart.overlay_draw.clone();
    let on_pointer_down = chart.on_pointer_down.clone();
    let on_pointer_move = chart.on_pointer_move.clone();
    let on_pointer_up = chart.on_pointer_up.clone();
    let on_wheel = chart.on_wheel.clone();
    let legend_items = chart.legend_items;
    let tooltip_x = chart.tooltip_x;
    let tooltip_y = chart.tooltip_y;
    let tooltip_opacity = chart.tooltip_opacity;
    let tooltip_title = chart.tooltip_title;
    let tooltip_items = chart.tooltip_items;
    let on_toggle_series = Callback::new({
        let c = ctrl.chart.clone();
        move |series_id: u32| c.toggle_series(series_id)
    });

    krui! {
        <div data-testid={test_id} class="krui-ui-chart-control {class}" style="display: flex; flex-direction: column; width: 100%; min-width: 0px; gap: 10px;">
            <div class="krui-chart-docked">
                <span>{"Rows: "}{row_dim_label}{" · Cols: "}{col_dim_label}{" · "}{drill_label}</span>
                <span>{summary_label}</span>
            </div>
            <div class="krui-chart-legend">
                <for each={item in legend_items} key={item.id}>
                    <button type="button" class="krui-chart-legend-pill" data-visible={item.visible} onclick={move || on_toggle_series.emit(item.with_untracked(|i| i.id))}>
                        <div class="krui-chart-swatch" style="background-color: {item.color_css};"></div>
                        <span>{item.name}</span>
                    </button>
                </for>
            </div>
            <div class="krui-chart-stage" style="position: relative; width: 100%; min-height: 240px;">
                <canvas class="krui-chart-layer-data" style="position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; pointer-events: none;" draw={data_draw} />
                <canvas data-overlay={overlay_id} class="krui-chart-layer-overlay" style="position: absolute; left: 0px; top: 0px; width: 100%; height: 100%;" draw={overlay_draw} onpointerdown={on_pointer_down} onpointermove={on_pointer_move} onpointerup={on_pointer_up} onwheel={on_wheel} />
                <div class="krui-chart-tooltip" style="transform: translateX({tooltip_x}px) translateY({tooltip_y}px); opacity: {tooltip_opacity};">
                    <span class="krui-chart-tooltip-title">{tooltip_title}</span>
                    <for each={row in tooltip_items} key={row.id}>
                        <div class="krui-chart-tooltip-row">
                            <span class="krui-chart-tooltip-name">{row.label}</span>
                            <span class="krui-chart-tooltip-val">{row.value}</span>
                        </div>
                    </for>
                </div>
            </div>
        </div>
    }
}
