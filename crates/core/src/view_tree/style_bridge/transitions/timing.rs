//! Shared W3C per-property slot timing + reversing shortening state.

use krui_style::TransitionCurve;

#[derive(Clone, Copy, Debug)]
pub(crate) struct SlotTiming {
    pub(crate) duration_ms: f32,
    pub(crate) delay_ms: i32,
    pub(crate) curve: TransitionCurve,
    pub(crate) shortening_factor: f32,
    pub(crate) elapsed_ms: f32,
}

impl SlotTiming {
    pub(crate) fn new(duration_ms: u16, delay_ms: i32, curve: TransitionCurve) -> Self {
        Self {
            duration_ms: duration_ms as f32,
            delay_ms,
            curve,
            shortening_factor: 1.0,
            elapsed_ms: 0.0,
        }
    }

    #[inline]
    pub(crate) fn effective_duration(self) -> f32 {
        (self.duration_ms * self.shortening_factor).max(0.0)
    }

    #[inline]
    pub(crate) fn effective_delay(self) -> f32 {
        if self.delay_ms < 0 {
            (self.delay_ms as f32) * self.shortening_factor
        } else {
            self.delay_ms as f32
        }
    }

    #[inline]
    pub(crate) fn is_in_delay(self) -> bool {
        self.delay_ms > 0 && self.elapsed_ms < self.delay_ms as f32
    }

    #[inline]
    pub(crate) fn remaining_delay_ms(self) -> f32 {
        (self.effective_delay() - self.elapsed_ms).max(0.0)
    }

    #[inline]
    pub(crate) fn is_finished(self) -> bool {
        self.elapsed_ms + 1e-3 >= (self.effective_delay() + self.effective_duration()).max(0.0)
    }

    pub(crate) fn raw_and_eased(self) -> (f32, f32) {
        let del = self.effective_delay();
        let dur = self.effective_duration();
        if self.elapsed_ms <= del {
            return (0.0, 0.0);
        }
        if dur <= 1e-3 {
            return (1.0, 1.0);
        }
        let raw = ((self.elapsed_ms - del) / dur).clamp(0.0, 1.0);
        let eased = if raw >= 1.0 {
            1.0
        } else {
            self.curve.sample(raw)
        };
        (raw, eased)
    }

    pub(crate) fn reversed(
        self,
        new_clause_dur_ms: u16,
        new_delay_ms: i32,
        new_curve: TransitionCurve,
    ) -> Self {
        let (_, v) = self.raw_and_eased();
        let next_f = (v * self.shortening_factor + (1.0 - self.shortening_factor)).clamp(0.0, 1.0);
        Self {
            duration_ms: new_clause_dur_ms as f32,
            delay_ms: new_delay_ms,
            curve: new_curve,
            shortening_factor: next_f,
            elapsed_ms: 0.0,
        }
    }
}
