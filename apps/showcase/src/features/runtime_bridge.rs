//! Non-presenter host runtime bridge connecting GPU 3D mount slots, desktop frame driver,
//! and test probes without placing GPU controllers or test handles inside any `#[state_holder]`.

use crate::orbit_camera::{
    DEFAULT_MODEL_SCALE, DEFAULT_ORBIT_DIST, DEFAULT_ORBIT_PITCH_DEG, DEFAULT_ORBIT_YAW_DEG,
};
use crate::services::EngineMode3d;
use krui::charts::Chart3dController;
use krui::Signal;
use std::cell::RefCell;
use std::rc::Rc;

/// Signals exposed by the mounted 3D viewport stage for the desktop/WASM GPU host and frame driver.
#[derive(Clone, Copy)]
pub struct Viewport3dHostHandles {
    pub engine_mode: Signal<EngineMode3d>,
    pub orbit_yaw: Signal<f32>,
    pub orbit_pitch: Signal<f32>,
    pub orbit_dist: Signal<f32>,
    pub model_scale: Signal<f32>,
    pub auto_spin: Signal<bool>,
    pub dragging: Signal<bool>,
    pub model_stats: Signal<String>,
    pub ecs_telemetry: Signal<String>,
    pub camera_readout: Signal<String>,
}

/// Host-side bridge shared across [`ShowcaseRoot`](crate::features::shell::ShowcaseRoot),
/// desktop/WASM GPU slot hosts, and headless verification gates.
///
/// Strictly NOT a `#[state_holder]`: holds imperative GPU/animation handles in `Scope`
/// cleanup-safe storage so business presenters remain 100% slim and testable.
#[derive(Clone, Default)]
pub struct ShowcaseRuntimeBridge {
    active_chart3d: Rc<RefCell<Option<Chart3dController>>>,
    viewport3d: Rc<RefCell<Option<Viewport3dHostHandles>>>,
    carousel_drag_px: Rc<RefCell<Option<Signal<Option<f32>>>>>,
    stock_live_enabled: Rc<RefCell<Option<Signal<bool>>>>,
}

impl ShowcaseRuntimeBridge {
    /// Creates a new empty host bridge.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers or clears the mounted [`Chart3dController`] from [`Chart3dControl`].
    pub fn set_chart3d_controller(&self, ctrl: Option<Chart3dController>) {
        *self.active_chart3d.borrow_mut() = ctrl;
    }

    /// Returns a cloned handle to the currently mounted [`Chart3dController`], if any.
    #[must_use]
    pub fn chart3d_controller(&self) -> Option<Chart3dController> {
        self.active_chart3d
            .borrow()
            .as_ref()
            .filter(|c| c.camera.is_alive() && c.spec.is_alive() && c.theme.is_alive())
            .cloned()
    }

    /// Registers the active 3D viewport signal bundle when the 3D stage mounts.
    pub fn register_viewport3d_handles(&self, handles: Viewport3dHostHandles) {
        *self.viewport3d.borrow_mut() = Some(handles);
    }

    /// Clears the active 3D viewport signal bundle on scope cleanup.
    pub fn clear_viewport3d_handles(&self) {
        *self.viewport3d.borrow_mut() = None;
    }

    /// Returns the active 3D viewport handles if currently mounted.
    #[must_use]
    pub fn viewport3d_handles(&self) -> Option<Viewport3dHostHandles> {
        *self.viewport3d.borrow()
    }

    /// Returns active 3D engine mode (`0` = Raw wgpu, `1` = Bevy ECS) when mounted.
    #[must_use]
    pub fn viewport_engine_mode(&self) -> Option<EngineMode3d> {
        self.viewport3d
            .borrow()
            .as_ref()
            .and_then(|h| read_alive(h.engine_mode))
    }

    /// Updates engine mode and syncs the readout telemetry string when mounted.
    pub fn set_viewport_engine_mode(&self, mode: EngineMode3d) {
        let Some(h) = *self.viewport3d.borrow() else {
            return;
        };
        if h.engine_mode.is_alive() {
            h.engine_mode.set(mode);
        }
    }

    /// Reads current viewport yaw in degrees (`DEFAULT_ORBIT_YAW_DEG` when unmounted).
    #[must_use]
    pub fn viewport_yaw_deg(&self) -> f32 {
        self.viewport3d
            .borrow()
            .as_ref()
            .and_then(|h| read_alive(h.orbit_yaw))
            .unwrap_or(DEFAULT_ORBIT_YAW_DEG)
    }

    /// Reads current viewport pitch in degrees (`DEFAULT_ORBIT_PITCH_DEG` when unmounted).
    #[must_use]
    pub fn viewport_pitch_deg(&self) -> f32 {
        self.viewport3d
            .borrow()
            .as_ref()
            .and_then(|h| read_alive(h.orbit_pitch))
            .unwrap_or(DEFAULT_ORBIT_PITCH_DEG)
    }

    /// Reads current viewport camera distance (`DEFAULT_ORBIT_DIST` when unmounted).
    #[must_use]
    pub fn viewport_dist(&self) -> f32 {
        self.viewport3d
            .borrow()
            .as_ref()
            .and_then(|h| read_alive(h.orbit_dist))
            .unwrap_or(DEFAULT_ORBIT_DIST)
    }

    /// Reads current viewport model scale (`DEFAULT_MODEL_SCALE` when unmounted).
    #[must_use]
    pub fn viewport_model_scale(&self) -> f32 {
        self.viewport3d
            .borrow()
            .as_ref()
            .and_then(|h| read_alive(h.model_scale))
            .unwrap_or(DEFAULT_MODEL_SCALE)
    }

    /// Returns whether viewport turntable auto-spin should advance right now.
    #[must_use]
    pub fn is_viewport_spinning(&self) -> bool {
        let Some(h) = *self.viewport3d.borrow() else {
            return false;
        };
        let auto = read_alive(h.auto_spin).unwrap_or(false);
        let dragging = read_alive(h.dragging).unwrap_or(false);
        auto && !dragging
    }

    /// Applies an animation tick step to the mounted viewport yaw signal and refreshes readout.
    pub fn update_viewport_yaw(&self, f: impl FnOnce(f32) -> f32) -> bool {
        let Some(h) = *self.viewport3d.borrow() else {
            return false;
        };
        if !h.orbit_yaw.is_alive() {
            return false;
        }
        let next_yaw = f(read_alive(h.orbit_yaw).unwrap_or(DEFAULT_ORBIT_YAW_DEG));
        h.orbit_yaw.set(next_yaw);
        sync_camera_readout_signal(&h, next_yaw);
        true
    }

    /// Updates model stats and ECS telemetry strings reported by the GPU 3D host.
    pub fn update_viewport_telemetry(&self, stats: String, ecs: String) {
        let Some(h) = *self.viewport3d.borrow() else {
            return;
        };
        if h.model_stats.is_alive() {
            h.model_stats.set(stats);
        }
        if h.ecs_telemetry.is_alive() {
            h.ecs_telemetry.set(ecs);
        }
    }

    /// Registers the containment carousel's smooth 0-relayout drag signal.
    pub fn set_carousel_drag_signal(&self, sig: Option<Signal<Option<f32>>>) {
        *self.carousel_drag_px.borrow_mut() = sig;
    }

    /// Sets a smooth `translateX` drag override (`Some(px)`) or clears back to index snap (`None`).
    pub fn set_carousel_drag_px(&self, offset_px: Option<f32>) {
        let opt = *self.carousel_drag_px.borrow();
        if let Some(sig) = opt {
            if sig.is_alive() {
                sig.set(offset_px);
            }
        }
    }

    /// Registers the active Stock 50K live-streaming toggle signal for frame driving.
    pub fn set_stock_live_signal(&self, sig: Option<Signal<bool>>) {
        *self.stock_live_enabled.borrow_mut() = sig;
    }

    /// Returns the currently mounted Stock 50K live-streaming toggle signal, if any.
    #[must_use]
    pub fn stock_live_signal(&self) -> Option<Signal<bool>> {
        *self.stock_live_enabled.borrow()
    }

    /// Returns `true` when the Stock 50K chart currently has `Live Tick` streaming active.
    #[must_use]
    pub fn is_stock_live_streaming(&self) -> bool {
        self.stock_live_enabled
            .borrow()
            .as_ref()
            .and_then(|s| read_alive(*s))
            .unwrap_or(false)
    }
}

fn read_alive<T: Clone + 'static>(sig: Signal<T>) -> Option<T> {
    sig.is_alive().then(|| sig.get_untracked())
}

fn sync_camera_readout_signal(h: &Viewport3dHostHandles, yaw: f32) {
    if !h.camera_readout.is_alive() {
        return;
    }
    let pitch = read_alive(h.orbit_pitch).unwrap_or(DEFAULT_ORBIT_PITCH_DEG);
    let dist = read_alive(h.orbit_dist).unwrap_or(DEFAULT_ORBIT_DIST);
    let scale = read_alive(h.model_scale).unwrap_or(DEFAULT_MODEL_SCALE);
    h.camera_readout.set(format!(
        "Yaw {yaw:.0}° · Pitch {pitch:.0}° · Zoom {dist:.2} · Scale {scale:.2}x (드래그 회전 / 휠 줌)"
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui::charts::{Chart3dDataset, Chart3dSpec, ChartTheme};
    use krui::{ReactiveSession, Scope};

    #[test]
    fn chart3d_controller_returns_none_after_owner_scope_disposal() {
        let sess = ReactiveSession::new();
        sess.enter(|| {
            let bridge = ShowcaseRuntimeBridge::new();
            let scope = Scope::new();
            scope.run(|| {
                let ctrl = Chart3dController::new(
                    Chart3dSpec::default(),
                    Chart3dDataset::default(),
                    ChartTheme::default(),
                );
                bridge.set_chart3d_controller(Some(ctrl));
            });
            assert!(bridge.chart3d_controller().is_some());
            scope.dispose();
            assert!(bridge.chart3d_controller().is_none());
        });
    }
}
