//! Pointer hover/capture, transform-aware hit testing, focus transitions, keyboard routing, scroll, and touch.

pub(crate) mod cursor_nav;
pub(crate) mod events;
pub(crate) mod focus_pointer;
pub(crate) mod hit_test;
pub(crate) mod hit_test_3d;
pub(crate) mod hit_test_geom;
pub(crate) mod hit_test_stacking;
pub(crate) mod interaction_state;
mod key_dispatch;
pub(crate) mod key_routing;
pub(crate) mod pointer_capture;
pub(crate) mod pointer_events;
pub(crate) mod scroll;
pub(crate) mod spatial_focus;
pub(crate) mod touch;
pub(crate) mod touch_calib;
