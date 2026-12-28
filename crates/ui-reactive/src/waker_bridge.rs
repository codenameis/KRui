//! Bridges host-neutral [`krui_ui_types::UiWaker`] handles into `krui-signals` session wake callbacks.

use krui_signals::{ReactiveSession, WakeCallback, set_wake_callback};
use krui_ui_types::UiWaker;
use std::sync::Arc;

fn into_wake_callback(waker: Option<Arc<dyn UiWaker>>) -> Option<WakeCallback> {
    waker.map(|w| -> WakeCallback { Arc::new(move || w.wake()) })
}

/// Registers (or clears) the host [`UiWaker`] for the currently active [`ReactiveSession`].
pub fn set_ui_waker(waker: Option<Arc<dyn UiWaker>>) {
    set_wake_callback(into_wake_callback(waker));
}

/// Registers (or clears) the host [`UiWaker`] for an explicit [`ReactiveSession`].
pub fn set_session_ui_waker(session: &ReactiveSession, waker: Option<Arc<dyn UiWaker>>) {
    session.set_wake_callback(into_wake_callback(waker));
}
