//! 3D Charts GPU mount stage wrapping [`Chart3dControl`] and `ShowcaseRuntimeBridge`.

mod state;

use crate::features::runtime_bridge::ShowcaseRuntimeBridge;
use crate::services::{
    chart_color_pack_for_state, Chart3dColormapKind, Chart3dModeKind, Chart3dModelRequest,
    ShowcaseServices,
};
use krui::charts::{CameraPreset3d, Chart3dDataset, Chart3dSpec, ChartTheme, VisibilityMode};
use krui::{
    batch, component, include_krui, krui, try_use_service, AsyncWatch, Callback, ColorScheme,
    Effect, Element, ReadSignal, Scope,
};
use krui_ui::Chart3dControl;
use state::Charts3dStageState;
use std::cell::Cell;
use std::rc::Rc;

/// Template path relative to `apps/showcase` for preflight verification.
pub const VIEW_REL_PATH: &str = "src/features/charts_3d_stage/view.krui";

/// Standalone 3D Charts stage connecting [`Chart3dControl`] to desktop/WASM wgpu slots.
#[component]
pub fn Charts3dStageFeature(
    #[prop] kind: ReadSignal<Chart3dModeKind>,
    #[prop] colormap: ReadSignal<Chart3dColormapKind>,
    #[prop] wireframe: ReadSignal<bool>,
    #[prop] contours: ReadSignal<bool>,
    #[prop] floor_map: ReadSignal<bool>,
    #[prop] camera_snap: ReadSignal<(u64, CameraPreset3d)>,
) -> Element {
    let services =
        try_use_service::<ShowcaseServices>().unwrap_or_else(ShowcaseServices::new_in_memory);
    let state = Charts3dStageState::new(services.charts.clone());

    wire_color_sync(&state);
    wire_model_and_camera(
        &state,
        Chart3dStageInputs {
            kind,
            colormap,
            wireframe,
            contours,
            floor_map,
            camera_snap,
        },
    );

    include_krui!("src/features/charts_3d_stage/view.krui")
}

#[component]
fn Chart3dBridgeMount(
    #[prop] spec: ReadSignal<Chart3dSpec>,
    #[prop] dataset: ReadSignal<Chart3dDataset>,
    #[prop] theme: ReadSignal<ChartTheme>,
    #[prop] camera_snap: ReadSignal<(u64, CameraPreset3d)>,
    #[prop] auto_orbit: ReadSignal<bool>,
    #[prop] live_wave: ReadSignal<bool>,
) -> Element {
    let bridge = try_use_service::<ShowcaseRuntimeBridge>().unwrap_or_default();
    let bridge_clean = bridge.clone();
    Scope::current().on_cleanup(move || bridge_clean.set_chart3d_controller(None));
    let on_mount = Callback::new(move |ctrl| bridge.set_chart3d_controller(ctrl));
    krui! {
        <Chart3dControl
            spec={spec}
            dataset={dataset}
            theme={theme}
            camera_snap={camera_snap}
            auto_orbit={auto_orbit}
            live_wave={live_wave}
            test_id="charts-3d-control"
            on_controller_mount={on_mount}
        />
    }
}

/// Service-free standalone preview registry for build/integration preflight.
#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub fn preview_registry() -> Result<krui::RegistryRef, String> {
    Ok(std::rc::Rc::new(Charts3dStageState::preview_registry()))
}

#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]
pub(in crate::features) fn live_registry(services: &ShowcaseServices) -> krui::RegistryRef {
    use crate::features::preview_support::{expect_unit, overlay_methods};
    let st = Charts3dStageState::new(services.charts.clone());
    overlay_methods(
        st,
        &[("toggle_orbit", 0), ("toggle_live_wave", 0)],
        |s, name, args| match name {
            "toggle_orbit" => Some(expect_unit(name, args).map(|()| {
                s.toggle_orbit();
                krui::Value::Unit
            })),
            "toggle_live_wave" => Some(expect_unit(name, args).map(|()| {
                s.toggle_live_wave();
                krui::Value::Unit
            })),
            _ => None,
        },
    )
}

fn wire_color_sync(state: &Charts3dStageState) {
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

struct Chart3dStageInputs {
    kind: ReadSignal<Chart3dModeKind>,
    colormap: ReadSignal<Chart3dColormapKind>,
    wireframe: ReadSignal<bool>,
    contours: ReadSignal<bool>,
    floor_map: ReadSignal<bool>,
    camera_snap: ReadSignal<(u64, CameraPreset3d)>,
}

fn wire_model_and_camera(state: &Charts3dStageState, inputs: Chart3dStageInputs) {
    let Chart3dStageInputs {
        kind,
        colormap,
        wireframe,
        contours,
        floor_map,
        camera_snap,
    } = inputs;
    let svc = state.service_ref().clone();
    let spec_sig = state.spec;
    let ds_sig = state.dataset;
    let first = Rc::new(Cell::new(true));
    Effect::new(move || {
        let k = kind.get();
        let cm = colormap.get();
        let vis = |b: bool| {
            if b {
                VisibilityMode::Visible
            } else {
                VisibilityMode::Hidden
            }
        };
        let wf = vis(wireframe.get());
        let ct = vis(contours.get());
        let fm = vis(floor_map.get());
        if first.replace(false) {
            return;
        }
        let (sp, ds) = svc.build_3d_model(Chart3dModelRequest {
            kind: k,
            cmap: cm,
            wireframe: wf,
            contours: ct,
            floor_map: fm,
        });
        batch(move || {
            spec_sig.set(sp);
            ds_sig.set(ds);
        });
    });

    let snap_sig = state.camera_snap;
    Effect::new(move || {
        snap_sig.set(camera_snap.get());
    });
}
