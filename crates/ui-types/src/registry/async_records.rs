//! [`Registry`] and [`RegistryFieldExt`] adapters for [`ReadSignal`], [`AsyncQuery`],
//! [`AsyncCommand`], and [`AsyncWatch`].

use super::{
    infer_value_kind, CallError, DynSignal, FieldMeta, FieldRole, FieldValueKind,
    IntoRegistryValue, Registry, RegistryFieldExt, Value,
};
use krui_signals::{AsyncCommand, AsyncQuery, AsyncStatus, AsyncWatch, ReadSignal};
use std::fmt;
use std::rc::Rc;

fn split_dotted(path: &str) -> (&str, Option<&str>) {
    match path.trim().split_once('.') {
        Some((head, tail)) => (head, Some(tail)),
        None => (path.trim(), None),
    }
}

fn delegate_get(val: Value, tail: Option<&str>) -> Option<Value> {
    let Some(rest) = tail else {
        return Some(val);
    };
    match val {
        Value::Record(sub) => sub.get(rest),
        _ => None,
    }
}

fn delegate_signal(sig: Option<DynSignal>, tail: Option<&str>) -> Option<DynSignal> {
    let Some(rest) = tail else {
        return sig;
    };
    let s = sig?;
    match s.get() {
        Value::Record(sub) => sub.signal(rest),
        _ => None,
    }
}

fn read_only_meta(name: &str, value: &Value) -> FieldMeta {
    FieldMeta {
        name: name.to_string(),
        role: FieldRole::ReadSignal,
        value_kind: infer_value_kind(value),
        writable: false,
    }
}

fn read_display_error<E: fmt::Display + 'static>(sig: ReadSignal<Option<E>>) -> Value {
    sig.try_with(|opt| match opt {
        Some(err) => Value::Str(err.to_string()),
        None => Value::Unit,
    })
    .unwrap_or(Value::Unit)
}

impl<T> RegistryFieldExt for ReadSignal<T>
where
    T: Clone + IntoRegistryValue + 'static,
{
    fn registry_field_get(&self) -> Option<Value> {
        Some(
            self.try_get()
                .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
        )
    }

    fn registry_field_signal(&self) -> Option<DynSignal> {
        Some(DynSignal::from_read_signal(*self))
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
                FieldRole::ReadSignal
            },
            value_kind: infer_value_kind(&val),
            writable: false,
        }
    }
}

/// Preview [`Registry`] projection over an [`AsyncQuery`].
pub struct AsyncQueryRecord<T: 'static, E: 'static>(pub AsyncQuery<T, E>);

impl<T, E> Registry for AsyncQueryRecord<T, E>
where
    T: Clone + IntoRegistryValue + 'static,
    E: fmt::Display + 'static,
{
    fn get(&self, path: &str) -> Option<Value> {
        let (head, tail) = split_dotted(path);
        let val = match head {
            "data" => self
                .0
                .data
                .try_get()
                .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
            "is_loading" => self.0.is_loading.try_get().map_or(Value::Unit, Value::Bool),
            "error" => read_display_error(self.0.error),
            "status" => self
                .0
                .status
                .try_get()
                .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
            _ => return None,
        };
        delegate_get(val, tail)
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        let (head, tail) = split_dotted(path);
        let sig = match head {
            "data" => Some(DynSignal::from_read_signal(self.0.data)),
            "is_loading" => Some(DynSignal::from_read_signal(self.0.is_loading)),
            "error" => {
                let err_sig = self.0.error;
                Some(DynSignal::from_getter(Rc::new(move || {
                    read_display_error(err_sig)
                })))
            }
            "status" => Some(DynSignal::from_read_signal(self.0.status)),
            _ => return None,
        };
        delegate_signal(sig, tail)
    }

    fn call(&self, name: &str, _args: &[Value]) -> Result<Value, CallError> {
        Err(CallError::UnknownMethod(name.to_string()))
    }

    fn list_fields(&self) -> Vec<FieldMeta> {
        krui_signals::untracked(|| {
            vec![
                read_only_meta(
                    "data",
                    &self
                        .0
                        .data
                        .try_get()
                        .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
                ),
                read_only_meta("error", &read_display_error(self.0.error)),
                read_only_meta(
                    "is_loading",
                    &self.0.is_loading.try_get().map_or(Value::Unit, Value::Bool),
                ),
                read_only_meta(
                    "status",
                    &self
                        .0
                        .status
                        .try_get()
                        .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
                ),
            ]
        })
    }
}

impl<T, E> RegistryFieldExt for AsyncQuery<T, E>
where
    T: Clone + IntoRegistryValue + 'static,
    E: fmt::Display + 'static,
{
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::Record(Rc::new(AsyncQueryRecord(*self))))
    }

    fn registry_field_meta(&self, name: &str, is_prop: bool) -> FieldMeta {
        FieldMeta {
            name: name.to_string(),
            role: if is_prop {
                FieldRole::Prop
            } else {
                FieldRole::AsyncQuery
            },
            value_kind: FieldValueKind::Record,
            writable: false,
        }
    }
}

/// Preview [`Registry`] projection over an [`AsyncCommand`].
pub struct AsyncCommandRecord<T: 'static, E: 'static>(pub AsyncCommand<T, E>);

impl<T, E> Registry for AsyncCommandRecord<T, E>
where
    T: Clone + IntoRegistryValue + 'static,
    E: fmt::Display + 'static,
{
    fn get(&self, path: &str) -> Option<Value> {
        let (head, tail) = split_dotted(path);
        let val = match head {
            "is_pending" => self.0.is_pending.try_get().map_or(Value::Unit, Value::Bool),
            "error" => read_display_error(self.0.error),
            "last_value" => self
                .0
                .last_value
                .try_get()
                .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
            "status" => self
                .0
                .status
                .try_get()
                .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
            _ => return None,
        };
        delegate_get(val, tail)
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        let (head, tail) = split_dotted(path);
        let sig = match head {
            "is_pending" => Some(DynSignal::from_read_signal(self.0.is_pending)),
            "error" => {
                let err_sig = self.0.error;
                Some(DynSignal::from_getter(Rc::new(move || {
                    read_display_error(err_sig)
                })))
            }
            "last_value" => Some(DynSignal::from_read_signal(self.0.last_value)),
            "status" => Some(DynSignal::from_read_signal(self.0.status)),
            _ => return None,
        };
        delegate_signal(sig, tail)
    }

    fn call(&self, name: &str, _args: &[Value]) -> Result<Value, CallError> {
        Err(CallError::UnknownMethod(name.to_string()))
    }

    fn list_fields(&self) -> Vec<FieldMeta> {
        krui_signals::untracked(|| {
            vec![
                read_only_meta("error", &read_display_error(self.0.error)),
                read_only_meta(
                    "is_pending",
                    &self.0.is_pending.try_get().map_or(Value::Unit, Value::Bool),
                ),
                read_only_meta(
                    "last_value",
                    &self
                        .0
                        .last_value
                        .try_get()
                        .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
                ),
                read_only_meta(
                    "status",
                    &self
                        .0
                        .status
                        .try_get()
                        .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
                ),
            ]
        })
    }
}

impl<T, E> RegistryFieldExt for AsyncCommand<T, E>
where
    T: Clone + IntoRegistryValue + 'static,
    E: fmt::Display + 'static,
{
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::Record(Rc::new(AsyncCommandRecord(*self))))
    }

    fn registry_field_meta(&self, name: &str, is_prop: bool) -> FieldMeta {
        FieldMeta {
            name: name.to_string(),
            role: if is_prop {
                FieldRole::Prop
            } else {
                FieldRole::AsyncCommand
            },
            value_kind: FieldValueKind::Record,
            writable: false,
        }
    }
}

/// Preview [`Registry`] projection over an [`AsyncWatch`].
pub struct AsyncWatchRecord<T: 'static>(pub AsyncWatch<T>);

impl<T> AsyncWatchRecord<T> {
    fn watch_status(&self) -> AsyncStatus {
        if self.0.is_alive() {
            AsyncStatus::Ready
        } else {
            AsyncStatus::Idle
        }
    }
}

impl<T> Registry for AsyncWatchRecord<T>
where
    T: Clone + IntoRegistryValue + 'static,
{
    fn get(&self, path: &str) -> Option<Value> {
        let (head, tail) = split_dotted(path);
        let val = match head {
            "value" => self
                .0
                .value
                .try_get()
                .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
            "status" => self.watch_status().into_registry_value(),
            _ => return None,
        };
        delegate_get(val, tail)
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        let (head, tail) = split_dotted(path);
        let sig = match head {
            "value" => Some(DynSignal::from_read_signal(self.0.value)),
            "status" => {
                let w = self.0;
                Some(DynSignal::from_getter(Rc::new(move || {
                    if w.is_alive() {
                        AsyncStatus::Ready.into_registry_value()
                    } else {
                        AsyncStatus::Idle.into_registry_value()
                    }
                })))
            }
            _ => return None,
        };
        delegate_signal(sig, tail)
    }

    fn call(&self, name: &str, _args: &[Value]) -> Result<Value, CallError> {
        Err(CallError::UnknownMethod(name.to_string()))
    }

    fn primary_value(&self) -> Option<Value> {
        Some(
            self.0
                .value
                .try_get()
                .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
        )
    }

    fn list_fields(&self) -> Vec<FieldMeta> {
        krui_signals::untracked(|| {
            vec![
                read_only_meta("status", &self.watch_status().into_registry_value()),
                read_only_meta(
                    "value",
                    &self
                        .0
                        .value
                        .try_get()
                        .map_or(Value::Unit, IntoRegistryValue::into_registry_value),
                ),
            ]
        })
    }
}

impl<T> RegistryFieldExt for AsyncWatch<T>
where
    T: Clone + IntoRegistryValue + 'static,
{
    fn registry_field_get(&self) -> Option<Value> {
        Some(Value::Record(Rc::new(AsyncWatchRecord(*self))))
    }

    fn registry_field_signal(&self) -> Option<DynSignal> {
        Some(DynSignal::from_read_signal(self.value))
    }

    fn registry_field_meta(&self, name: &str, is_prop: bool) -> FieldMeta {
        FieldMeta {
            name: name.to_string(),
            role: if is_prop {
                FieldRole::Prop
            } else {
                FieldRole::AsyncWatch
            },
            value_kind: FieldValueKind::Record,
            writable: false,
        }
    }
}
