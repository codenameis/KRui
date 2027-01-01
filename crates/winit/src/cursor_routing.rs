//! Pure stateless pointer & wheel coordinate math helpers for `winit` hosts.

use winit::event::MouseScrollDelta;

pub(crate) const WHEEL_LINE_STEP_PX: f32 = 40.0;

#[inline]
pub(crate) fn is_same_logical_pos(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4
}

#[inline]
pub(crate) fn button_capture_bit(code: u8) -> u8 {
    if code < 8 { 1_u8 << code } else { 0 }
}

#[inline]
pub(crate) fn wheel_delta_to_logical(
    delta: MouseScrollDelta,
    scale_factor: f64,
) -> Option<(f32, f32)> {
    if !scale_factor.is_finite() || scale_factor <= 0.0 {
        return None;
    }
    let (dx, dy) = match delta {
        MouseScrollDelta::LineDelta(x, y) => (x * WHEEL_LINE_STEP_PX, y * WHEEL_LINE_STEP_PX),
        MouseScrollDelta::PixelDelta(pos) => {
            let l = pos.to_logical::<f32>(scale_factor);
            (l.x, l.y)
        }
    };
    (dx.is_finite() && dy.is_finite()).then_some((dx, dy))
}

#[cfg(test)]
#[inline]
pub(crate) fn accumulate_wheel_delta(pending: Option<(f32, f32)>, next: (f32, f32)) -> (f32, f32) {
    match pending {
        Some((px, py)) => (px + next.0, py + next.1),
        None => next,
    }
}

#[inline]
pub(crate) fn should_skip_redundant_cursor_move(
    pointer_captured: bool,
    prev_pos: (f32, f32),
    cur_pos: (f32, f32),
) -> bool {
    !pointer_captured && is_same_logical_pos(prev_pos, cur_pos)
}

#[cfg(test)]
mod tests {
    use super::{
        WHEEL_LINE_STEP_PX, accumulate_wheel_delta, button_capture_bit, is_same_logical_pos,
        should_skip_redundant_cursor_move, wheel_delta_to_logical,
    };
    use crate::frame_pacing::WindowEventHooks;
    use crate::session::EngineSession;
    use krui_core::CoreApp;
    use krui_scene::RenderBackendPreference;
    use krui_signals::{ReactiveSession, Signal};
    use winit::event::MouseScrollDelta;

    struct CancelHook(bool, Signal<i32>);

    impl WindowEventHooks<CoreApp> for CancelHook {
        fn on_pointer_cancel(
            &mut self,
            _session: &mut EngineSession<CoreApp>,
        ) -> Option<Option<String>> {
            self.0 = true;
            self.1.set(42);
            Some(None)
        }
    }

    #[test]
    fn button_capture_bit_tracks_press_and_release_independently() {
        let mut mask = 0u8;
        mask |= button_capture_bit(0);
        mask |= button_capture_bit(2);
        assert_eq!(mask, 0b101);
        mask &= !button_capture_bit(0);
        assert_eq!(mask, 0b100);
        mask &= !button_capture_bit(2);
        assert_eq!(mask, 0);
        assert_eq!(button_capture_bit(9), 0);
    }

    #[test]
    fn hook_cancel_and_reactive_session_enter_update_session_signal() {
        let core = CoreApp::new_isolated();
        let rs = core.reactive_session().clone();
        let mut session =
            EngineSession::new(core, 320, 240, RenderBackendPreference::ForceTinySkia);
        let sig = rs.enter(|| Signal::new(1));
        let outer = ReactiveSession::new();
        let mut hook = CancelHook(false, sig);
        let res = outer.enter(|| rs.enter(|| hook.on_pointer_cancel(&mut session)));
        assert_eq!(res, Some(None));
        assert!(hook.0);
        assert_eq!(rs.enter(|| sig.get()), 42);
    }

    #[test]
    fn same_logical_pos_suppresses_zero_delta_moves() {
        assert!(is_same_logical_pos((100.0, 200.0), (100.0, 200.0)));
        assert!(!is_same_logical_pos((100.0, 200.0), (100.5, 200.0)));
    }

    #[test]
    fn wheel_line_step_and_coalescing_helpers_behave_expectedly() {
        assert!((WHEEL_LINE_STEP_PX - 40.0).abs() < f32::EPSILON);
        let d1 = wheel_delta_to_logical(MouseScrollDelta::LineDelta(0.0, -3.0), 1.0)
            .expect("valid wheel delta");
        assert_eq!(d1, (0.0, -120.0));
        assert_eq!(
            wheel_delta_to_logical(MouseScrollDelta::LineDelta(f32::NAN, 1.0), 1.0),
            None
        );
        assert_eq!(
            wheel_delta_to_logical(MouseScrollDelta::LineDelta(0.0, 1.0), 0.0),
            None
        );
        assert_eq!(
            wheel_delta_to_logical(MouseScrollDelta::LineDelta(0.0, f32::INFINITY), 1.0),
            None
        );
        let d2 = accumulate_wheel_delta(Some(d1), (0.0, -40.0));
        assert_eq!(d2, (0.0, -160.0));
        assert!(should_skip_redundant_cursor_move(
            false,
            (50.0, 60.0),
            (50.0, 60.0)
        ));
        assert!(!should_skip_redundant_cursor_move(
            true,
            (50.0, 60.0),
            (50.0, 60.0)
        ));
    }
}
