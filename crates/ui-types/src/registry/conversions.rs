//! Type conversion and duck-typed field extension traits for [`super::Registry`].

mod codecs;
pub use codecs::{IntoRegistryValue, TryFromRegistryValue};

use super::{
    infer_value_kind, ActionMeta, CallError, DynCommand, DynInputHandler, DynSignal, FieldMeta,
    FieldRole, FieldValueKind, Value,
};
use crate::{
    CanvasDraw, LongPressEvent, LongPressHandler, PinchEvent, PinchHandler, PointerEvent,
    PointerHandler, SwipeEvent, SwipeHandler, WheelEvent, WheelHandler,
};
use krui_signals::{Callback, Computed, FastPathTransform, Signal};
use std::fmt;
use std::rc::Rc;

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(b) => write!(f, "Value::Bool({b})"),
            Self::Int(n) => write!(f, "Value::Int({n})"),
            Self::Float(v) => write!(f, "Value::Float({v})"),
            Self::Str(s) => write!(f, "Value::Str({s:?})"),
            Self::List(items) => write!(f, "Value::List(len={})", items.len()),
            Self::Record(_) => f.write_str("Value::Record(..)"),
            Self::Command(c) => write!(f, "Value::Command({c:?})"),
            Self::InputHandler(_) => f.write_str("Value::InputHandler(..)"),
            Self::CanvasDraw(_) => f.write_str("Value::CanvasDraw(..)"),
            Self::PointerHandler(_) => f.write_str("Value::PointerHandler(..)"),
            Self::WheelHandler(_) => f.write_str("Value::WheelHandler(..)"),
            Self::SwipeHandler(_) => f.write_str("Value::SwipeHandler(..)"),
            Self::PinchHandler(_) => f.write_str("Value::PinchHandler(..)"),
            Self::LongPressHandler(_) => f.write_str("Value::LongPressHandler(..)"),
            Self::FastTransform(_) => f.write_str("Value::FastTransform(..)"),
            Self::Unit => f.write_str("Value::Unit"),
        }
    }
}

fn approx_f64_eq(a: f64, b: f64) -> bool {
    a == b || (a.is_finite() && b.is_finite() && (a - b).abs() <= f64::EPSILON)
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => approx_f64_eq(*a, *b),
            (Self::Int(a), Self::Float(b)) => approx_f64_eq(*a as f64, *b),
            (Self::Float(a), Self::Int(b)) => approx_f64_eq(*a, *b as f64),
            (Self::Str(a), Self::Str(b)) => a == b,
            (Self::List(a), Self::List(b)) => a == b,
            (Self::Unit, Self::Unit) => true,
            _ => false,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(b) => write!(f, "{b}"),
            Self::Int(n) => write!(f, "{n}"),
            Self::Float(v) => write!(f, "{v}"),
            Self::Str(s) => f.write_str(s),
            Self::List(items) => write!(f, "[{} items]", items.len()),
            Self::Record(_) => f.write_str("[Object]"),
            Self::Command(_) => f.write_str("[Command]"),
            Self::InputHandler(_) => f.write_str("[InputHandler]"),
            Self::CanvasDraw(_) => f.write_str("[CanvasDraw]"),
            Self::PointerHandler(_) => f.write_str("[PointerHandler]"),
            Self::WheelHandler(_) => f.write_str("[WheelHandler]"),
            Self::SwipeHandler(_) => f.write_str("[SwipeHandler]"),
            Self::PinchHandler(_) => f.write_str("[PinchHandler]"),
            Self::LongPressHandler(_) => f.write_str("[LongPressHandler]"),
            Self::FastTransform(_) => f.write_str("[FastTransform]"),
            Self::Unit => Ok(()),
        }
    }
}

impl Value {
    /// Evaluates truthiness for `<if test={...}>`, `disabled={...}`, and logical operators.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Converts numeric values (`Int` or `Float`) to `f64`.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(n) => Some(*n as f64),
            Self::Float(v) => Some(*v),
            _ => None,
        }
    }

    /// Converts integer values to `i64`.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            Self::Float(v) => Some(*v as i64),
            _ => None,
        }
    }

    /// Returns the string slice if this is `Value::Str`.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

/// Duck-typed extension trait used by `#[state_holder]` and `#[component]` under `preview`
/// to convert arbitrary struct fields (`Signal<T>`, `Computed<T>`, `Callback<T>`, nested `Registry`,
/// or plain values) into [`Value`], [`DynSignal`], and [`FieldMeta`].
pub trait RegistryFieldExt {
    /// Reads the field as a [`Value`] if supported.
    fn registry_field_get(&self) -> Option<Value>;

    /// Obtains a [`DynSignal`] handle for the field if it is a `Signal` or `Computed`.
    fn registry_field_signal(&self) -> Option<DynSignal> {
        None
    }

    /// Describes this field's role, value kind, and mutability for preview inspector tooling.
    fn registry_field_meta(&self, name: &str, is_prop: bool) -> FieldMeta {
        let val = self.registry_field_get();
        let sig = self.registry_field_signal();
        let role = if is_prop {
            FieldRole::Prop
        } else if matches!(val, Some(Value::Record(_))) {
            FieldRole::Nested
        } else if sig.is_some() {
            FieldRole::Signal
        } else {
            FieldRole::Plain
        };
        let value_kind = val
            .as_ref()
            .map_or(FieldValueKind::Unknown, infer_value_kind);
        FieldMeta {
            name: name.to_string(),
            role,
            value_kind,
            writable: sig.is_some_and(|s| s.is_writable()),
        }
    }
}

/// Fallback method-dispatch trait so `#[state_holder]` / `#[component]` on a `struct` works
/// whether or not an accompanying annotated `impl` block exists.
pub trait RegistryMethodDispatchFallback {
    /// Fallback method dispatch returning `None`.
    fn __krui_dispatch_method(
        &self,
        _name: &str,
        _args: &[Value],
    ) -> Option<Result<Value, CallError>> {
        None
    }

    /// Fallback side-effect-free method validation returning `None`.
    fn __krui_validate_method(
        &self,
        _name: &str,
        _args: &[Value],
    ) -> Option<Result<Value, CallError>> {
        None
    }

    /// Fallback inspector action list returning an empty list.
    fn __krui_list_actions(&self) -> Vec<ActionMeta> {
        Vec::new()
    }
}

impl<T> RegistryMethodDispatchFallback for T {}

/// Autoref-specialized probe wrapper used by macros to extract registry handles and field metadata
/// while gracefully ignoring uninspectable local helper fields or closures.
pub struct ScopeFieldProbe<'a, T>(pub &'a T);

impl<'a, T: RegistryFieldExt> ScopeFieldProbe<'a, T> {
    /// Extracts `(Option<DynSignal>, Option<Value>)` when `T: RegistryFieldExt`.
    pub fn probe_field(&self) -> (Option<DynSignal>, Option<Value>) {
        (self.0.registry_field_signal(), self.0.registry_field_get())
    }

    /// Extracts preview inspector metadata when `T: RegistryFieldExt`.
    pub fn probe_field_meta(&self, name: &str, is_prop: bool) -> FieldMeta {
        self.0.registry_field_meta(name, is_prop)
    }
}

/// Fallback trait for [`ScopeFieldProbe`] when `T` does not implement [`RegistryFieldExt`].
pub trait RegistryFieldFallback {
    /// Fallback returning `(None, None)`.
    fn probe_field(&self) -> (Option<DynSignal>, Option<Value>) {
        (None, None)
    }

    /// Fallback returning an opaque plain/prop [`FieldMeta`].
    fn probe_field_meta(&self, name: &str, is_prop: bool) -> FieldMeta {
        FieldMeta {
            name: name.to_string(),
            role: if is_prop {
                FieldRole::Prop
            } else {
                FieldRole::Plain
            },
            value_kind: FieldValueKind::Unknown,
            writable: false,
        }
    }
}

impl<'a, T> RegistryFieldFallback for ScopeFieldProbe<'a, T> {}

impl<T> RegistryFieldExt for Signal<T>
where
    T: Clone + IntoRegistryValue + TryFromRegistryValue + 'static,
{
    fn registry_field_get(&self) -> Option<Value> {
        Some(
            self.try_get()
                .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
        )
    }

    fn registry_field_signal(&self) -> Option<DynSignal> {
        Some(DynSignal::from_signal(*self))
    }

    fn registry_field_meta(&self, name: &str, is_prop: bool) -> FieldMeta {
        let val = krui_signals::untracked(|| {
            self.try_get()
                .map_or(Value::Unit, IntoRegistryValue::into_registry_value)
        });
        FieldMeta {
            name: name.to_string(),
            role: if is_prop {
                FieldRole::Prop
            } else {
                FieldRole::Signal
            },
            value_kind: infer_value_kind(&val),
            writable: true,
        }
    }
}

impl<T> RegistryFieldExt for Computed<T>
where
    T: Clone + IntoRegistryValue + 'static,
{
    fn registry_field_get(&self) -> Option<Value> {
        Some(
            self.as_signal()
                .try_get()
                .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
        )
    }

    fn registry_field_signal(&self) -> Option<DynSignal> {
        Some(DynSignal::from_computed(*self))
    }

    fn registry_field_meta(&self, name: &str, is_prop: bool) -> FieldMeta {
        let val = krui_signals::untracked(|| {
            self.as_signal()
                .try_get()
                .map_or(Value::Unit, IntoRegistryValue::into_registry_value)
        });
        FieldMeta {
            name: name.to_string(),
            role: if is_prop {
                FieldRole::Prop
            } else {
                FieldRole::Computed
            },
            value_kind: infer_value_kind(&val),
            writable: false,
        }
    }
}

impl RegistryFieldExt for Callback<()> {
    fn registry_field_get(&self) -> Option<Value> {
        let cb = *self;
        Some(Value::Command(DynCommand::new(
            Rc::new(move || cb.emit(())),
            None,
        )))
    }

    fn registry_field_meta(&self, name: &str, is_prop: bool) -> FieldMeta {
        FieldMeta {
            name: name.to_string(),
            role: if is_prop {
                FieldRole::Prop
            } else {
                FieldRole::Callback
            },
            value_kind: FieldValueKind::Callback,
            writable: false,
        }
    }
}

impl RegistryFieldExt for Callback<String> {
    fn registry_field_get(&self) -> Option<Value> {
        let cb = *self;
        Some(Value::InputHandler(DynInputHandler(Rc::new(
            move |s: String| cb.emit(s),
        ))))
    }

    fn registry_field_meta(&self, name: &str, is_prop: bool) -> FieldMeta {
        FieldMeta {
            name: name.to_string(),
            role: if is_prop {
                FieldRole::Prop
            } else {
                FieldRole::Callback
            },
            value_kind: FieldValueKind::Callback,
            writable: false,
        }
    }
}

impl RegistryFieldExt for Callback<PointerEvent> {
    fn registry_field_get(&self) -> Option<Value> {
        let cb = *self;
        Some(Value::PointerHandler(PointerHandler::new(move |ev| {
            cb.emit(ev)
        })))
    }

    fn registry_field_meta(&self, name: &str, is_prop: bool) -> FieldMeta {
        FieldMeta {
            name: name.to_string(),
            role: if is_prop {
                FieldRole::Prop
            } else {
                FieldRole::Callback
            },
            value_kind: FieldValueKind::Callback,
            writable: false,
        }
    }
}

impl RegistryFieldExt for Callback<WheelEvent> {
    fn registry_field_get(&self) -> Option<Value> {
        let cb = *self;
        Some(Value::WheelHandler(WheelHandler(Rc::new(move |ev| {
            cb.emit(ev);
            false
        }))))
    }

    fn registry_field_meta(&self, name: &str, is_prop: bool) -> FieldMeta {
        FieldMeta {
            name: name.to_string(),
            role: if is_prop {
                FieldRole::Prop
            } else {
                FieldRole::Callback
            },
            value_kind: FieldValueKind::Callback,
            writable: false,
        }
    }
}

impl RegistryFieldExt for CanvasDraw {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::CanvasDraw(self.clone()))
    }
}

impl RegistryFieldExt for PointerHandler {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::PointerHandler(self.clone()))
    }
}

impl RegistryFieldExt for WheelHandler {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::WheelHandler(self.clone()))
    }
}

impl RegistryFieldExt for Callback<SwipeEvent> {
    fn registry_field_get(&self) -> Option<Value> {
        let cb = *self;
        Some(Value::SwipeHandler(SwipeHandler(Rc::new(move |ev| {
            cb.emit(ev);
            false
        }))))
    }
}

impl RegistryFieldExt for Callback<PinchEvent> {
    fn registry_field_get(&self) -> Option<Value> {
        let cb = *self;
        Some(Value::PinchHandler(PinchHandler(Rc::new(move |ev| {
            cb.emit(ev);
            false
        }))))
    }
}

impl RegistryFieldExt for Callback<LongPressEvent> {
    fn registry_field_get(&self) -> Option<Value> {
        let cb = *self;
        Some(Value::LongPressHandler(LongPressHandler(Rc::new(
            move |ev| {
                cb.emit(ev);
                false
            },
        ))))
    }
}

impl RegistryFieldExt for SwipeHandler {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::SwipeHandler(self.clone()))
    }
}

impl RegistryFieldExt for PinchHandler {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::PinchHandler(self.clone()))
    }
}

impl RegistryFieldExt for LongPressHandler {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::LongPressHandler(self.clone()))
    }
}

impl RegistryFieldExt for FastPathTransform {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::FastTransform(*self))
    }

    fn registry_field_signal(&self) -> Option<DynSignal> {
        Some(DynSignal::from_fast_transform(*self))
    }
}

impl RegistryFieldExt for bool {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::Bool(*self))
    }
}
impl RegistryFieldExt for i32 {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::Int(*self as i64))
    }
}
impl RegistryFieldExt for i64 {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::Int(*self))
    }
}
impl RegistryFieldExt for u32 {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::Int(*self as i64))
    }
}
impl RegistryFieldExt for usize {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::Int(i64::try_from(*self).unwrap_or(i64::MAX)))
    }
}
impl RegistryFieldExt for f32 {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::Float(*self as f64))
    }
}
impl RegistryFieldExt for f64 {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::Float(*self))
    }
}
impl RegistryFieldExt for String {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::Str(self.clone()))
    }
}
impl<T: Clone + IntoRegistryValue + 'static> RegistryFieldExt for Vec<T> {
    fn registry_field_get(&self) -> Option<Value> {
        Some(self.clone().into_registry_value())
    }
}

impl<T, const N: usize> RegistryFieldExt for [T; N] {
    fn registry_field_get(&self) -> Option<Value> {
        None
    }
}
