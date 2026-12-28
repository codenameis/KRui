//! Shared multi-touch, swipe, pinch, long-press, and double-tap gesture recognizer
//! (`#![forbid(unsafe_code)]`) shared across native `krui-core` and browser `krui-web`.

use crate::input_primitives::Mods;

/// Cardinal direction of a completed single-finger swipe gesture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SwipeDirection {
    Left,
    #[default]
    Right,
    Up,
    Down,
}

/// Lifecycle phase of a continuous multi-touch gesture (such as pinch-zoom).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GesturePhase {
    Start,
    #[default]
    Update,
    End,
    Cancel,
}

/// Event payload dispatched to `onswipe` handlers upon fling/swipe release.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SwipeEvent {
    pub x: f32,
    pub y: f32,
    pub local_x: f32,
    pub local_y: f32,
    pub direction: SwipeDirection,
    pub velocity_px_per_sec: f32,
    pub distance_px: f32,
    pub start_x: f32,
    pub start_y: f32,
    pub end_x: f32,
    pub end_y: f32,
    pub mods: Mods,
}

/// Event payload dispatched to `onpinch` handlers during two-finger pinch or Ctrl+wheel zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinchEvent {
    pub phase: GesturePhase,
    pub scale: f32,
    pub delta_scale: f32,
    pub center_x: f32,
    pub center_y: f32,
    pub local_center_x: f32,
    pub local_center_y: f32,
    pub delta_x: f32,
    pub delta_y: f32,
    pub mods: Mods,
}

impl Default for PinchEvent {
    fn default() -> Self {
        Self {
            phase: GesturePhase::Update,
            scale: 1.0,
            delta_scale: 1.0,
            center_x: 0.0,
            center_y: 0.0,
            local_center_x: 0.0,
            local_center_y: 0.0,
            delta_x: 0.0,
            delta_y: 0.0,
            mods: Mods::default(),
        }
    }
}

/// Event payload dispatched to `onlongpress` handlers after stationary touch hold.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LongPressEvent {
    pub x: f32,
    pub y: f32,
    pub local_x: f32,
    pub local_y: f32,
    pub duration_ms: u32,
    pub mods: Mods,
}

/// Configurable spatial and temporal thresholds for [`MultiTouchRecognizer`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GestureConfig {
    pub swipe_min_distance_px: f32,
    pub swipe_min_velocity_px_per_sec: f32,
    pub long_press_duration_ms: u64,
    pub long_press_max_move_px: f32,
    pub double_tap_window_ms: u64,
    pub double_tap_max_distance_px: f32,
}

impl Default for GestureConfig {
    fn default() -> Self {
        Self {
            swipe_min_distance_px: 40.0,
            swipe_min_velocity_px_per_sec: 200.0,
            long_press_duration_ms: 500,
            long_press_max_move_px: 10.0,
            double_tap_window_ms: 300,
            double_tap_max_distance_px: 24.0,
        }
    }
}

/// Normalized gesture classification emitted by [`MultiTouchRecognizer`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RecognizedGesture {
    Swipe(SwipeEvent),
    Pinch(PinchEvent),
    LongPress(LongPressEvent),
    DoubleTap { x: f32, y: f32 },
}

#[derive(Clone, Copy, Debug)]
struct ActiveContact {
    id: u64,
    start_x: f32,
    start_y: f32,
    x: f32,
    y: f32,
    start_ms: u64,
    moved_past_hold: bool,
    hold_fired: bool,
}

#[derive(Clone, Copy, Debug)]
struct ActivePinch {
    id_a: u64,
    id_b: u64,
    initial_dist: f32,
    last_scale: f32,
    last_center: (f32, f32),
}

/// Deterministic, allocation-light state machine recognizing swipe, pinch, long-press, and double-tap.
#[derive(Clone, Debug, Default)]
pub struct MultiTouchRecognizer {
    config: GestureConfig,
    contacts: Vec<ActiveContact>,
    pinch: Option<ActivePinch>,
    last_tap: Option<(u64, f32, f32)>,
    suppress_single_release: bool,
}

mod recognizer;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_all_four_swipe_directions() {
        let mut r = MultiTouchRecognizer::default();
        let cases = [
            ((100.0, 100.0), (20.0, 102.0), SwipeDirection::Left),
            ((100.0, 100.0), (190.0, 104.0), SwipeDirection::Right),
            ((100.0, 100.0), (102.0, 20.0), SwipeDirection::Up),
            ((100.0, 100.0), (104.0, 190.0), SwipeDirection::Down),
        ];
        for (idx, ((sx, sy), (ex, ey), expected_dir)) in cases.into_iter().enumerate() {
            let t0 = (idx as u64) * 500;
            assert!(r.pointer_down(1, sx, sy, t0, Mods::default()).is_none());
            assert!(
                r.pointer_move(1, ex, ey, t0 + 40, Mods::default())
                    .is_none()
            );
            let out = r.pointer_up(1, ex, ey, t0 + 80, Mods::default());
            let Some(RecognizedGesture::Swipe(sw)) = out else {
                panic!("expected Swipe for {expected_dir:?}, got {out:?}");
            };
            assert_eq!(sw.direction, expected_dir);
            assert!(sw.distance_px >= 40.0);
            assert!(sw.velocity_px_per_sec >= 200.0);
        }
    }

    #[test]
    fn recognizes_two_finger_pinch_zoom_pan_and_cleanup() {
        let mut r = MultiTouchRecognizer::default();
        assert!(
            r.pointer_down(1, 100.0, 100.0, 0, Mods::default())
                .is_none()
        );
        let start = r.pointer_down(2, 200.0, 100.0, 10, Mods::default());
        assert!(matches!(
            start,
            Some(RecognizedGesture::Pinch(PinchEvent {
                phase: GesturePhase::Start,
                scale,
                ..
            })) if (scale - 1.0).abs() < 1e-4
        ));
        let upd = r.pointer_move(2, 310.0, 110.0, 26, Mods::default());
        let Some(RecognizedGesture::Pinch(p)) = upd else {
            panic!("expected Pinch Update, got {upd:?}");
        };
        assert_eq!(p.phase, GesturePhase::Update);
        assert!(p.scale > 2.0);
        assert!(p.delta_x > 40.0);
        assert!(matches!(
            r.pointer_up(2, 310.0, 110.0, 40, Mods::default()),
            Some(RecognizedGesture::Pinch(PinchEvent {
                phase: GesturePhase::End,
                ..
            }))
        ));
        // Lifting the remaining finger after pinch must NOT emit a spurious single-finger swipe.
        assert!(r.pointer_up(1, 200.0, 200.0, 60, Mods::default()).is_none());
        assert_eq!(r.active_count(), 0);
    }

    #[test]
    fn recognizes_long_press_and_cancels_on_motion() {
        let mut r = MultiTouchRecognizer::default();
        r.pointer_down(1, 50.0, 50.0, 100, Mods::default());
        assert!(r.poll_long_press(599, Mods::default()).is_none());
        let lp = r.poll_long_press(600, Mods::default());
        assert!(matches!(
            lp,
            Some(RecognizedGesture::LongPress(LongPressEvent {
                duration_ms: 500,
                ..
            }))
        ));
        // Second poll and release must not double-fire or emit swipe.
        assert!(r.poll_long_press(800, Mods::default()).is_none());
        assert!(r.pointer_up(1, 50.0, 50.0, 810, Mods::default()).is_none());

        // Motion beyond 10px slop cancels long press.
        r.pointer_down(2, 50.0, 50.0, 1000, Mods::default());
        r.pointer_move(2, 65.0, 50.0, 1050, Mods::default());
        assert!(r.poll_long_press(1600, Mods::default()).is_none());
        let cancel = r.pointer_cancel(2, Mods::default());
        assert!(cancel.is_none());
        assert_eq!(r.active_count(), 0);
    }

    #[test]
    fn recognizes_double_tap_within_window() {
        let mut r = MultiTouchRecognizer::default();
        r.pointer_down(1, 120.0, 240.0, 0, Mods::default());
        assert!(r.pointer_up(1, 122.0, 241.0, 50, Mods::default()).is_none());
        r.pointer_down(1, 123.0, 242.0, 200, Mods::default());
        let second = r.pointer_up(1, 124.0, 240.0, 250, Mods::default());
        assert!(matches!(second, Some(RecognizedGesture::DoubleTap { .. })));

        // Outside 300ms window should reset rather than fire double-tap.
        r.pointer_down(1, 10.0, 10.0, 1000, Mods::default());
        assert!(r.pointer_up(1, 10.0, 10.0, 1040, Mods::default()).is_none());
        r.pointer_down(1, 10.0, 10.0, 1400, Mods::default());
        assert!(r.pointer_up(1, 10.0, 10.0, 1440, Mods::default()).is_none());
    }
}
