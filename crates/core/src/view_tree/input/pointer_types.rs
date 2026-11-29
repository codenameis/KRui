//! Rich viewport event payload types and target traits (`PointerButton`, `PointerEvent`,
//! `WheelEvent`, `PointerHandler`, `WheelHandler`, `PointerTarget`, `WheelTarget`).

pub use krui_ui_types::events::{
    clear_prevent_default_wheel, prevent_default_wheel, take_prevent_default_wheel, PointerButton,
    PointerEvent, PointerHandler, PointerTarget, WheelEvent, WheelHandler, WheelTarget,
};
