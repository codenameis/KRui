//! Preview inspector schema metadata types (`FieldRole`, `FieldValueKind`, `FieldMeta`, `ActionMeta`).

use super::Value;

/// Binding role of a field on a `#[state_holder]` or `#[component]` struct.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldRole {
    /// External `#[prop]` attribute accepted by a component tag.
    Prop,
    /// Writable reactive `Signal<T>` field.
    Signal,
    /// Read-only reactive view `ReadSignal<T>` field.
    ReadSignal,
    /// Derived read-only `Computed<T>` field.
    Computed,
    /// Latest-Wins asynchronous query `AsyncQuery<T, E>` field.
    AsyncQuery,
    /// Mutation command `AsyncCommand<T, E>` field.
    AsyncCommand,
    /// Coalescing push-stream watch `AsyncWatch<T>` field.
    AsyncWatch,
    /// Nested reactive state holder or sub-component implementing `Registry`.
    Nested,
    /// Event port `Callback<T>` handle.
    Callback,
    /// Non-reactive plain data field.
    Plain,
}

/// Dynamic value category inferred for preview inspector UI controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldValueKind {
    Bool,
    Int,
    Float,
    String,
    List,
    Record,
    Command,
    Callback,
    Unknown,
}

/// Preview inspector descriptor for one field on a [`super::Registry`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldMeta {
    pub name: String,
    pub role: FieldRole,
    pub value_kind: FieldValueKind,
    pub writable: bool,
}

/// Preview inspector descriptor for an invokable method/action on a [`super::Registry`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionMeta {
    pub name: String,
    pub arg_count: usize,
}

/// Classifies a dynamic runtime [`Value`] into a preview inspector [`FieldValueKind`].
pub fn infer_value_kind(value: &Value) -> FieldValueKind {
    match value {
        Value::Bool(_) => FieldValueKind::Bool,
        Value::Int(_) => FieldValueKind::Int,
        Value::Float(_) => FieldValueKind::Float,
        Value::Str(_) => FieldValueKind::String,
        Value::List(_) => FieldValueKind::List,
        Value::Record(_) => FieldValueKind::Record,
        Value::Command(_) | Value::InputHandler(_) => FieldValueKind::Command,
        Value::CanvasDraw(_)
        | Value::PointerHandler(_)
        | Value::WheelHandler(_)
        | Value::SwipeHandler(_)
        | Value::PinchHandler(_)
        | Value::LongPressHandler(_)
        | Value::FastTransform(_)
        | Value::Unit => FieldValueKind::Unknown,
    }
}
