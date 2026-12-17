//! 3-layer Data / Overlay / Chrome 2D 차트 `UserControl` (`Chart2dControl`).
//!
//! [`ChartController`] 수명·캔버스 드로잉·줌/팬/호버 인터랙션은 컴포넌트 `Scope` 내부에
//! 캡슐화되며, 외부 feature 슬라이스는 `ChartSpec`/`ChartDataset`/`ChartTheme` 시그널과
//! 증분 라이브 틱(`ChartLiveTickBatch`)만 주입합니다.

use krui::charts::{
    build_legend_items, ChartController, ChartDataset, ChartSpec, ChartTheme, Domain, SeriesData,
};
use krui::{component, krui, Callback, Effect, Element, ReadSignal, Signal};
use std::cell::Cell;
use std::rc::Rc;

const MAX_LIVE_SERIES_POINTS: usize = 100_000;

/// 증분 OHLCV + 보조지표 1틱 데이터 (`Chart2dControl` 라이브 스트리밍용).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartLiveTickBatch {
    pub seq: u64,
    pub time: f64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub bb_upper: f64,
    pub bb_lower: f64,
    pub sma: f64,
    pub ema: f64,
    pub rsi: f64,
}

impl ChartLiveTickBatch {
    /// Returns `true` when every numeric value in the batch is finite (`!NaN && !Infinity`).
    pub fn all_finite(&self) -> bool {
        [
            self.time,
            self.open,
            self.high,
            self.low,
            self.close,
            self.volume,
            self.bb_upper,
            self.bb_lower,
            self.sma,
            self.ema,
            self.rsi,
        ]
        .into_iter()
        .all(f64::is_finite)
    }
}

/// 50K OHLCV·스타일·도넛/레이더 차트를 캡슐화한 자족적 `Chart2dControl` 부품.
#[expect(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "Declarative #[prop] Chart2dControl exposes spec, dataset, theme, and optional DOM/toggle hooks"
)]
#[component]
pub fn Chart2dControl(
    #[prop] spec: ReadSignal<ChartSpec>,
    #[prop] dataset: ReadSignal<ChartDataset>,
    #[prop] theme: ReadSignal<ChartTheme>,
    #[prop(default)] overlay_id: String,
    #[prop(default = "krui-chart-stage".to_string())] stage_class: String,
    #[prop(default = "krui-chart-tooltip".to_string())] tooltip_class: String,
    #[prop(default = true)] with_wheel: bool,
    #[prop(default = true)] show_docked_bar: bool,
    #[prop(default = true)] show_legend: bool,
    #[prop(default = f64::NAN)] initial_x_min: f64,
    #[prop(default = f64::NAN)] initial_x_max: f64,
    #[prop(default)] reset_zoom_seq: Option<ReadSignal<u64>>,
    #[prop(default)] live_append: Option<ReadSignal<Option<ChartLiveTickBatch>>>,
    #[prop(default)] test_id: String,
    #[prop(default)] class: String,
) -> Element {
    let init_ds = dataset.get_untracked();
    let init_rev = init_ds.revision;
    let ctrl = ChartController::new(spec.get_untracked(), init_ds, theme.get_untracked());
    if initial_x_min.is_finite() && initial_x_max.is_finite() && initial_x_max > initial_x_min {
        ctrl.set_x_domain(Domain::normalized(initial_x_min, initial_x_max));
    }

    wire_chart2d_sync_effects(&ctrl, spec, dataset, theme, init_rev);
    wire_chart2d_action_effects(&ctrl, reset_zoom_seq, live_append);
    render_chart2d_view(
        &ctrl,
        Chart2dDomAttrs {
            test_id,
            class,
            overlay_id,
            stage_class,
            tooltip_class,
        },
        Chart2dViewSignals {
            show_bar: Signal::new(show_docked_bar),
            show_legend: Signal::new(show_legend),
            with_wheel: Signal::new(with_wheel),
        },
    )
}

fn wire_chart2d_sync_effects(
    ctrl: &ChartController,
    spec: ReadSignal<ChartSpec>,
    dataset: ReadSignal<ChartDataset>,
    theme: ReadSignal<ChartTheme>,
    init_rev: u64,
) {
    let ctrl_model = ctrl.clone();
    let last_ds_rev = Rc::new(Cell::new(init_rev));
    let first_model = Rc::new(Cell::new(true));
    let _ = Effect::new(move || {
        let next_spec = spec.get();
        let next_rev = dataset.with(|d| d.revision);
        if first_model.replace(false) {
            return;
        }
        if next_rev != last_ds_rev.get() {
            last_ds_rev.set(next_rev);
            ctrl_model.set_model(next_spec, dataset.get_untracked(), true);
        } else {
            let minimap = next_spec.minimap;
            ctrl_model.spec.set(next_spec);
            ctrl_model.set_minimap_mode(minimap);
            let th = ctrl_model.theme.get_untracked();
            let leg = ctrl_model
                .spec
                .with_untracked(|sp| build_legend_items(sp, &th));
            ctrl_model.legend_items.set(leg);
        }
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

fn wire_chart2d_action_effects(
    ctrl: &ChartController,
    reset_zoom_seq: Option<ReadSignal<u64>>,
    live_append: Option<ReadSignal<Option<ChartLiveTickBatch>>>,
) {
    if let Some(zoom_sig) = reset_zoom_seq {
        let ctrl_zoom = ctrl.clone();
        let last_seq = Rc::new(Cell::new(zoom_sig.get_untracked()));
        let _ = Effect::new(move || {
            let seq = zoom_sig.get();
            if seq != last_seq.replace(seq) {
                ctrl_zoom.reset_zoom();
            }
        });
    }
    if let Some(live_sig) = live_append {
        let ctrl_live = ctrl.clone();
        let last_seq = Rc::new(Cell::new(
            live_sig.get_untracked().map_or(0, |tick| tick.seq),
        ));
        let _ = Effect::new(move || {
            if let Some(batch) = live_sig.get() {
                if batch.seq != last_seq.replace(batch.seq) && batch.all_finite() {
                    ctrl_live.update_dataset(|ds| apply_live_tick_batch(ds, &batch));
                }
            }
        });
    }
}

fn apply_live_tick_batch(ds: &mut ChartDataset, batch: &ChartLiveTickBatch) {
    apply_live_tick_batch_capped(ds, batch, MAX_LIVE_SERIES_POINTS);
}

fn apply_live_tick_batch_capped(ds: &mut ChartDataset, batch: &ChartLiveTickBatch, cap: usize) {
    if !batch.all_finite() {
        return;
    }
    if let Some(SeriesData::Ohlc(ohlc)) = ds.series.first_mut() {
        ohlc.append(
            batch.time,
            batch.open,
            batch.high,
            batch.low,
            batch.close,
            batch.volume,
        );
        ohlc.retain_latest(cap);
    }
    if let Some(SeriesData::Band(bb)) = ds.series.get_mut(1) {
        bb.append(batch.time, batch.bb_upper, batch.bb_lower);
        bb.retain_latest(cap);
    }
    for (idx, val) in [(2, batch.sma), (3, batch.ema), (4, batch.rsi)] {
        if let Some(SeriesData::Xy(col)) = ds.series.get_mut(idx) {
            col.append(batch.time, val);
            col.retain_latest(cap);
        }
    }
    ds.revision = ds.revision.wrapping_add(1);
}

struct Chart2dDomAttrs {
    test_id: String,
    class: String,
    overlay_id: String,
    stage_class: String,
    tooltip_class: String,
}

struct Chart2dViewSignals {
    show_bar: Signal<bool>,
    show_legend: Signal<bool>,
    with_wheel: Signal<bool>,
}

fn render_chart2d_view(
    ctrl: &ChartController,
    attrs: Chart2dDomAttrs,
    toggles: Chart2dViewSignals,
) -> Element {
    let Chart2dDomAttrs {
        test_id,
        class,
        overlay_id,
        stage_class,
        tooltip_class,
    } = attrs;
    let Chart2dViewSignals {
        show_bar: show_bar_sig,
        show_legend: show_leg_sig,
        with_wheel: wheel_sig,
    } = toggles;
    let data_draw = ctrl.data_draw.clone();
    let overlay_draw = ctrl.overlay_draw.clone();
    let on_pointer_down = ctrl.on_pointer_down.clone();
    let on_pointer_move = ctrl.on_pointer_move.clone();
    let on_pointer_up = ctrl.on_pointer_up.clone();
    let on_wheel = ctrl.on_wheel.clone();
    let legend_items = ctrl.legend_items;
    let tooltip_x = ctrl.tooltip_x;
    let tooltip_y = ctrl.tooltip_y;
    let tooltip_opacity = ctrl.tooltip_opacity;
    let tooltip_title = ctrl.tooltip_title;
    let tooltip_items = ctrl.tooltip_items;
    let docked_summary = ctrl.docked_summary;
    let viewport_status = ctrl.viewport_status;
    let on_toggle_series = Callback::new({
        let c = ctrl.clone();
        move |series_id: u32| c.toggle_series(series_id)
    });

    krui! {
        <div data-testid={test_id} class="krui-ui-chart-control {class}" style="display: flex; flex-direction: column; width: 100%; min-width: 0px; gap: 10px;">
            <if test={show_bar_sig}>
                <div class="krui-chart-docked">
                    <span>{docked_summary}</span>
                    <span>{viewport_status}</span>
                </div>
            </if>
            <if test={show_leg_sig}>
                <div class="krui-chart-legend">
                    <for each={item in legend_items} key={item.id}>
                        <button type="button" class="krui-chart-legend-pill" data-visible={item.visible} onclick={move || on_toggle_series.emit(item.with_untracked(|i| i.id))}>
                            <div class="krui-chart-swatch" style="background-color: {item.color_css};"></div>
                            <span>{item.name}</span>
                        </button>
                    </for>
                </div>
            </if>
            <div class={stage_class} style="position: relative; width: 100%; min-height: 240px;">
                <canvas class="krui-chart-layer-data" style="position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; pointer-events: none;" draw={data_draw} />
                <if test={wheel_sig}>
                    <canvas data-overlay={overlay_id} class="krui-chart-layer-overlay" style="position: absolute; left: 0px; top: 0px; width: 100%; height: 100%;" draw={overlay_draw} onpointerdown={on_pointer_down} onpointermove={on_pointer_move} onpointerup={on_pointer_up} onwheel={on_wheel} />
                <else>
                    <canvas data-overlay={overlay_id} class="krui-chart-layer-overlay" style="position: absolute; left: 0px; top: 0px; width: 100%; height: 100%;" draw={overlay_draw} onpointerdown={on_pointer_down} onpointermove={on_pointer_move} onpointerup={on_pointer_up} />
                </if>
                <div class={tooltip_class} style="transform: translateX({tooltip_x}px) translateY({tooltip_y}px); opacity: {tooltip_opacity};">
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

#[cfg(test)]
mod tests {
    use super::*;
    use krui::charts::{BandColumns, OhlcColumns, XyColumns};

    fn sample_tick(seq: u64, time: f64) -> ChartLiveTickBatch {
        ChartLiveTickBatch {
            seq,
            time,
            open: 10.0,
            high: 12.0,
            low: 9.0,
            close: 11.0,
            volume: 100.0,
            bb_upper: 13.0,
            bb_lower: 8.0,
            sma: 10.5,
            ema: 10.7,
            rsi: 55.0,
        }
    }

    #[test]
    fn live_tick_batch_rejects_non_finite_and_caps_rolling_history() {
        let mut bad = sample_tick(1, f64::NAN);
        assert!(!bad.all_finite());
        bad.time = 1.0;
        bad.rsi = f64::INFINITY;
        assert!(!bad.all_finite());

        let mut ds = ChartDataset::new();
        ds.push_series(SeriesData::Ohlc(OhlcColumns::default()));
        ds.push_series(SeriesData::Band(BandColumns::default()));
        ds.push_series(SeriesData::Xy(XyColumns::default()));
        ds.push_series(SeriesData::Xy(XyColumns::default()));
        ds.push_series(SeriesData::Xy(XyColumns::default()));

        let rev_before = ds.revision;
        apply_live_tick_batch_capped(&mut ds, &bad, 3);
        assert_eq!(ds.revision, rev_before);
        assert_eq!(ds.series[0].len(), 0);

        for i in 1..=5_u64 {
            apply_live_tick_batch_capped(&mut ds, &sample_tick(i, i as f64), 3);
        }
        assert_eq!(
            ds.series.iter().map(SeriesData::len).collect::<Vec<_>>(),
            vec![3; 5]
        );
        let SeriesData::Ohlc(ohlc) = &ds.series[0] else {
            panic!("expected ohlc");
        };
        assert_eq!(ohlc.time, vec![3.0, 4.0, 5.0]);
    }
}
