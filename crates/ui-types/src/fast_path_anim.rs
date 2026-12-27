//! Compositor-only fast-path `FrameClock` transform helpers (`shake`, `nudge`).

use krui_signals::{FrameClock, Signal};
use krui_style::FastPathTransform;
use std::cell::Cell;
use std::rc::Rc;

const MIN_ANIM_DURATION_SECONDS: f32 = 0.01;
const SHAKE_VERTICAL_FREQ_RATIO: f32 = 1.3;
const SHAKE_VERTICAL_AMP_RATIO: f32 = 0.25;

/// Extension trait attaching compositor-only [`FastPathTransform`] animations to [`FrameClock`].
pub trait FrameClockTransformExt {
    /// Creates a fast-path horizontal/vertical `shake()` animation signal pre-wired to compositor-only
    /// [`FastPathTransform`] (`translate_x`, `translate_y`).
    fn shake(
        &mut self,
        amplitude_px: f32,
        frequency_hz: f32,
        duration_seconds: f32,
    ) -> (Signal<FastPathTransform>, Signal<bool>);

    /// Creates a fast-path directional `nudge()` impulse animation signal pre-wired to compositor-only
    /// [`FastPathTransform`].
    fn nudge(
        &mut self,
        offset_x: f32,
        offset_y: f32,
        duration_seconds: f32,
    ) -> (Signal<FastPathTransform>, Signal<bool>);
}

impl FrameClockTransformExt for FrameClock {
    fn shake(
        &mut self,
        amplitude_px: f32,
        frequency_hz: f32,
        duration_seconds: f32,
    ) -> (Signal<FastPathTransform>, Signal<bool>) {
        let amp = if amplitude_px.is_finite() {
            amplitude_px
        } else {
            0.0
        };
        let freq = if frequency_hz.is_finite() {
            frequency_hz
        } else {
            0.0
        };
        let dur = if duration_seconds.is_finite() {
            duration_seconds.max(MIN_ANIM_DURATION_SECONDS)
        } else {
            MIN_ANIM_DURATION_SECONDS
        };
        let transform_sig = Signal::new_frame_driven(FastPathTransform::IDENTITY);
        let trigger_sig = Signal::new(false);
        let remaining_cell = Rc::new(Cell::new(0.0_f32));

        let rem_for_check = remaining_cell.clone();
        self.register_active_check(move || {
            trigger_sig.get_untracked()
                || rem_for_check.get() > 0.0
                || transform_sig.get_untracked() != FastPathTransform::IDENTITY
        });

        self.on_frame(move |tick| {
            if !tick.dt_seconds.is_finite() || tick.dt_seconds < 0.0 {
                return;
            }
            let mut remaining = remaining_cell.get();
            if trigger_sig.get_untracked() {
                remaining = dur;
                trigger_sig.set(false);
            }

            if remaining > 0.0 {
                remaining = (remaining - tick.dt_seconds).max(0.0);
                remaining_cell.set(remaining);
                if remaining == 0.0 {
                    transform_sig.set_if_changed(FastPathTransform::IDENTITY);
                    return;
                }
                let progress = 1.0 - (remaining / dur);
                let decay = (1.0 - progress).powi(2);
                let cycles = (f64::from(progress) * f64::from(dur) * f64::from(freq)).fract();
                let phase = (cycles * std::f64::consts::TAU) as f32;
                let raw_dx = phase.sin() * amp * decay;
                let raw_dy = (phase * SHAKE_VERTICAL_FREQ_RATIO).cos()
                    * (amp * SHAKE_VERTICAL_AMP_RATIO)
                    * decay;
                let (dx, dy) = if raw_dx.is_finite() && raw_dy.is_finite() {
                    (raw_dx, raw_dy)
                } else {
                    (0.0, 0.0)
                };
                transform_sig.set(FastPathTransform {
                    translate_x: dx,
                    translate_y: dy,
                    ..FastPathTransform::IDENTITY
                });
            } else {
                remaining_cell.set(0.0);
                transform_sig.set_if_changed(FastPathTransform::IDENTITY);
            }
        });

        (transform_sig, trigger_sig)
    }

    fn nudge(
        &mut self,
        offset_x: f32,
        offset_y: f32,
        duration_seconds: f32,
    ) -> (Signal<FastPathTransform>, Signal<bool>) {
        let ox = if offset_x.is_finite() { offset_x } else { 0.0 };
        let oy = if offset_y.is_finite() { offset_y } else { 0.0 };
        let dur = if duration_seconds.is_finite() {
            duration_seconds.max(MIN_ANIM_DURATION_SECONDS)
        } else {
            MIN_ANIM_DURATION_SECONDS
        };
        let transform_sig = Signal::new_frame_driven(FastPathTransform::IDENTITY);
        let trigger_sig = Signal::new(false);
        let remaining_cell = Rc::new(Cell::new(0.0_f32));

        let rem_for_check = remaining_cell.clone();
        self.register_active_check(move || {
            trigger_sig.get_untracked()
                || rem_for_check.get() > 0.0
                || transform_sig.get_untracked() != FastPathTransform::IDENTITY
        });

        self.on_frame(move |tick| {
            if !tick.dt_seconds.is_finite() || tick.dt_seconds < 0.0 {
                return;
            }
            let mut remaining = remaining_cell.get();
            if trigger_sig.get_untracked() {
                remaining = dur;
                trigger_sig.set(false);
            }

            if remaining > 0.0 {
                remaining = (remaining - tick.dt_seconds).max(0.0);
                remaining_cell.set(remaining);
                if remaining == 0.0 {
                    transform_sig.set_if_changed(FastPathTransform::IDENTITY);
                    return;
                }
                let t = 1.0 - (remaining / dur);
                let envelope = (t * std::f32::consts::PI).sin();
                transform_sig.set(FastPathTransform {
                    translate_x: ox * envelope,
                    translate_y: oy * envelope,
                    ..FastPathTransform::IDENTITY
                });
            } else {
                remaining_cell.set(0.0);
                transform_sig.set_if_changed(FastPathTransform::IDENTITY);
            }
        });

        (transform_sig, trigger_sig)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shake_with_f32_max_frequency_stays_finite() {
        let mut clock = FrameClock::new();
        let (tx, trigger) = clock.shake(10.0, f32::MAX, 1.0);
        trigger.set(true);
        let _ = clock.tick(0.5);
        let cur = tx.get_untracked();
        assert!(cur.translate_x.is_finite() && cur.translate_y.is_finite());
    }
}
