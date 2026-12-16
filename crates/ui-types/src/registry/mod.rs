//! Dynamic name registry (`Value`, `DynSignal`, `Registry`, `ScopeRegistry`) for live preview.
//!
//! Compiled **only** when `#[cfg(feature = "preview")]` is active so release builds incur
//! zero code-size or runtime overhead.

mod async_records;
mod conversions;
mod extra_values;
mod metadata;
mod method_overlay;
mod preview_holder;

pub use async_records::{AsyncCommandRecord, AsyncQueryRecord, AsyncWatchRecord};
pub use conversions::{
    IntoRegistryValue, RegistryFieldExt, RegistryFieldFallback, RegistryMethodDispatchFallback,
    ScopeFieldProbe, TryFromRegistryValue,
};
pub use metadata::{infer_value_kind, ActionMeta, FieldMeta, FieldRole, FieldValueKind};
pub use method_overlay::MethodOverlayRegistry;
pub use preview_holder::{
    PreviewFieldProbe, PreviewFieldSlot, PreviewFieldSlotFallback, PreviewHolderRegistry,
    PreviewMethodCallLog, PreviewMethodSpec, PreviewSlotConvertible,
};

use crate::events::{LongPressTarget, PinchTarget, SwipeTarget};
use crate::gestures::{LongPressEvent, PinchEvent, SwipeEvent};
use crate::{
    CanvasDraw, ClickTarget, InputTarget, LongPressHandler, PinchHandler, PointerEvent,
    PointerHandler, PointerTarget, SwipeHandler, WheelEvent, WheelHandler, WheelTarget,
};
use krui_signals::{Computed, FastPathTransform, ReadSignal, Signal};
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

/// Reference-counted handle to a [`Registry`] object inside [`Value::Record`].
pub type RegistryRef = Rc<dyn Registry>;

/// Executable click action (`Callback<()>` or closure) stored inside [`Value::Command`].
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

/// Executable `<input>` string handler stored inside [`Value::InputHandler`].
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

/// Dynamically-typed runtime value used by the live preview interpreter (`preview` feature only).
#[derive(Clone)]
pub enum Value {
    /// Boolean scalar (`true` / `false`).
    Bool(bool),
    /// 64-bit signed integer scalar.
    Int(i64),
    /// 64-bit floating-point scalar.
    Float(f64),
    /// UTF-8 string scalar.
    Str(String),
    /// Homogeneous or heterogeneous list of values (used by `<for each={item in list}>`).
    List(Vec<Value>),
    /// Nested object/struct/service implementing [`Registry`].
    Record(RegistryRef),
    /// Executable click action (`Callback<()>` or registered method/closure).
    Command(DynCommand),
    /// Executable text-input handler (`Callback<String>` or registered input closure).
    InputHandler(DynInputHandler),
    /// 2D canvas drawing callback (`CanvasDraw`).
    CanvasDraw(CanvasDraw),
    /// Rich viewport pointer handler (`PointerHandler`).
    PointerHandler(PointerHandler),
    /// Rich viewport wheel handler (`WheelHandler`).
    WheelHandler(WheelHandler),
    /// Gesture swipe handler (`SwipeHandler`).
    SwipeHandler(SwipeHandler),
    /// Gesture pinch handler (`PinchHandler`).
    PinchHandler(PinchHandler),
    /// Gesture long-press handler (`LongPressHandler`).
    LongPressHandler(LongPressHandler),
    /// Compositor fast-path transform bundle (`FastPathTransform`).
    FastTransform(FastPathTransform),
    /// Unit return value (`()`).
    Unit,
}

/// Error returned when invoking a method or command on a [`Registry`].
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

type DynGetter = Rc<dyn Fn() -> Value>;
type DynSetter = Rc<dyn Fn(Value) -> Result<(), CallError>>;

/// Type-erased reactive signal/computed handle for the live preview interpreter.
///
/// Calling [`DynSignal::get`] inside an `Effect` or `Computed` automatically subscribes the
/// caller to the underlying `Signal<T>` or `Computed<T>` in `krui-signals`.
#[derive(Clone)]
pub struct DynSignal {
    getter: DynGetter,
    setter: Option<DynSetter>,
    f32_signal: Option<Signal<f32>>,
    fast_transform: Option<FastPathTransform>,
}

impl fmt::Debug for DynSignal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DynSignal")
            .field("writable", &self.setter.is_some())
            .field("is_f32_signal", &self.f32_signal.is_some())
            .finish()
    }
}

impl DynSignal {
    /// Wraps a read-write `Signal<T>` into a `DynSignal`.
    pub fn from_signal<T>(sig: Signal<T>) -> Self
    where
        T: Clone + IntoRegistryValue + TryFromRegistryValue + 'static,
    {
        let f32_signal = T::try_as_f32_signal(sig);
        Self {
            getter: Rc::new(move || {
                sig.try_get()
                    .map_or(Value::Unit, IntoRegistryValue::into_registry_value)
            }),
            setter: Some(Rc::new(move |val: Value| {
                let parsed =
                    T::try_from_registry_value(&val).ok_or_else(|| CallError::TypeMismatch {
                        method: "Signal::set".to_string(),
                        arg_index: 0,
                        expected: std::any::type_name::<T>(),
                        actual: format!("{val:?}"),
                    })?;
                sig.set(parsed);
                Ok(())
            })),
            f32_signal,
            fast_transform: None,
        }
    }

    /// Wraps a read-only `Signal<T>` (when `T` does not implement `TryFromRegistryValue`) into a `DynSignal`.
    pub fn from_readonly_signal<T>(sig: Signal<T>) -> Self
    where
        T: Clone + IntoRegistryValue + 'static,
    {
        let f32_signal = T::try_as_f32_signal(sig);
        Self {
            getter: Rc::new(move || {
                sig.try_get()
                    .map_or(Value::Unit, IntoRegistryValue::into_registry_value)
            }),
            setter: None,
            f32_signal,
            fast_transform: None,
        }
    }

    /// Wraps a read-only `Computed<T>` into a `DynSignal`.
    pub fn from_computed<T>(comp: Computed<T>) -> Self
    where
        T: Clone + IntoRegistryValue + 'static,
    {
        let f32_signal = T::try_as_f32_signal(comp.as_signal());
        Self {
            getter: Rc::new(move || {
                comp.as_signal()
                    .try_get()
                    .map_or(Value::Unit, IntoRegistryValue::into_registry_value)
            }),
            setter: None,
            f32_signal,
            fast_transform: None,
        }
    }

    /// Wraps a read-only `ReadSignal<T>` into a non-writable `DynSignal`.
    pub fn from_read_signal<T>(sig: ReadSignal<T>) -> Self
    where
        T: Clone + IntoRegistryValue + 'static,
    {
        Self {
            getter: Rc::new(move || {
                sig.try_get()
                    .map_or(Value::Unit, IntoRegistryValue::into_registry_value)
            }),
            setter: None,
            f32_signal: None,
            fast_transform: None,
        }
    }

    /// Wraps an arbitrary read-only reactive getter closure into a `DynSignal`.
    pub fn from_getter(getter: Rc<dyn Fn() -> Value>) -> Self {
        Self {
            getter,
            setter: None,
            f32_signal: None,
            fast_transform: None,
        }
    }

    /// Wraps a `FastPathTransform` into a `DynSignal`.
    pub fn from_fast_transform(ft: FastPathTransform) -> Self {
        Self {
            getter: Rc::new(move || Value::FastTransform(ft)),
            setter: None,
            f32_signal: None,
            fast_transform: Some(ft),
        }
    }

    /// Reads the current value, subscribing any active `Effect` or `Computed`.
    pub fn get(&self) -> Value {
        (self.getter)()
    }

    /// Writes a new value if this `DynSignal` wraps a writable `Signal<T>`.
    pub fn set(&self, value: Value) -> Result<(), CallError> {
        let Some(setter) = &self.setter else {
            return Err(CallError::ReadOnlySignal("<computed>".to_string()));
        };
        setter(value)
    }

    /// Returns `true` if this `DynSignal` supports [`DynSignal::set`].
    pub fn is_writable(&self) -> bool {
        self.setter.is_some()
    }

    /// Returns the underlying `Signal<f32>` if this signal's native type is `f32`
    /// (used for zero-overhead paint/layout slot bindings in preview mode).
    pub fn as_f32_signal(&self) -> Option<Signal<f32>> {
        self.f32_signal
    }

    /// Returns the underlying `FastPathTransform` if this wraps a `FastPathTransform`.
    pub fn as_fast_transform(&self) -> Option<FastPathTransform> {
        self.fast_transform
    }
}

/// Name-to-value/signal/method lookup table used by the live preview interpreter (`preview` feature only).
pub trait Registry {
    /// Evaluates and returns the current [`Value`] at `path` (e.g. `"product_title"` or `"model.cash_text"`).
    ///
    /// Calling `get` inside an `Effect` subscribes the `Effect` to any underlying reactive signals.
    fn get(&self, path: &str) -> Option<Value>;

    /// Looks up a reactive [`DynSignal`] handle at `path` (supports `get`, `set` for `bind:value`,
    /// and `as_f32_signal` for paint/layout slot bindings).
    fn signal(&self, path: &str) -> Option<DynSignal>;

    /// Invokes a registered method or command at `name` (e.g. `"buy_equity"`, `"model.reset"`, or `"on"`)
    /// with dynamically evaluated arguments `args`.
    fn call(&self, name: &str, args: &[Value]) -> Result<Value, CallError>;

    /// Evaluates side-effect-free method validation at `name` with `args`.
    fn validate_call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        self.call(name, args)
    }

    /// Returns inspector field descriptors for this registry object.
    fn list_fields(&self) -> Vec<FieldMeta> {
        Vec::new()
    }

    /// Mutates a reactive signal field addressed by `path` (supports dotted nested paths).
    fn set_field_value(&self, path: &str, value: Value) -> Result<(), CallError> {
        let trimmed = path.trim();
        if let Some((head, tail)) = trimmed.split_once('.') {
            if let Some(Value::Record(sub)) = self.get(head) {
                return sub.set_field_value(tail, value);
            }
            return Err(CallError::UnknownMethod(trimmed.to_string()));
        }
        let Some(sig) = self.signal(trimmed) else {
            return Err(CallError::ReadOnlySignal(trimmed.to_string()));
        };
        sig.set(value)
    }

    /// Returns 0-argument action descriptors callable via [`Self::invoke_action`].
    fn list_actions(&self) -> Vec<ActionMeta> {
        Vec::new()
    }

    /// Invokes a 0-argument action by name.
    fn invoke_action(&self, name: &str) -> Result<Value, CallError> {
        self.call(name, &[])
    }

    /// Returns the primary projected value for single-value reactive wrappers such as
    /// [`AsyncWatchRecord`] so `{state.watch}` shorthand in preview matches compiled macros.
    /// Ordinary struct records return `None`.
    fn primary_value(&self) -> Option<Value> {
        None
    }
}

#[derive(Clone)]
enum ScopeEntry {
    Registry(RegistryRef),
    Signal(DynSignal),
    RecordWithSignal { reg: RegistryRef, sig: DynSignal },
    Value(Value),
}

impl ScopeEntry {
    fn resolve_record(&self) -> Option<RegistryRef> {
        match self {
            Self::Registry(r) | Self::RecordWithSignal { reg: r, .. } => Some(r.clone()),
            Self::Value(Value::Record(r)) => Some(r.clone()),
            Self::Signal(sig) => match sig.get() {
                Value::Record(r) => Some(r),
                _ => None,
            },
            Self::Value(_) => None,
        }
    }
}

fn call_or_validate_command(
    cmd: &DynCommand,
    name: &str,
    args: &[Value],
    execute: bool,
) -> Result<Value, CallError> {
    if !args.is_empty() {
        return Err(CallError::ArityMismatch {
            method: name.to_string(),
            expected: 0,
            actual: args.len(),
        });
    }
    if execute {
        cmd.execute();
    }
    Ok(Value::Unit)
}

/// Composite root registry that maps template root variable names (e.g., `"catalog_vm"`, `"cart_vm"`,
/// `"controller"`, `"store"`) to their respective [`Registry`] or [`DynSignal`] instances.
#[derive(Default, Clone)]
pub struct ScopeRegistry {
    entries: HashMap<String, ScopeEntry>,
}

impl ScopeRegistry {
    /// Creates an empty `ScopeRegistry`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if no sub-registries, signals, or values have been registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Registers a named sub-registry (such as a `#[state_holder]` or `#[component]`).
    pub fn insert_registry(&mut self, name: impl Into<String>, reg: impl Registry + 'static) {
        self.entries
            .insert(name.into(), ScopeEntry::Registry(Rc::new(reg)));
    }

    /// Registers a shared [`RegistryRef`] under `name`.
    pub fn insert_registry_ref(&mut self, name: impl Into<String>, reg: RegistryRef) {
        self.entries.insert(name.into(), ScopeEntry::Registry(reg));
    }

    /// Registers a standalone [`DynSignal`] under `name` (e.g. local signals like `x_pos` or `header_shake`).
    pub fn insert_signal(&mut self, name: impl Into<String>, sig: DynSignal) {
        self.entries.insert(name.into(), ScopeEntry::Signal(sig));
    }

    /// Registers a constant or callback [`Value`] under `name`.
    pub fn insert_value(&mut self, name: impl Into<String>, val: Value) {
        self.entries.insert(name.into(), ScopeEntry::Value(val));
    }

    fn insert_entry_pair(
        &mut self,
        name: String,
        sig_opt: Option<DynSignal>,
        val_opt: Option<Value>,
    ) {
        match (sig_opt, val_opt) {
            (Some(sig), Some(Value::Record(reg)))
                if !sig.is_writable()
                    && krui_signals::untracked(|| reg.primary_value().is_some()) =>
            {
                self.entries
                    .insert(name, ScopeEntry::RecordWithSignal { reg, sig });
            }
            (Some(sig), _) => {
                self.entries.insert(name, ScopeEntry::Signal(sig));
            }
            (None, Some(Value::Record(reg))) => {
                self.entries.insert(name, ScopeEntry::Registry(reg));
            }
            (None, Some(val)) => {
                self.entries.insert(name, ScopeEntry::Value(val));
            }
            (None, None) => {}
        }
    }

    /// Inserts a root template variable (`Signal<T>`, `Computed<T>`, `Registry` struct, `CanvasDraw`, etc.)
    /// using [`RegistryFieldExt`].
    pub fn insert_field<F: RegistryFieldExt>(&mut self, name: impl Into<String>, field: &F) {
        let name = name.into();
        let sig_opt = field.registry_field_signal();
        let val_opt = krui_signals::untracked(|| field.registry_field_get());
        self.insert_entry_pair(name, sig_opt, val_opt);
    }

    /// Inserts an already extracted `(Option<DynSignal>, Option<Value>)` pair into this `ScopeRegistry`.
    pub fn insert_probed_field(
        &mut self,
        name: impl Into<String>,
        probed: (Option<DynSignal>, Option<Value>),
    ) {
        self.insert_entry_pair(name.into(), probed.0, probed.1);
    }
}

impl Registry for ScopeRegistry {
    fn get(&self, path: &str) -> Option<Value> {
        let trimmed = path.trim();
        if let Some((head, tail)) = trimmed.split_once('.') {
            return self.entries.get(head)?.resolve_record()?.get(tail);
        }
        match self.entries.get(trimmed)? {
            ScopeEntry::Signal(sig) => Some(sig.get()),
            ScopeEntry::Value(val) => Some(val.clone()),
            ScopeEntry::Registry(r) | ScopeEntry::RecordWithSignal { reg: r, .. } => {
                Some(Value::Record(r.clone()))
            }
        }
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        let trimmed = path.trim();
        if let Some((head, tail)) = trimmed.split_once('.') {
            return self.entries.get(head)?.resolve_record()?.signal(tail);
        }
        match self.entries.get(trimmed)? {
            ScopeEntry::Signal(sig) | ScopeEntry::RecordWithSignal { sig, .. } => Some(sig.clone()),
            ScopeEntry::Registry(_) | ScopeEntry::Value(_) => None,
        }
    }

    fn list_fields(&self) -> Vec<FieldMeta> {
        krui_signals::untracked(|| {
            let mut fields = Vec::with_capacity(self.entries.len());
            for (name, entry) in &self.entries {
                let meta = match entry {
                    ScopeEntry::Signal(sig) => {
                        let val = sig.get();
                        let role = if matches!(val, Value::Record(_)) {
                            FieldRole::Nested
                        } else if sig.is_writable() {
                            FieldRole::Signal
                        } else {
                            FieldRole::Computed
                        };
                        FieldMeta {
                            name: name.clone(),
                            role,
                            value_kind: infer_value_kind(&val),
                            writable: sig.is_writable(),
                        }
                    }
                    ScopeEntry::Registry(_) => FieldMeta {
                        name: name.clone(),
                        role: FieldRole::Nested,
                        value_kind: FieldValueKind::Record,
                        writable: false,
                    },
                    ScopeEntry::RecordWithSignal { .. } => FieldMeta {
                        name: name.clone(),
                        role: FieldRole::AsyncWatch,
                        value_kind: FieldValueKind::Record,
                        writable: false,
                    },
                    ScopeEntry::Value(val) => {
                        let role = match val {
                            Value::Record(_) => FieldRole::Nested,
                            Value::Command(_) | Value::InputHandler(_) => FieldRole::Callback,
                            _ => FieldRole::Plain,
                        };
                        let value_kind = match val {
                            Value::Command(_) | Value::InputHandler(_) => FieldValueKind::Callback,
                            other => infer_value_kind(other),
                        };
                        FieldMeta {
                            name: name.clone(),
                            role,
                            value_kind,
                            writable: false,
                        }
                    }
                };
                fields.push(meta);
            }
            fields.sort_by(|a, b| a.name.cmp(&b.name));
            fields
        })
    }

    fn set_field_value(&self, path: &str, value: Value) -> Result<(), CallError> {
        let trimmed = path.trim();
        if let Some((head, tail)) = trimmed.split_once('.') {
            let Some(sub) = self.entries.get(head).and_then(ScopeEntry::resolve_record) else {
                return Err(CallError::UnknownMethod(trimmed.to_string()));
            };
            return sub.set_field_value(tail, value);
        }
        let Some(ScopeEntry::Signal(sig)) = self.entries.get(trimmed) else {
            return Err(CallError::ReadOnlySignal(trimmed.to_string()));
        };
        sig.set(value)
    }

    fn list_actions(&self) -> Vec<ActionMeta> {
        let mut actions = Vec::new();
        for (name, entry) in &self.entries {
            match entry {
                ScopeEntry::Value(Value::Command(_)) => actions.push(ActionMeta {
                    name: name.clone(),
                    arg_count: 0,
                }),
                ScopeEntry::Registry(sub) | ScopeEntry::RecordWithSignal { reg: sub, .. } => {
                    for act in sub.list_actions() {
                        actions.push(ActionMeta {
                            name: format!("{name}.{}", act.name),
                            arg_count: act.arg_count,
                        });
                    }
                }
                _ => {}
            }
        }
        actions.sort_by(|a, b| a.name.cmp(&b.name));
        actions
    }

    fn call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        let trimmed = name.trim();
        if let Some((head, tail)) = trimmed.split_once('.') {
            if let Some(sub) = self.entries.get(head).and_then(ScopeEntry::resolve_record) {
                return sub.call(tail, args);
            }
        }
        if let Some(Value::Command(cmd)) = self.get(trimmed) {
            return call_or_validate_command(&cmd, trimmed, args, true);
        }
        Err(CallError::UnknownMethod(trimmed.to_string()))
    }

    fn validate_call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        let trimmed = name.trim();
        if let Some((head, tail)) = trimmed.split_once('.') {
            if let Some(sub) = self.entries.get(head).and_then(ScopeEntry::resolve_record) {
                return sub.validate_call(tail, args);
            }
        }
        if let Some(Value::Command(cmd)) = self.get(trimmed) {
            return call_or_validate_command(&cmd, trimmed, args, false);
        }
        Err(CallError::UnknownMethod(trimmed.to_string()))
    }
}
