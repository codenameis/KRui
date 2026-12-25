//! Pattern-neutral UI event payloads, handler wrappers, and form control kind enums
//! shared across `krui-core` and `krui-web`.

pub(crate) mod input_primitives;
mod targets;

use crate::gestures::{LongPressEvent, PinchEvent, SwipeEvent};
pub use input_primitives::{
    clear_prevent_default_key, clear_prevent_default_wheel, prevent_default_key,
    prevent_default_wheel, scope_prevent_default_key, scope_prevent_default_wheel,
    take_prevent_default_key, take_prevent_default_wheel, ButtonKind, InputKind, KeydownOutcome,
    Mods, PointerButton, PreventDefaultKeyGuard, PreventDefaultWheelGuard,
};
use std::rc::Rc;
pub use targets::{
    ClickBinding, ClickTarget, InputTarget, LongPressTarget, PinchTarget, PointerTarget,
    SwipeTarget, WheelTarget,
};

/// Detailed pointer payload passed to `PointerHandler` callbacks.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PointerEvent {
    /// Window/root logical X coordinate.
    pub x: f32,
    /// Window/root logical Y coordinate.
    pub y: f32,
    /// Node-local X coordinate relative to the target element's top-left corner (`0` at left edge).
    pub local_x: f32,
    /// Node-local Y coordinate relative to the target element's top-left corner (`0` at top edge).
    pub local_y: f32,
    /// Relative horizontal motion delta in logical pixels.
    pub delta_x: f32,
    /// Relative vertical motion delta in logical pixels.
    pub delta_y: f32,
    /// Button associated with press/release transitions.
    pub button: PointerButton,
    /// Bitmask of currently depressed mouse buttons (`PointerButton::mask`).
    pub buttons: u8,
    /// Multi-click count (`1` single, `2` double, `3` triple).
    pub click_count: u8,
    /// Active keyboard modifier keys.
    pub mods: Mods,
    /// `true` when delivered while OS pointer lock is active on a target viewport.
    pub pointer_locked: bool,
}

/// Detailed wheel payload passed to `WheelHandler` callbacks (`onwheel`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct WheelEvent {
    /// Window/root logical X coordinate.
    pub x: f32,
    /// Window/root logical Y coordinate.
    pub y: f32,
    /// Node-local X coordinate relative to the target element's top-left corner.
    pub local_x: f32,
    /// Node-local Y coordinate relative to the target element's top-left corner.
    pub local_y: f32,
    /// Horizontal scroll delta in logical pixels.
    pub delta_x: f32,
    /// Vertical scroll delta in logical pixels (positive = wheel up / scroll up).
    pub delta_y: f32,
    /// Active keyboard modifier keys.
    pub mods: Mods,
}

/// Event callback wrapper for `.krui` pointer attributes.
#[derive(Clone)]
pub struct PointerHandler(pub Rc<dyn Fn(PointerEvent)>);

impl PointerHandler {
    /// Wraps `f: impl Fn(PointerEvent) + 'static` into a cloneable `.krui` field handler.
    pub fn new(f: impl Fn(PointerEvent) + 'static) -> Self {
        Self(Rc::new(f))
    }

    /// Invokes the underlying handler with `ev`.
    pub fn call(&self, ev: PointerEvent) {
        (self.0)(ev);
    }
}

/// Event callback wrapper for `.krui` `onwheel` returning `bool` (`true` prevents default scroll).
#[derive(Clone)]
pub struct WheelHandler(pub Rc<dyn Fn(WheelEvent) -> bool>);

impl WheelHandler {
    /// Wraps `f: impl Fn(WheelEvent) -> R` (`()` or `bool` via [`KeydownOutcome`]).
    pub fn new<F, R>(f: F) -> Self
    where
        F: Fn(WheelEvent) -> R + 'static,
        R: KeydownOutcome + 'static,
    {
        Self(Rc::new(move |ev: WheelEvent| f(ev).into_prevent_default()))
    }

    /// Invokes the underlying handler and returns `true` when default ancestor scrolling should be suppressed.
    pub fn call(&self, ev: WheelEvent) -> bool {
        (self.0)(ev)
    }
}

/// Event callback wrapper for `.krui` `onswipe` returning `bool` (`true` stops propagation).
#[derive(Clone)]
pub struct SwipeHandler(pub Rc<dyn Fn(SwipeEvent) -> bool>);

impl SwipeHandler {
    /// Wraps `f: impl Fn(SwipeEvent) -> R` (`()` or `bool` via [`KeydownOutcome`]).
    pub fn new<F, R>(f: F) -> Self
    where
        F: Fn(SwipeEvent) -> R + 'static,
        R: KeydownOutcome + 'static,
    {
        Self(Rc::new(move |ev: SwipeEvent| f(ev).into_prevent_default()))
    }

    /// Invokes the underlying handler with `ev`.
    pub fn call(&self, ev: SwipeEvent) -> bool {
        (self.0)(ev)
    }
}

/// Event callback wrapper for `.krui` `onpinch` returning `bool` (`true` suppresses default zoom).
#[derive(Clone)]
pub struct PinchHandler(pub Rc<dyn Fn(PinchEvent) -> bool>);

impl PinchHandler {
    /// Wraps `f: impl Fn(PinchEvent) -> R` (`()` or `bool` via [`KeydownOutcome`]).
    pub fn new<F, R>(f: F) -> Self
    where
        F: Fn(PinchEvent) -> R + 'static,
        R: KeydownOutcome + 'static,
    {
        Self(Rc::new(move |ev: PinchEvent| f(ev).into_prevent_default()))
    }

    /// Invokes the underlying handler with `ev`.
    pub fn call(&self, ev: PinchEvent) -> bool {
        (self.0)(ev)
    }
}

/// Event callback wrapper for `.krui` `onlongpress` returning `bool` (`true` suppresses default hold action).
#[derive(Clone)]
pub struct LongPressHandler(pub Rc<dyn Fn(LongPressEvent) -> bool>);

impl LongPressHandler {
    /// Wraps `f: impl Fn(LongPressEvent) -> R` (`()` or `bool` via [`KeydownOutcome`]).
    pub fn new<F, R>(f: F) -> Self
    where
        F: Fn(LongPressEvent) -> R + 'static,
        R: KeydownOutcome + 'static,
    {
        Self(Rc::new(move |ev: LongPressEvent| {
            f(ev).into_prevent_default()
        }))
    }

    /// Invokes the underlying handler with `ev`.
    pub fn call(&self, ev: LongPressEvent) -> bool {
        (self.0)(ev)
    }
}
