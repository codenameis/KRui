//! `DynCommand`, `DynInputHandler`, and `CallError` value wrappers for dynamic preview bindings.

use crate::events::{LongPressTarget, PinchTarget, SwipeTarget};
use crate::gestures::{LongPressEvent, PinchEvent, SwipeEvent};
use crate::{ClickTarget, InputTarget, PointerEvent, PointerTarget, WheelEvent, WheelTarget};
use krui_signals::Computed;
use std::fmt;
use std::rc::Rc;

/// Executable click action (`Callback<()>` or closure) stored inside `Value::Command`.
#[derive(Clone)]
pub struct DynCommand {
    execute_fn: Rc<dyn Fn()>,
    can_execute: Option<Computed<bool>>,
}

impl DynCommand {
    /// Creates a new `DynCommand` with an optional reactive `can_execute` guard.
    pub fn new(execute_fn: Rc<dyn Fn()>, can_execute: Option<Computed<bool>>) -> Self {
        Self {
            execute_fn,
            can_execute,
        }
    }

    /// Executes the command callback.
    pub fn execute(&self) {
        (self.execute_fn)();
    }

    /// Returns the executable click closure.
    pub fn as_rc_fn(&self) -> Rc<dyn Fn()> {
        self.execute_fn.clone()
    }

    /// Returns the optional reactive `can_execute` guard.
    pub fn can_execute(&self) -> Option<Computed<bool>> {
        self.can_execute
    }
}

impl fmt::Debug for DynCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DynCommand")
            .field("has_can_execute", &self.can_execute.is_some())
            .finish()
    }
}

/// Executable `<input>` string handler stored inside `Value::InputHandler`.
#[derive(Clone)]
pub struct DynInputHandler(pub Rc<dyn Fn(String)>);

impl fmt::Debug for DynInputHandler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DynInputHandler(..)")
    }
}

impl ClickTarget for DynCommand {
    fn into_click_fn(self) -> Rc<dyn Fn()> {
        self.as_rc_fn()
    }

    fn can_execute_signal(&self) -> Option<Computed<bool>> {
        self.can_execute()
    }
}

impl InputTarget for DynInputHandler {
    fn into_input_fn(self) -> Rc<dyn Fn(String)> {
        self.0
    }
}

impl PointerTarget for DynCommand {
    fn into_pointer_fn(self) -> Rc<dyn Fn(PointerEvent)> {
        let cb = self.as_rc_fn();
        Rc::new(move |_ev| cb())
    }
}

macro_rules! impl_bool_event_target_for_dyn_command {
    ($($trait:ident :: $method:ident ($event:ty)),+ $(,)?) => {
        $(
            impl $trait for DynCommand {
                fn $method(self) -> Rc<dyn Fn($event) -> bool> {
                    let cb = self.as_rc_fn();
                    Rc::new(move |_ev| {
                        cb();
                        false
                    })
                }
            }
        )+
    };
}

impl_bool_event_target_for_dyn_command!(
    WheelTarget::into_wheel_fn(WheelEvent),
    SwipeTarget::into_swipe_fn(SwipeEvent),
    PinchTarget::into_pinch_fn(PinchEvent),
    LongPressTarget::into_long_press_fn(LongPressEvent),
);

/// Error returned when invoking a method or command on a `Registry`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// The requested method or receiver path does not exist on the registry.
    UnknownMethod(String),
    /// The number of arguments passed did not match the method signature.
    ArityMismatch {
        method: String,
        expected: usize,
        actual: usize,
    },
    /// An argument could not be converted to the expected parameter type.
    TypeMismatch {
        method: String,
        arg_index: usize,
        expected: &'static str,
        actual: String,
    },
    /// Reading or writing a signal failed.
    ReadOnlySignal(String),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownMethod(m) => write!(f, "Unknown method `{m}` in Registry"),
            Self::ArityMismatch {
                method,
                expected,
                actual,
            } => write!(
                f,
                "Method `{method}` expected {expected} argument(s), got {actual}"
            ),
            Self::TypeMismatch {
                method,
                arg_index,
                expected,
                actual,
            } => write!(
                f,
                "Method `{method}` argument #{arg_index} expected `{expected}`, got `{actual}`"
            ),
            Self::ReadOnlySignal(p) => write!(f, "Signal `{p}` is read-only"),
        }
    }
}

impl std::error::Error for CallError {}
