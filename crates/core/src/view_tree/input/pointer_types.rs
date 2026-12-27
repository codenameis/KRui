//! Rich viewport event payload types and target traits (`PointerEvent`, `WheelEvent`,
//! `SwipeEvent`, `PinchEvent`, `LongPressEvent`, and matching `*Handler`/`*Target` adapters).

pub use krui_ui_types::events::{
    prevent_default_wheel, scope_prevent_default_wheel, LongPressHandler, LongPressTarget,
    PinchHandler, PinchTarget, PointerButton, PointerEvent, PointerHandler, PointerTarget,
    SwipeHandler, SwipeTarget, WheelEvent, WheelHandler, WheelTarget,
};
pub use krui_ui_types::gestures::{
    GestureConfig, GesturePhase, LongPressEvent, PinchEvent, SwipeDirection, SwipeEvent,
};
