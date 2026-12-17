//! 3D Surface · Bars · Scatter `UserControl` (`Chart3dControl`).
//!
//! [`Chart3dController`]와 Z-버퍼 피킹·오빗 카메라·웨이브 상태는 컴포넌트 `Scope`
//! 내부에 캡슐화되며, GPU 호스트 브리지(`desktop_3d`/`web_charts3d`)에는
//! `on_controller_mount` 콜백과 `Scope::on_cleanup` 정리 훅만 노출합니다.

use krui::charts::{CameraPreset3d, Chart3dController, Chart3dDataset, Chart3dSpec, ChartTheme};
use krui::{component, krui, Callback, Effect, Element, ReadSignal, Scope};
use std::cell::Cell;
use std::rc::Rc;

/// Hardware MSAA GPU 슬롯과 3D 오버레이 피킹/오빗을 결합한 자족적 `Chart3dControl` 부품.
#[expect(
    clippy::too_many_arguments,
    reason = "Declarative #[prop] Chart3dControl binds spec, dataset, theme, camera preset, and GPU mount hooks"
)]
#[component]
pub fn Chart3dControl(
    #[prop] spec: ReadSignal<Chart3dSpec>,
    #[prop] dataset: ReadSignal<Chart3dDataset>,
    #[prop] theme: ReadSignal<ChartTheme>,
    #[prop] camera_snap: ReadSignal<(u64, CameraPreset3d)>,
    #[prop] auto_orbit: ReadSignal<bool>,
    #[prop] live_wave: ReadSignal<bool>,
    #[prop(default = "charts-3d-gpu-slot".to_string())] gpu_slot_id: String,
    #[prop(default = "charts-3d-overlay".to_string())] overlay_id: String,
    #[prop(default)] test_id: String,
    #[prop(default)] class: String,
    #[prop(default = Callback::noop())] on_controller_mount: Callback<Option<Chart3dController>>,
) -> Element {
    let init_spec = spec.get_untracked();
    let init_ds = dataset.get_untracked();
    let init_kind = init_spec.kind;
    let ctrl = Chart3dController::new(init_spec, init_ds, theme.get_untracked());
    sync_orbit_and_wave(
        &ctrl,
        Chart3dMotionTarget {
            auto_orbit: auto_orbit.get_untracked(),
            live_wave: live_wave.get_untracked(),
        },
    );

    on_controller_mount.emit(Some(ctrl.clone()));
    Scope::current().on_cleanup(move || on_controller_mount.emit(None));

    wire_chart3d_model_effects(&ctrl, spec, dataset, theme, init_kind);
    wire_chart3d_camera_and_motion(&ctrl, camera_snap, auto_orbit, live_wave);
    render_chart3d_view(&ctrl, test_id, class, gpu_slot_id, overlay_id)
}

#[derive(Clone, Copy)]
struct Chart3dMotionTarget {
    auto_orbit: bool,
    live_wave: bool,
}

fn sync_orbit_and_wave(ctrl: &Chart3dController, target: Chart3dMotionTarget) {
    if ctrl.auto_orbit.get_untracked() != target.auto_orbit {
        ctrl.toggle_auto_orbit();
    }
    if ctrl.live_wave.get_untracked() != target.live_wave {
        ctrl.toggle_live_wave();
    }
}

fn apply_same_kind_spec_updates(ctrl: &Chart3dController, next_spec: &Chart3dSpec) {
    let prev = ctrl.spec.get_untracked();
    ctrl.set_color_map(next_spec.color_map);
    if prev.wireframe != next_spec.wireframe {
        ctrl.toggle_wireframe();
    }
    if prev.contours != next_spec.contours {
        ctrl.toggle_contours();
    }
    if prev.floor_projection != next_spec.floor_projection {
        ctrl.toggle_floor_projection();
    }
}

fn wire_chart3d_model_effects(
    ctrl: &Chart3dController,
    spec: ReadSignal<Chart3dSpec>,
    dataset: ReadSignal<Chart3dDataset>,
    theme: ReadSignal<ChartTheme>,
    init_kind: krui::charts::Chart3dKind,
) {
    let ctrl_spec = ctrl.clone();
    let last_kind = Rc::new(Cell::new(init_kind));
    let last_kind_ds = Rc::clone(&last_kind);
    let first_spec = Rc::new(Cell::new(true));
    let _ = Effect::new(move || {
        let next_spec = spec.get();
        if first_spec.replace(false) {
            return;
        }
        if next_spec.kind != last_kind.get() {
            last_kind.set(next_spec.kind);
            ctrl_spec.set_model(next_spec, dataset.get_untracked());
        } else {
            apply_same_kind_spec_updates(&ctrl_spec, &next_spec);
        }
    });

    let ctrl_ds = ctrl.clone();
    let first_ds = Rc::new(Cell::new(true));
    let _ = Effect::new(move || {
        let next_ds = dataset.get();
        if first_ds.replace(false) {
            return;
        }
        if spec.with_untracked(|sp| sp.kind) != last_kind_ds.get() {
            return;
        }
        ctrl_ds.set_dataset(next_ds);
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

fn wire_chart3d_camera_and_motion(
    ctrl: &Chart3dController,
    camera_snap: ReadSignal<(u64, CameraPreset3d)>,
    auto_orbit: ReadSignal<bool>,
    live_wave: ReadSignal<bool>,
) {
    let ctrl_cam = ctrl.clone();
    let last_snap_seq = Rc::new(Cell::new(camera_snap.get_untracked().0));
    let _ = Effect::new(move || {
        let (seq, preset) = camera_snap.get();
        if seq != last_snap_seq.replace(seq) {
            ctrl_cam.set_camera_preset(preset);
        }
    });

    let ctrl_motion = ctrl.clone();
    let first_motion = Rc::new(Cell::new(true));
    let _ = Effect::new(move || {
        let want_orbit = auto_orbit.get();
        let want_wave = live_wave.get();
        if first_motion.replace(false) {
            return;
        }
        sync_orbit_and_wave(
            &ctrl_motion,
            Chart3dMotionTarget {
                auto_orbit: want_orbit,
                live_wave: want_wave,
            },
        );
    });
}

fn render_chart3d_view(
    ctrl: &Chart3dController,
    test_id: String,
    class: String,
    gpu_slot_id: String,
    overlay_id: String,
) -> Element {
    let docked_summary = ctrl.docked_summary;
    let camera_status = ctrl.camera_status;
    let overlay_draw = ctrl.overlay_draw.clone();
    let on_pointer_down = ctrl.on_pointer_down.clone();
    let on_pointer_move = ctrl.on_pointer_move.clone();
    let on_pointer_up = ctrl.on_pointer_up.clone();
    let on_wheel = ctrl.on_wheel.clone();
    let on_pinch = ctrl.on_pinch.clone();
    let tooltip_x = ctrl.tooltip_x;
    let tooltip_y = ctrl.tooltip_y;
    let tooltip_opacity = ctrl.tooltip_opacity;
    let tooltip_title = ctrl.tooltip_title;
    let tooltip_items = ctrl.tooltip_items;

    krui! {
        <div data-testid={test_id} class="krui-ui-chart-control {class}" style="display: flex; flex-direction: column; width: 100%; min-width: 0px; gap: 10px;">
            <div class="krui-chart-docked">
                <span>{docked_summary}</span>
                <span>{camera_status}</span>
            </div>
            <div class="krui-chart-stage-3d" style="position: relative; width: 100%; min-height: 240px;">
                <div id="charts-3d-gpu-slot" data-gpu-slot={gpu_slot_id} class="krui-chart-layer-data" style="position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; pointer-events: none;"></div>
                <canvas id="charts-3d-overlay" data-overlay={overlay_id} class="krui-chart-layer-overlay" style="position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; touch-action: none;" draw={overlay_draw} onpointerdown={on_pointer_down} onpointermove={on_pointer_move} onpointerup={on_pointer_up} onwheel={on_wheel} onpinch={on_pinch} />
                <div class="krui-chart-tooltip krui-chart-tooltip-dark" style="transform: translateX({tooltip_x}px) translateY({tooltip_y}px); opacity: {tooltip_opacity};">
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
