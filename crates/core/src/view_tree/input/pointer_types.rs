//! Rich viewport event payload types and target traits (`PointerButton`, `PointerEvent`,
//! `WheelEvent`, `PointerHandler`, `WheelHandler`, `PointerTarget`, `WheelTarget`).

pub use krui_ui_types::events::{
    prevent_default_wheel, scope_prevent_default_wheel, PointerButton, PointerEvent,
    PointerHandler, PointerTarget, WheelEvent, WheelHandler, WheelTarget,
};
