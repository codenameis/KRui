//! Pattern-neutral event target traits and `Callback` / closure / `Rc<dyn Fn>` implementations.

use krui_signals::{Callback, Computed};
use krui_ui_types::{
    KeydownOutcome, LongPressEvent, LongPressHandler, PinchEvent, PinchHandler, PointerEvent,
    PointerHandler, SwipeEvent, SwipeHandler, WheelEvent, WheelHandler, prevent_default_key,
};
use std::rc::Rc;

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
