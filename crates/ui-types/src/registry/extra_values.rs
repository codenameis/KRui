//! Extra [`IntoRegistryValue`], [`TryFromRegistryValue`], and [`RegistryFieldExt`] adapters
//! for unsigned/signed integer widths, `()`, `Option<T>`, and [`krui_signals::AsyncStatus`].

use super::{IntoRegistryValue, RegistryFieldExt, TryFromRegistryValue, Value};
use krui_signals::AsyncStatus;

macro_rules! impl_signed_registry_scalar {
    ($($ty:ty),* $(,)?) => {
        $(
            impl IntoRegistryValue for $ty {
                fn into_registry_value(self) -> Value {
                    Value::Int(i64::from(self))
                }
            }

            impl TryFromRegistryValue for $ty {
                fn try_from_registry_value(value: &Value) -> Option<Self> {
                    value
                        .as_i64()
                        .and_then(|v| <$ty>::try_from(v).ok())
                        .or_else(|| value.as_str()?.trim().parse::<$ty>().ok())
                }
            }

            impl RegistryFieldExt for $ty {
                fn registry_field_get(&self) -> Option<Value> {
                    Some((*self).into_registry_value())
                }
            }
        )*
    };
}

macro_rules! impl_unsigned_registry_scalar {
    ($($ty:ty),* $(,)?) => {
        $(
            impl IntoRegistryValue for $ty {
                fn into_registry_value(self) -> Value {
                    Value::Int(i64::try_from(self).unwrap_or(i64::MAX))
                }
            }

            impl TryFromRegistryValue for $ty {
                fn try_from_registry_value(value: &Value) -> Option<Self> {
                    if let Some(n) = value.as_i64() {
                        return <$ty>::try_from(n).ok();
                    }
                    value.as_str()?.trim().parse::<$ty>().ok()
                }
            }

            impl RegistryFieldExt for $ty {
                fn registry_field_get(&self) -> Option<Value> {
                    Some((*self).into_registry_value())
                }
            }
        )*
    };
}

impl_signed_registry_scalar!(i8, i16);
impl_unsigned_registry_scalar!(u8, u16, u64);

impl IntoRegistryValue for isize {
    fn into_registry_value(self) -> Value {
        Value::Int(self as i64)
    }
}

impl TryFromRegistryValue for isize {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        value
            .as_i64()
            .and_then(|v| isize::try_from(v).ok())
            .or_else(|| value.as_str()?.trim().parse::<isize>().ok())
    }
}

impl RegistryFieldExt for isize {
    fn registry_field_get(&self) -> Option<Value> {
        Some((*self).into_registry_value())
    }
}

impl TryFromRegistryValue for () {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        matches!(value, Value::Unit).then_some(())
    }
}

impl RegistryFieldExt for () {
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::Unit)
    }
}

impl<T: IntoRegistryValue> IntoRegistryValue for Option<T> {
    fn into_registry_value(self) -> Value {
        match self {
            Some(v) => v.into_registry_value(),
            None => Value::Unit,
        }
    }
}

impl<T: TryFromRegistryValue> TryFromRegistryValue for Option<T> {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        match value {
            Value::Unit => Some(None),
            other => T::try_from_registry_value(other).map(Some),
        }
    }
}

impl<T: Clone + IntoRegistryValue + 'static> RegistryFieldExt for Option<T> {
    fn registry_field_get(&self) -> Option<Value> {
        Some(self.clone().into_registry_value())
    }
}

fn async_status_name(status: AsyncStatus) -> &'static str {
    match status {
        AsyncStatus::Idle => "Idle",
        AsyncStatus::Pending => "Pending",
        AsyncStatus::Ready => "Ready",
        AsyncStatus::Failed => "Failed",
    }
}

impl IntoRegistryValue for AsyncStatus {
    fn into_registry_value(self) -> Value {
        Value::Str(async_status_name(self).to_string())
    }
}

impl TryFromRegistryValue for AsyncStatus {
    fn try_from_registry_value(value: &Value) -> Option<Self> {
        let raw = value.as_str()?.trim();
        let variant = raw.strip_prefix("AsyncStatus::").unwrap_or(raw);
        match variant {
            "Idle" => Some(Self::Idle),
            "Pending" => Some(Self::Pending),
            "Ready" => Some(Self::Ready),
            "Failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

impl RegistryFieldExt for AsyncStatus {
    fn registry_field_get(&self) -> Option<Value> {
        Some((*self).into_registry_value())
    }
}
