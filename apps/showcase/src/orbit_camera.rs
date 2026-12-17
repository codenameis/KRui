//! Pure 3D orbit pointer/wheel coordinate math and turntable angle integration,
//! separated from Track 1 `Viewport3dState` domain signals.

use krui::{
    batch, GesturePhase, PinchEvent, PinchHandler, PointerEvent, PointerHandler, Signal,
    WheelEvent, WheelHandler,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Initial camera yaw angle in degrees.
pub const DEFAULT_ORBIT_YAW_DEG: f32 = 35.0;
/// Initial camera pitch angle in degrees.
pub const DEFAULT_ORBIT_PITCH_DEG: f32 = 18.0;
/// Initial camera distance from mesh origin.
pub const DEFAULT_ORBIT_DIST: f32 = 3.0;
/// Initial uniform mesh scale factor.
pub const DEFAULT_MODEL_SCALE: f32 = 1.0;

const MIN_ORBIT_PITCH_DEG: f32 = -75.0;
const MAX_ORBIT_PITCH_DEG: f32 = 75.0;
const MIN_ORBIT_DIST: f32 = 1.8;
const MAX_ORBIT_DIST: f32 = 7.0;
const FULL_CIRCLE_DEG: f32 = 360.0;
const DRAG_YAW_SENSITIVITY: f32 = 0.65;
const DRAG_PITCH_SENSITIVITY: f32 = 0.55;
const WHEEL_ZOOM_SENSITIVITY: f32 = 0.004;
const AUTO_SPIN_DEG_PER_SEC: f32 = 28.0;

/// Advances turntable yaw by `dt_secs * AUTO_SPIN_DEG_PER_SEC` wrapped modulo `360.0` deg.
#[must_use]
pub fn advance_turntable_yaw(current_yaw_deg: f32, dt_secs: f32) -> f32 {
    if !current_yaw_deg.is_finite() || !dt_secs.is_finite() {
        return current_yaw_deg;
    }
    (current_yaw_deg + dt_secs * AUTO_SPIN_DEG_PER_SEC).rem_euclid(FULL_CIRCLE_DEG)
}

/// Builds pointer drag orbit and scroll wheel zoom event handlers wired to camera signals.
pub fn build_orbit_handlers(
    orbit_yaw: Signal<f32>,
    orbit_pitch: Signal<f32>,
    orbit_dist: Signal<f32>,
    dragging_flag: Signal<bool>,
) -> (PointerHandler, PointerHandler, PointerHandler, WheelHandler) {
    let last_pt: Rc<RefCell<Option<(f32, f32)>>> = Rc::new(RefCell::new(None));
    let pt_down = Rc::clone(&last_pt);
    let on_down = PointerHandler::new(move |ev: PointerEvent| {
        if !ev.local_x.is_finite() || !ev.local_y.is_finite() {
            return;
        }
        if ev.click_count >= 2 {
            *pt_down.borrow_mut() = None;
            batch(move || {
                orbit_yaw.set(DEFAULT_ORBIT_YAW_DEG);
                orbit_pitch.set(DEFAULT_ORBIT_PITCH_DEG);
                orbit_dist.set(DEFAULT_ORBIT_DIST);
                dragging_flag.set(false);
            });
            return;
        }
        *pt_down.borrow_mut() = Some((ev.local_x, ev.local_y));
        dragging_flag.set(true);
    });
    let pt_move = Rc::clone(&last_pt);
    let on_move = PointerHandler::new(move |ev: PointerEvent| {
        if !ev.local_x.is_finite() || !ev.local_y.is_finite() {
            return;
        }
        let mut guard = pt_move.borrow_mut();
        let Some((px, py)) = *guard else {
            return;
        };
        let (dx, dy) = (ev.local_x - px, ev.local_y - py);
        *guard = Some((ev.local_x, ev.local_y));
        batch(move || {
            orbit_yaw.update(|y| *y = (*y + dx * DRAG_YAW_SENSITIVITY).rem_euclid(FULL_CIRCLE_DEG));
            orbit_pitch.update(|p| {
                *p = (*p + dy * DRAG_PITCH_SENSITIVITY)
                    .clamp(MIN_ORBIT_PITCH_DEG, MAX_ORBIT_PITCH_DEG)
            });
        });
    });
    let on_up = PointerHandler::new(move |_| {
        *last_pt.borrow_mut() = None;
        dragging_flag.set(false);
    });
    let on_wheel = WheelHandler::new(move |ev: WheelEvent| {
        if !ev.delta_y.is_finite() {
            return false;
        }
        orbit_dist.update(|d| {
            *d = (*d - ev.delta_y * WHEEL_ZOOM_SENSITIVITY).clamp(MIN_ORBIT_DIST, MAX_ORBIT_DIST)
        });
        true
    });
    (on_down, on_move, on_up, on_wheel)
}

/// Builds a two-finger pinch/pan handler that zooms and orbits camera signals cleanly.
pub fn build_orbit_pinch_handler(
    orbit_yaw: Signal<f32>,
    orbit_pitch: Signal<f32>,
    orbit_dist: Signal<f32>,
    dragging_flag: Signal<bool>,
) -> PinchHandler {
    let last_center: Rc<Cell<Option<(f32, f32)>>> = Rc::new(Cell::new(None));
    PinchHandler::new(move |ev: PinchEvent| {
        match ev.phase {
            GesturePhase::Start => {
                last_center.set(Some((ev.center_x, ev.center_y)));
                dragging_flag.set(false);
            }
            GesturePhase::Update => {
                let prev = last_center.get();
                let next_c = if ev.center_x.is_finite() && ev.center_y.is_finite() {
                    last_center.set(Some((ev.center_x, ev.center_y)));
                    Some((ev.center_x, ev.center_y))
                } else {
                    None
                };
                batch(move || {
                    if ev.delta_scale.is_finite() && ev.delta_scale > 0.01 {
                        orbit_dist.update(|d| {
                            *d = (*d / ev.delta_scale).clamp(MIN_ORBIT_DIST, MAX_ORBIT_DIST)
                        });
                    }
                    if let (Some((px, py)), Some((cx, cy))) = (prev, next_c) {
                        let (dx, dy) = (cx - px, cy - py);
                        orbit_yaw.update(|y| {
                            *y = (*y + dx * 0.45).rem_euclid(FULL_CIRCLE_DEG);
                        });
                        orbit_pitch.update(|p| {
                            *p = (*p + dy * 0.40).clamp(MIN_ORBIT_PITCH_DEG, MAX_ORBIT_PITCH_DEG);
                        });
                    }
                });
            }
            GesturePhase::End | GesturePhase::Cancel => last_center.set(None),
        }
        true
    })
}
