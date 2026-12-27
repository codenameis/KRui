//! `MultiTouchRecognizer` state machine implementation and contact geometry helpers.

use super::{
    ActiveContact, ActivePinch, GestureConfig, GesturePhase, LongPressEvent, Mods,
    MultiTouchRecognizer, PinchEvent, RecognizedGesture, SwipeDirection, SwipeEvent,
};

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
            const MAX_ACTIVE_CONTACTS: usize = 16;
            if self.contacts.len() >= MAX_ACTIVE_CONTACTS {
                return None;
            }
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
                id_a: self.contacts[0].id,
                id_b: self.contacts[1].id,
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
        if let Some(pinch_ids) = self.pinch.map(|p| (p.id_a, p.id_b)) {
            if pointer_id != pinch_ids.0 && pointer_id != pinch_ids.1 {
                return None;
            }
            let ca = self.contacts.iter().find(|c| c.id == pinch_ids.0).copied();
            let cb = self.contacts.iter().find(|c| c.id == pinch_ids.1).copied();
            if let (Some(a), Some(b)) = (ca, cb) {
                let (dist, center) = pair_dist_center(&a, &b);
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

        let pinch_stopped = self
            .pinch
            .is_some_and(|p| p.id_a == pointer_id || p.id_b == pointer_id)
            || self.contacts.len() < 2;
        if pinch_stopped {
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
        let pinch_stopped = self
            .pinch
            .is_some_and(|p| p.id_a == pointer_id || p.id_b == pointer_id)
            || self.contacts.len() < 2;
        if pinch_stopped {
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
