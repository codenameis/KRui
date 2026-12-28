//! Cross-thread UI loop wake callback and active-session dispatchers.

pub use crate::runtime::session_hub::WakeCallback;
use crate::runtime::session_hub::{
    active_session, has_entered_session, set_global_fallback_waker, wake_global_fallback_waker,
};

/// Registers (or clears) the [`WakeCallback`] for the currently active `ReactiveSession`.
pub fn set_wake_callback(waker: Option<WakeCallback>) {
    if has_entered_session() {
        active_session().set_wake_callback(waker);
    } else {
        active_session().set_wake_callback(waker.clone());
        set_global_fallback_waker(waker);
    }
}

/// Triggers the currently active session's [`WakeCallback`] from any thread when a background task finishes.
pub fn wake_ui_loop() {
    if has_entered_session() {
        active_session().wake();
    } else if !active_session().try_wake() {
        wake_global_fallback_waker();
    }
}
