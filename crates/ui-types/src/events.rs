//! Pattern-neutral UI event payloads, handler wrappers, and form control kind enums
//! shared across `krui-core`, `krui-web`, and `krui-patterns`.

pub(crate) mod input_primitives;

use crate::gestures::{LongPressEvent, PinchEvent, SwipeEvent};
pub use input_primitives::{
    clear_prevent_default_key, clear_prevent_default_wheel, prevent_default_key,
    prevent_default_wheel, scope_prevent_default_key, scope_prevent_default_wheel,
    take_prevent_default_key, take_prevent_default_wheel, ButtonKind, InputKind, KeydownOutcome,
    Mods, PointerButton, PreventDefaultKeyGuard, PreventDefaultWheelGuard,
};
use krui_signals::{Callback, Computed};
use std::rc::Rc;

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

impl ClickTarget for Callback<()> {
    fn into_click_fn(self) -> Rc<dyn Fn()> {
        Rc::new(move || self.emit(()))
    }
}

impl InputTarget for Callback<String> {
    fn into_input_fn(self) -> Rc<dyn Fn(String)> {
        Rc::new(move |val: String| self.emit(val))
    }
}

impl PointerTarget for Callback<PointerEvent> {
    fn into_pointer_fn(self) -> Rc<dyn Fn(PointerEvent)> {
        Rc::new(move |ev: PointerEvent| self.emit(ev))
    }
}

impl PointerTarget for Callback<()> {
    fn into_pointer_fn(self) -> Rc<dyn Fn(PointerEvent)> {
        Rc::new(move |_ev| self.emit(()))
    }
}

impl WheelTarget for Callback<WheelEvent> {
    fn into_wheel_fn(self) -> Rc<dyn Fn(WheelEvent) -> bool> {
        Rc::new(move |ev: WheelEvent| {
            self.emit(ev);
            false
        })
    }
}

impl WheelTarget for Callback<()> {
    fn into_wheel_fn(self) -> Rc<dyn Fn(WheelEvent) -> bool> {
        Rc::new(move |_ev| {
            self.emit(());
            false
        })
    }
}

impl SwipeTarget for Callback<SwipeEvent> {
    fn into_swipe_fn(self) -> Rc<dyn Fn(SwipeEvent) -> bool> {
        Rc::new(move |ev| {
            self.emit(ev);
            false
        })
    }
}

impl SwipeTarget for Callback<()> {
    fn into_swipe_fn(self) -> Rc<dyn Fn(SwipeEvent) -> bool> {
        Rc::new(move |_ev| {
            self.emit(());
            false
        })
    }
}

impl PinchTarget for Callback<PinchEvent> {
    fn into_pinch_fn(self) -> Rc<dyn Fn(PinchEvent) -> bool> {
        Rc::new(move |ev| {
            self.emit(ev);
            false
        })
    }
}

impl PinchTarget for Callback<()> {
    fn into_pinch_fn(self) -> Rc<dyn Fn(PinchEvent) -> bool> {
        Rc::new(move |_ev| {
            self.emit(());
            false
        })
    }
}

impl LongPressTarget for Callback<LongPressEvent> {
    fn into_long_press_fn(self) -> Rc<dyn Fn(LongPressEvent) -> bool> {
        Rc::new(move |ev| {
            self.emit(ev);
            false
        })
    }
}

impl LongPressTarget for Callback<()> {
    fn into_long_press_fn(self) -> Rc<dyn Fn(LongPressEvent) -> bool> {
        Rc::new(move |_ev| {
            self.emit(());
            false
        })
    }
}

/// Pattern-neutral click handler trait implemented by `Callback<()>`, plain closures, and `Rc<dyn Fn()>`.
pub trait ClickTarget {
    /// Converts `self` into an executable click callback (`Rc<dyn Fn()>`).
    fn into_click_fn(self) -> Rc<dyn Fn()>;

    /// Optional reactive `Computed<bool>` guard that controls the target node's `:disabled` state.
    fn can_execute_signal(&self) -> Option<Computed<bool>> {
        None
    }
}

impl ClickTarget for Rc<dyn Fn()> {
    fn into_click_fn(self) -> Rc<dyn Fn()> {
        self
    }
}

impl<F> ClickTarget for F
where
    F: Fn() + 'static,
{
    fn into_click_fn(self) -> Rc<dyn Fn()> {
        Rc::new(self)
    }
}

/// Unified click binding target accepting any [`ClickTarget`].
#[derive(Clone)]
pub struct ClickBinding {
    /// Executable click callback.
    pub action: Rc<dyn Fn()>,
    /// Optional reactive `can_execute` guard driving `:disabled`.
    pub can_execute: Option<Computed<bool>>,
}

impl<T: ClickTarget> From<T> for ClickBinding {
    fn from(target: T) -> Self {
        let can_execute = target.can_execute_signal();
        let action = target.into_click_fn();
        Self {
            action,
            can_execute,
        }
    }
}

/// Pattern-neutral text input handler trait (`oninput`, `onchange`, `onkeydown`).
pub trait InputTarget {
    /// Converts `self` into an executable string callback (`Rc<dyn Fn(String)>`).
    fn into_input_fn(self) -> Rc<dyn Fn(String)>;
}

impl InputTarget for Rc<dyn Fn(String)> {
    fn into_input_fn(self) -> Rc<dyn Fn(String)> {
        self
    }
}

impl<F, R> InputTarget for F
where
    F: Fn(String) -> R + 'static,
    R: KeydownOutcome + 'static,
{
    fn into_input_fn(self) -> Rc<dyn Fn(String)> {
        Rc::new(move |val: String| {
            if self(val).into_prevent_default() {
                prevent_default_key();
            }
        })
    }
}

/// Pattern-neutral target accepted by `set_on_pointer_*` and `set_on_context_menu`.
pub trait PointerTarget {
    /// Converts `self` into an `Rc<dyn Fn(PointerEvent)>`.
    fn into_pointer_fn(self) -> Rc<dyn Fn(PointerEvent)>;
}

impl PointerTarget for PointerHandler {
    fn into_pointer_fn(self) -> Rc<dyn Fn(PointerEvent)> {
        self.0
    }
}

impl PointerTarget for Rc<dyn Fn(PointerEvent)> {
    fn into_pointer_fn(self) -> Rc<dyn Fn(PointerEvent)> {
        self
    }
}

impl PointerTarget for Rc<dyn Fn()> {
    fn into_pointer_fn(self) -> Rc<dyn Fn(PointerEvent)> {
        Rc::new(move |_ev| (self)())
    }
}

impl<F> PointerTarget for F
where
    F: Fn() + 'static,
{
    fn into_pointer_fn(self) -> Rc<dyn Fn(PointerEvent)> {
        Rc::new(move |_ev| (self)())
    }
}

/// Pattern-neutral target accepted by `set_on_wheel`.
pub trait WheelTarget {
    /// Converts `self` into an `Rc<dyn Fn(WheelEvent) -> bool>`.
    fn into_wheel_fn(self) -> Rc<dyn Fn(WheelEvent) -> bool>;
}

impl WheelTarget for WheelHandler {
    fn into_wheel_fn(self) -> Rc<dyn Fn(WheelEvent) -> bool> {
        self.0
    }
}

impl WheelTarget for Rc<dyn Fn(WheelEvent) -> bool> {
    fn into_wheel_fn(self) -> Rc<dyn Fn(WheelEvent) -> bool> {
        self
    }
}

impl WheelTarget for Rc<dyn Fn()> {
    fn into_wheel_fn(self) -> Rc<dyn Fn(WheelEvent) -> bool> {
        Rc::new(move |_ev| {
            (self)();
            false
        })
    }
}

impl<F> WheelTarget for F
where
    F: Fn() + 'static,
{
    fn into_wheel_fn(self) -> Rc<dyn Fn(WheelEvent) -> bool> {
        Rc::new(move |_ev| {
            (self)();
            false
        })
    }
}

/// Pattern-neutral target accepted by `set_on_swipe`.
pub trait SwipeTarget {
    /// Converts `self` into an `Rc<dyn Fn(SwipeEvent) -> bool>`.
    fn into_swipe_fn(self) -> Rc<dyn Fn(SwipeEvent) -> bool>;
}

impl SwipeTarget for SwipeHandler {
    fn into_swipe_fn(self) -> Rc<dyn Fn(SwipeEvent) -> bool> {
        self.0
    }
}

impl SwipeTarget for Rc<dyn Fn(SwipeEvent) -> bool> {
    fn into_swipe_fn(self) -> Rc<dyn Fn(SwipeEvent) -> bool> {
        self
    }
}

impl SwipeTarget for Rc<dyn Fn()> {
    fn into_swipe_fn(self) -> Rc<dyn Fn(SwipeEvent) -> bool> {
        Rc::new(move |_ev| {
            (self)();
            false
        })
    }
}

impl<F> SwipeTarget for F
where
    F: Fn() + 'static,
{
    fn into_swipe_fn(self) -> Rc<dyn Fn(SwipeEvent) -> bool> {
        Rc::new(move |_ev| {
            (self)();
            false
        })
    }
}

/// Pattern-neutral target accepted by `set_on_pinch`.
pub trait PinchTarget {
    /// Converts `self` into an `Rc<dyn Fn(PinchEvent) -> bool>`.
    fn into_pinch_fn(self) -> Rc<dyn Fn(PinchEvent) -> bool>;
}

impl PinchTarget for PinchHandler {
    fn into_pinch_fn(self) -> Rc<dyn Fn(PinchEvent) -> bool> {
        self.0
    }
}

impl PinchTarget for Rc<dyn Fn(PinchEvent) -> bool> {
    fn into_pinch_fn(self) -> Rc<dyn Fn(PinchEvent) -> bool> {
        self
    }
}

impl PinchTarget for Rc<dyn Fn()> {
    fn into_pinch_fn(self) -> Rc<dyn Fn(PinchEvent) -> bool> {
        Rc::new(move |_ev| {
            (self)();
            false
        })
    }
}

impl<F> PinchTarget for F
where
    F: Fn() + 'static,
{
    fn into_pinch_fn(self) -> Rc<dyn Fn(PinchEvent) -> bool> {
        Rc::new(move |_ev| {
            (self)();
            false
        })
    }
}

/// Pattern-neutral target accepted by `set_on_long_press`.
pub trait LongPressTarget {
    /// Converts `self` into an `Rc<dyn Fn(LongPressEvent) -> bool>`.
    fn into_long_press_fn(self) -> Rc<dyn Fn(LongPressEvent) -> bool>;
}

impl LongPressTarget for LongPressHandler {
    fn into_long_press_fn(self) -> Rc<dyn Fn(LongPressEvent) -> bool> {
        self.0
    }
}

impl LongPressTarget for Rc<dyn Fn(LongPressEvent) -> bool> {
    fn into_long_press_fn(self) -> Rc<dyn Fn(LongPressEvent) -> bool> {
        self
    }
}

impl LongPressTarget for Rc<dyn Fn()> {
    fn into_long_press_fn(self) -> Rc<dyn Fn(LongPressEvent) -> bool> {
        Rc::new(move |_ev| {
            (self)();
            false
        })
    }
}

impl<F> LongPressTarget for F
where
    F: Fn() + 'static,
{
    fn into_long_press_fn(self) -> Rc<dyn Fn(LongPressEvent) -> bool> {
        Rc::new(move |_ev| {
            (self)();
            false
        })
    }
}
