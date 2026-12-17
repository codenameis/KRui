//! Primitive and collection conversion traits (`IntoRegistryValue`, `TryFromRegistryValue`).

use super::super::Value;
use crate::CanvasDraw;
use krui_signals::{FastPathTransform, Signal};

/// Helper trait for converting Rust field values into [`Value`].
pub trait IntoRegistryValue: Sized {
    /// Converts `self` into a dynamically-typed [`Value`].
    fn into_registry_value(self) -> Value;

    /// Returns `Some(sig)` if `Self` is `f32`.
    fn try_as_f32_signal(_sig: Signal<Self>) -> Option<Signal<f32>> {
        None
    }
}

/// Helper trait for converting a [`Value`] back into a concrete Rust parameter or signal type.
pub trait TryFromRegistryValue: Sized {
    /// Attempts to extract `Self` from `value`.
    fn try_from_registry_value(value: &Value) -> Option<Self>;
}

impl IntoRegistryValue for bool {
    fn into_registry_value(self) -> Value {
        Value::Bool(self)
    }
}
impl TryFromRegistryValue for bool {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        value
            .as_bool()
            .or_else(|| value.as_str()?.trim().parse::<bool>().ok())
    }
}

impl IntoRegistryValue for i32 {
    fn into_registry_value(self) -> Value {
        Value::Int(self as i64)
    }
}
impl TryFromRegistryValue for i32 {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        value
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .or_else(|| value.as_str()?.trim().parse::<i32>().ok())
    }
}

impl IntoRegistryValue for i64 {
    fn into_registry_value(self) -> Value {
        Value::Int(self)
    }
}
impl TryFromRegistryValue for i64 {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        value
            .as_i64()
            .or_else(|| value.as_str()?.trim().parse::<i64>().ok())
    }
}

impl IntoRegistryValue for u32 {
    fn into_registry_value(self) -> Value {
        Value::Int(self as i64)
    }
}
impl TryFromRegistryValue for u32 {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        value
            .as_i64()
            .and_then(|v| u32::try_from(v).ok())
            .or_else(|| value.as_str()?.trim().parse::<u32>().ok())
    }
}

impl IntoRegistryValue for usize {
    fn into_registry_value(self) -> Value {
        Value::Int(i64::try_from(self).unwrap_or(i64::MAX))
    }
}
impl TryFromRegistryValue for usize {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        value
            .as_i64()
            .and_then(|v| usize::try_from(v).ok())
            .or_else(|| value.as_str()?.trim().parse::<usize>().ok())
    }
}

impl IntoRegistryValue for f32 {
    fn into_registry_value(self) -> Value {
        Value::Float(self as f64)
    }
    fn try_as_f32_signal(sig: Signal<Self>) -> Option<Signal<f32>> {
        Some(sig)
    }
}
impl TryFromRegistryValue for f32 {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        value
            .as_f64()
            .map(|v| v as f32)
            .or_else(|| value.as_str()?.trim().parse::<f32>().ok())
    }
}

impl IntoRegistryValue for f64 {
    fn into_registry_value(self) -> Value {
        Value::Float(self)
    }
}
impl TryFromRegistryValue for f64 {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        value
            .as_f64()
            .or_else(|| value.as_str()?.trim().parse::<f64>().ok())
    }
}

impl IntoRegistryValue for String {
    fn into_registry_value(self) -> Value {
        Value::Str(self)
    }
}
impl TryFromRegistryValue for String {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        match value {
            Value::Str(s) => Some(s.clone()),
            other => Some(other.to_string()),
        }
    }
}

impl IntoRegistryValue for &'static str {
    fn into_registry_value(self) -> Value {
        Value::Str(self.to_string())
    }
}

impl IntoRegistryValue for () {
    fn into_registry_value(self) -> Value {
        Value::Unit
    }
}

impl IntoRegistryValue for Value {
    fn into_registry_value(self) -> Value {
        self
    }
}
impl TryFromRegistryValue for Value {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        Some(value.clone())
    }
}

impl IntoRegistryValue for CanvasDraw {
    fn into_registry_value(self) -> Value {
        Value::CanvasDraw(self)
    }
}

impl IntoRegistryValue for FastPathTransform {
    fn into_registry_value(self) -> Value {
        Value::FastTransform(self)
    }
}

impl TryFromRegistryValue for FastPathTransform {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        match value {
            Value::FastTransform(ft) => Some(*ft),
            _ => None,
        }
    }
}

impl<T: IntoRegistryValue> IntoRegistryValue for Vec<T> {
    fn into_registry_value(self) -> Value {
        Value::List(self.into_iter().map(T::into_registry_value).collect())
    }
}

impl<T: TryFromRegistryValue> TryFromRegistryValue for Vec<T> {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        match value {
            Value::List(items) => items.iter().map(T::try_from_registry_value).collect(),
            _ => None,
        }
    }
}
