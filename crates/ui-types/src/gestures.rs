//! Shared multi-touch, swipe, pinch, long-press, and double-tap gesture recognizer
//! (`#![forbid(unsafe_code)]`) shared across native `krui-core` and browser `krui-web`.

use crate::events::input_primitives::Mods;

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

impl MultiTouchRecognizer {
    /// Creates a new gesture recognizer configured with `config`.
    #[must_use]
    pub fn new(config: GestureConfig) -> Self {
        Self {
            config,
            contacts: Vec::with_capacity(4),
            pinch: None,
            last_tap: None,
            suppress_single_release: false,
        }
    }

    /// Returns the active [`GestureConfig`].
    #[must_use]
    pub const fn config(&self) -> GestureConfig {
        self.config
    }

    /// Returns the number of currently tracked active contacts.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.contacts.len()
    }

    /// Returns `true` when a two-finger pinch gesture is currently active.
    #[must_use]
    pub const fn is_pinching(&self) -> bool {
        self.pinch.is_some()
    }

    /// Clears all tracked pointers, active pinch state, and pending double-tap memory.
    pub fn reset(&mut self) {
        self.contacts.clear();
        self.pinch = None;
        self.last_tap = None;
        self.suppress_single_release = false;
    }

    /// Registers pointer contact down; emits `Pinch(Start)` when a second finger lands.
    pub fn pointer_down(
        &mut self,
        pointer_id: u64,
        x: f32,
        y: f32,
        now_ms: u64,
        mods: Mods,
    ) -> Option<RecognizedGesture> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        if let Some(c) = self.contacts.iter_mut().find(|c| c.id == pointer_id) {
            c.start_x = x;
            c.start_y = y;
            c.x = x;
            c.y = y;
            c.start_ms = now_ms;
            c.moved_past_hold = false;
            c.hold_fired = false;
        } else {
            self.contacts.push(ActiveContact {
                id: pointer_id,
                start_x: x,
                start_y: y,
                x,
                y,
                start_ms: now_ms,
                moved_past_hold: false,
                hold_fired: false,
            });
        }
        if self.contacts.len() == 2 && self.pinch.is_none() {
            for c in &mut self.contacts {
                c.moved_past_hold = true;
            }
            self.suppress_single_release = true;
            self.last_tap = None;
            let (dist, center) = pair_dist_center(&self.contacts[0], &self.contacts[1]);
            let initial_dist = dist.max(1.0);
            self.pinch = Some(ActivePinch {
                initial_dist,
                last_scale: 1.0,
                last_center: center,
            });
            return Some(RecognizedGesture::Pinch(PinchEvent {
                phase: GesturePhase::Start,
                scale: 1.0,
                delta_scale: 1.0,
                center_x: center.0,
                center_y: center.1,
                local_center_x: center.0,
                local_center_y: center.1,
                delta_x: 0.0,
                delta_y: 0.0,
                mods,
            }));
        }
        if self.contacts.len() > 2 {
            self.suppress_single_release = true;
        }
        None
    }

    /// Updates pointer coordinates; emits `Pinch(Update)` when pinching and tracks hold slop.
    pub fn pointer_move(
        &mut self,
        pointer_id: u64,
        x: f32,
        y: f32,
        _now_ms: u64,
        mods: Mods,
    ) -> Option<RecognizedGesture> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let max_hold = self.config.long_press_max_move_px;
        let contact = self.contacts.iter_mut().find(|c| c.id == pointer_id)?;
        contact.x = x;
        contact.y = y;
        let d = (x - contact.start_x).hypot(y - contact.start_y);
        if d > max_hold {
            contact.moved_past_hold = true;
        }
        if self.contacts.len() >= 2 {
            let (dist, center) = pair_dist_center(&self.contacts[0], &self.contacts[1]);
            if let Some(ref mut pinch) = self.pinch {
                let scale = (dist / pinch.initial_dist).clamp(0.05, 20.0);
                let delta_scale = if pinch.last_scale > 0.0 {
                    scale / pinch.last_scale
                } else {
                    1.0
                };
                let delta_x = center.0 - pinch.last_center.0;
                let delta_y = center.1 - pinch.last_center.1;
                pinch.last_scale = scale;
                pinch.last_center = center;
                return Some(RecognizedGesture::Pinch(PinchEvent {
                    phase: GesturePhase::Update,
                    scale,
                    delta_scale,
                    center_x: center.0,
                    center_y: center.1,
                    local_center_x: center.0,
                    local_center_y: center.1,
                    delta_x,
                    delta_y,
                    mods,
                }));
            }
        }
        None
    }

    /// Checks whether a stationary single contact has crossed `long_press_duration_ms` at `now_ms`.
    pub fn poll_long_press(&mut self, now_ms: u64, mods: Mods) -> Option<RecognizedGesture> {
        if self.contacts.len() != 1 || self.pinch.is_some() {
            return None;
        }
        let c = &mut self.contacts[0];
        let elapsed = now_ms.saturating_sub(c.start_ms);
        if c.hold_fired || c.moved_past_hold || elapsed < self.config.long_press_duration_ms {
            return None;
        }
        c.hold_fired = true;
        self.suppress_single_release = true;
        self.last_tap = None;
        Some(RecognizedGesture::LongPress(LongPressEvent {
            x: c.x,
            y: c.y,
            local_x: c.x,
            local_y: c.y,
            duration_ms: elapsed.min(u64::from(u32::MAX)) as u32,
            mods,
        }))
    }

    /// Completes contact `pointer_id` lift; emits `Pinch(End)`, `Swipe`, or `DoubleTap` when triggered.
    pub fn pointer_up(
        &mut self,
        pointer_id: u64,
        x: f32,
        y: f32,
        now_ms: u64,
        mods: Mods,
    ) -> Option<RecognizedGesture> {
        let pos = self.contacts.iter().position(|c| c.id == pointer_id)?;
        let mut removed = self.contacts.swap_remove(pos);
        if x.is_finite() && y.is_finite() {
            removed.x = x;
            removed.y = y;
        }
        let finish_x = removed.x;
        let finish_y = removed.y;

        if self.contacts.len() < 2 {
            if let Some(pinch) = self.pinch.take() {
                if self.contacts.is_empty() {
                    self.suppress_single_release = false;
                }
                return Some(RecognizedGesture::Pinch(PinchEvent {
                    phase: GesturePhase::End,
                    scale: pinch.last_scale,
                    delta_scale: 1.0,
                    center_x: pinch.last_center.0,
                    center_y: pinch.last_center.1,
                    local_center_x: pinch.last_center.0,
                    local_center_y: pinch.last_center.1,
                    delta_x: 0.0,
                    delta_y: 0.0,
                    mods,
                }));
            }
        }

        let blocked = self.suppress_single_release || removed.hold_fired;
        if self.contacts.is_empty() {
            self.suppress_single_release = false;
        }
        if blocked {
            return None;
        }
        self.classify_single_release(&removed, finish_x, finish_y, now_ms, mods)
    }

    /// Cancels contact `pointer_id` (e.g. palm rejection or blur); emits `Pinch(Cancel)` if active.
    pub fn pointer_cancel(&mut self, pointer_id: u64, mods: Mods) -> Option<RecognizedGesture> {
        if let Some(pos) = self.contacts.iter().position(|c| c.id == pointer_id) {
            self.contacts.swap_remove(pos);
        }
        self.last_tap = None;
        if self.contacts.is_empty() {
            self.suppress_single_release = false;
        }
        if self.contacts.len() < 2 {
            if let Some(pinch) = self.pinch.take() {
                return Some(RecognizedGesture::Pinch(PinchEvent {
                    phase: GesturePhase::Cancel,
                    scale: pinch.last_scale,
                    delta_scale: 1.0,
                    center_x: pinch.last_center.0,
                    center_y: pinch.last_center.1,
                    local_center_x: pinch.last_center.0,
                    local_center_y: pinch.last_center.1,
                    delta_x: 0.0,
                    delta_y: 0.0,
                    mods,
                }));
            }
        }
        None
    }

    fn classify_single_release(
        &mut self,
        c: &ActiveContact,
        end_x: f32,
        end_y: f32,
        now_ms: u64,
        mods: Mods,
    ) -> Option<RecognizedGesture> {
        let dx = end_x - c.start_x;
        let dy = end_y - c.start_y;
        let distance_px = dx.hypot(dy);
        let elapsed_ms = now_ms.saturating_sub(c.start_ms);
        let velocity = if elapsed_ms > 0 {
            distance_px / (elapsed_ms as f32 / 1000.0)
        } else {
            0.0
        };
        if distance_px >= self.config.swipe_min_distance_px
            && velocity >= self.config.swipe_min_velocity_px_per_sec
        {
            self.last_tap = None;
            let direction = if dx.abs() >= dy.abs() {
                if dx >= 0.0 {
                    SwipeDirection::Right
                } else {
                    SwipeDirection::Left
                }
            } else if dy >= 0.0 {
                SwipeDirection::Down
            } else {
                SwipeDirection::Up
            };
            return Some(RecognizedGesture::Swipe(SwipeEvent {
                x: end_x,
                y: end_y,
                local_x: end_x,
                local_y: end_y,
                direction,
                velocity_px_per_sec: velocity,
                distance_px,
                start_x: c.start_x,
                start_y: c.start_y,
                end_x,
                end_y,
                mods,
            }));
        }

        if distance_px <= self.config.double_tap_max_distance_px {
            if let Some((prev_ms, prev_x, prev_y)) = self.last_tap {
                if now_ms.saturating_sub(prev_ms) <= self.config.double_tap_window_ms
                    && (end_x - prev_x).hypot(end_y - prev_y)
                        <= self.config.double_tap_max_distance_px
                {
                    self.last_tap = None;
                    return Some(RecognizedGesture::DoubleTap { x: end_x, y: end_y });
                }
            }
            self.last_tap = Some((now_ms, end_x, end_y));
        } else {
            self.last_tap = None;
        }
        None
    }
}

#[inline]
fn pair_dist_center(a: &ActiveContact, b: &ActiveContact) -> (f32, (f32, f32)) {
    let dist = (b.x - a.x).hypot(b.y - a.y);
    let cx = (a.x + b.x) * 0.5;
    let cy = (a.y + b.y) * 0.5;
    (dist, (cx, cy))
}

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
            assert!(r
                .pointer_move(1, ex, ey, t0 + 40, Mods::default())
                .is_none());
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
        assert!(r
            .pointer_down(1, 100.0, 100.0, 0, Mods::default())
            .is_none());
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
