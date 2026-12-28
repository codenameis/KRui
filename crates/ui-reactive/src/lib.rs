//! # `krui-ui-reactive`
//!
//! Reactive binding adapters connecting pure host-neutral contracts in `krui-ui-types`
//! with `krui-signals` (`control_flow`, `for_reconcile`, signal event targets,
//! `FrameClock` fast-path transform animations, and `UiWaker` session wiring).

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

pub mod control_flow;
mod fast_path_anim;
pub mod for_reconcile;
mod targets;
mod waker_bridge;

pub use fast_path_anim::{nudge_transform, shake_transform};
pub use targets::{
    ClickBinding, ClickTarget, InputTarget, LongPressTarget, PinchTarget, PointerTarget,
    SwipeTarget, WheelTarget,
};
pub use waker_bridge::{set_session_ui_waker, set_ui_waker};
