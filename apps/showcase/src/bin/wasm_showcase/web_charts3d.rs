//! Lazy `rAF`-coalesced WebGPU 4× MSAA / WebGL2 host for `#charts-3d-gpu-slot`.

#[path = "web_charts3d_gpu.rs"]
mod gpu;

use crate::features::ShowcaseRuntimeBridge;
use gpu::{init_wgpu_state, WebCharts3dGpuState};
use krui::charts::Chart3dController;
use krui::{wake_ui_loop, Effect, NodeId, ReactiveSession, ViewTree};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

struct SlotSession {
    alive: Rc<Cell<bool>>,
    gpu: Rc<RefCell<Option<WebCharts3dGpuState>>>,
}

/// Handle retained by `WasmShowcaseHost` to flush coalesced 3D chart renders once per `rAF`.
pub struct WebCharts3dHandle {
    sessions: Rc<RefCell<Option<SlotSession>>>,
    dirty: Rc<Cell<bool>>,
    effect: Effect,
}

impl WebCharts3dHandle {
    /// Renders pending 3D camera, wave, palette, or viewport updates at most once per `rAF`.
    pub fn flush_if_dirty(&self, bridge: &ShowcaseRuntimeBridge) {
        if !self.dirty.replace(false) {
            return;
        }
        let Some(ctrl) = bridge.chart3d_controller() else {
            return;
        };
        if !ctrl.camera.is_alive() || !ctrl.spec.is_alive() || !ctrl.theme.is_alive() {
            return;
        }
        let sessions = &self.sessions;
        self.effect.run_tracked(|| {
            track_chart3d_signals(&ctrl);
            if !ctrl.camera.is_alive() || !ctrl.spec.is_alive() || !ctrl.theme.is_alive() {
                return;
            }
            if let Some(sess) = sessions.borrow().as_ref() {
                if let Some(gpu) = sess.gpu.borrow_mut().as_mut() {
                    gpu.sync_and_render(&ctrl);
                }
            }
        });
    }
}

/// Registers lazy mount/unmount hooks for `#charts-3d-gpu-slot` and arms deferred tracking.
pub fn register(tree: &mut ViewTree, bridge: &ShowcaseRuntimeBridge) -> WebCharts3dHandle {
    let session = ReactiveSession::current();
    let sessions: Rc<RefCell<Option<SlotSession>>> = Rc::new(RefCell::new(None));
    let dirty = Rc::new(Cell::new(false));
    let (sessions_mount, sessions_unmount) = (Rc::clone(&sessions), Rc::clone(&sessions));
    let dirty_mount = Rc::clone(&dirty);
    let tree_for_mount = tree.clone();
    let br_mount = bridge.clone();
    let sess_mount = session.clone();

    tree.register_slot_host(
        "charts-3d-gpu-slot",
        move |node_id: NodeId| {
            if let Some(slot_el) = tree_for_mount.browser_element(node_id) {
                mount_charts3d_slot(
                    &slot_el,
                    &br_mount,
                    &sessions_mount,
                    &dirty_mount,
                    &sess_mount,
                );
            }
        },
        move |_node_id: NodeId| {
            if let Some(sess) = sessions_unmount.borrow_mut().take() {
                sess.alive.set(false);
                *sess.gpu.borrow_mut() = None;
            }
        },
    );

    let dirty_cb = Rc::clone(&dirty);
    let effect = Effect::new_deferred(move || {
        dirty_cb.set(true);
        wake_ui_loop();
    });
    if let Some(ctrl_arm) = bridge.chart3d_controller() {
        effect.run_tracked(|| track_chart3d_signals(&ctrl_arm));
    }
    WebCharts3dHandle {
        sessions,
        dirty,
        effect,
    }
}

fn track_chart3d_signals(ctrl: &Chart3dController) {
    let _ = ctrl.camera.try_with(|_| {});
    let _ = ctrl.scene_revision.try_with(|_| {});
    let _ = ctrl.spec.try_with(|_| {});
    let _ = ctrl.theme.try_with(|_| {});
}

fn mount_charts3d_slot(
    slot_el: &web_sys::Element,
    bridge: &ShowcaseRuntimeBridge,
    sessions: &Rc<RefCell<Option<SlotSession>>>,
    dirty: &Rc<Cell<bool>>,
    session: &ReactiveSession,
) {
    if let Some(prev) = sessions.borrow_mut().take() {
        prev.alive.set(false);
        *prev.gpu.borrow_mut() = None;
    }
    let Some(canvas) = create_slot_canvas(slot_el) else {
        return;
    };
    let alive = Rc::new(Cell::new(true));
    let gpu_slot = Rc::new(RefCell::new(None));
    *sessions.borrow_mut() = Some(SlotSession {
        alive: Rc::clone(&alive),
        gpu: Rc::clone(&gpu_slot),
    });
    spawn_gpu_mount(
        canvas,
        alive,
        gpu_slot,
        Rc::clone(dirty),
        bridge.clone(),
        session.clone(),
    );
}

fn create_slot_canvas(slot_el: &web_sys::Element) -> Option<web_sys::HtmlCanvasElement> {
    let doc = web_sys::window()?.document()?;
    let canvas = doc
        .create_element("canvas")
        .ok()?
        .dyn_into::<web_sys::HtmlCanvasElement>()
        .ok()?;
    let _ = canvas.set_attribute(
        "style",
        "width:100%;height:100%;display:block;pointer-events:none;",
    );
    slot_el.set_inner_html("");
    let _ = slot_el.append_child(&canvas);
    Some(canvas)
}

fn spawn_gpu_mount(
    canvas: web_sys::HtmlCanvasElement,
    alive: Rc<Cell<bool>>,
    gpu_slot: Rc<RefCell<Option<WebCharts3dGpuState>>>,
    dirty: Rc<Cell<bool>>,
    bridge: ShowcaseRuntimeBridge,
    sess_async: ReactiveSession,
) {
    wasm_bindgen_futures::spawn_local(async move {
        let Some((mut state, _backend_label)) = init_wgpu_state(canvas).await else {
            return;
        };
        if !alive.get() {
            return;
        }
        attach_resize_observer(&mut state, &gpu_slot, &dirty);
        sess_async.enter(|| {
            if let Some(ctrl) = bridge.chart3d_controller() {
                if ctrl.camera.is_alive() && ctrl.spec.is_alive() && ctrl.theme.is_alive() {
                    state.sync_and_render(&ctrl);
                }
            }
        });
        *gpu_slot.borrow_mut() = Some(state);
        dirty.set(true);
        wake_ui_loop();
    });
}

fn attach_resize_observer(
    state: &mut WebCharts3dGpuState,
    gpu_slot: &Rc<RefCell<Option<WebCharts3dGpuState>>>,
    dirty: &Rc<Cell<bool>>,
) {
    let gpu_ref = Rc::clone(gpu_slot);
    let dirty_ref = Rc::clone(dirty);
    let cb = Closure::wrap(Box::new(move |_: js_sys::Array| {
        if let Some(gpu) = gpu_ref.borrow_mut().as_mut() {
            let _ = gpu.resize_to_canvas();
            dirty_ref.set(true);
            wake_ui_loop();
        }
    }) as Box<dyn FnMut(js_sys::Array)>);
    if let Ok(obs) = web_sys::ResizeObserver::new(cb.as_ref().unchecked_ref()) {
        obs.observe(state.canvas.as_ref());
        state.observer = Some(obs);
        state._observer_cb = Some(cb);
    }
}
