//! Service-free standalone preview registry (`PreviewHolderRegistry`).

use super::{
    infer_value_kind, ActionMeta, CallError, DynSignal, FieldMeta, FieldRole, FieldValueKind,
    IntoRegistryValue, Registry, RegistryRef, TryFromRegistryValue, Value,
};
use krui_signals::{
    AsyncCommand, AsyncQuery, AsyncStatus, AsyncWatch, Computed, ReadSignal, Signal,
};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::marker::PhantomData;
use std::rc::Rc;

const MAX_PREVIEW_CALL_LOGS: usize = 512;

/// Static method descriptor passed into [`PreviewHolderRegistry`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewMethodSpec {
    pub name: String,
    pub arg_count: usize,
}

/// Recorded No-op invocation produced when invoking a method in service-free preview mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewMethodCallLog {
    pub name: String,
    pub args: Vec<String>,
    pub formatted: String,
}

#[derive(Clone)]
struct PreviewSubLeaf {
    role: FieldRole,
    signal: DynSignal,
}

#[derive(Clone)]
struct PreviewSubRecord {
    fields: HashMap<String, PreviewSubLeaf>,
    primary_leaf: Option<&'static str>,
}

impl PreviewSubRecord {
    fn from_leaves(entries: Vec<(&'static str, FieldRole, DynSignal)>) -> Self {
        let mut fields = HashMap::with_capacity(entries.len());
        for (name, role, signal) in entries {
            fields.insert(name.to_string(), PreviewSubLeaf { role, signal });
        }
        Self {
            fields,
            primary_leaf: None,
        }
    }

    fn from_leaves_with_primary(
        entries: Vec<(&'static str, FieldRole, DynSignal)>,
        primary_leaf: &'static str,
    ) -> Self {
        let mut out = Self::from_leaves(entries);
        out.primary_leaf = Some(primary_leaf);
        out
    }
}

impl Registry for PreviewSubRecord {
    fn get(&self, path: &str) -> Option<Value> {
        let trimmed = path.trim();
        if let Some((head, tail)) = trimmed.split_once('.') {
            let Value::Record(sub) = self.fields.get(head)?.signal.get() else {
                return None;
            };
            return sub.get(tail);
        }
        self.fields.get(trimmed).map(|leaf| leaf.signal.get())
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        let trimmed = path.trim();
        if let Some((head, tail)) = trimmed.split_once('.') {
            let Value::Record(sub) = self.fields.get(head)?.signal.get() else {
                return None;
            };
            return sub.signal(tail);
        }
        self.fields.get(trimmed).map(|leaf| leaf.signal.clone())
    }

    fn call(&self, name: &str, _args: &[Value]) -> Result<Value, CallError> {
        Err(CallError::UnknownMethod(name.to_string()))
    }

    fn primary_value(&self) -> Option<Value> {
        let key = self.primary_leaf?;
        self.fields.get(key).map(|leaf| leaf.signal.get())
    }

    fn list_fields(&self) -> Vec<FieldMeta> {
        krui_signals::untracked(|| {
            let mut out: Vec<FieldMeta> = self
                .fields
                .iter()
                .map(|(name, leaf)| FieldMeta {
                    name: name.clone(),
                    role: leaf.role,
                    value_kind: infer_value_kind(&leaf.signal.get()),
                    writable: leaf.signal.is_writable(),
                })
                .collect();
            out.sort_by(|a, b| a.name.cmp(&b.name));
            out
        })
    }
}

#[derive(Clone)]
enum PreviewSlotKind {
    Signal { role: FieldRole, sig: DynSignal },
    SubRecord { role: FieldRole, sub: RegistryRef },
    Opaque,
}

/// Type-erased field entry synthesized for [`PreviewHolderRegistry`] without constructing a `Service`.
#[derive(Clone)]
pub struct PreviewFieldSlot {
    pub name: String,
    kind: PreviewSlotKind,
}

impl PreviewFieldSlot {
    /// Returns a read-only opaque slot when a generic type lacks `PreviewSlotConvertible`.
    pub fn opaque(name: &str) -> Self {
        Self {
            name: name.to_string(),
            kind: PreviewSlotKind::Opaque,
        }
    }

    fn make_signal<T>(name: &str, role: FieldRole) -> Self
    where
        T: Default + Clone + IntoRegistryValue + TryFromRegistryValue + 'static,
    {
        let sig = DynSignal::from_signal(Signal::new(T::default()));
        Self {
            name: name.to_string(),
            kind: PreviewSlotKind::Signal { role, sig },
        }
    }

    fn meta(&self) -> FieldMeta {
        krui_signals::untracked(|| match &self.kind {
            PreviewSlotKind::Signal { role, sig } => FieldMeta {
                name: self.name.clone(),
                role: *role,
                value_kind: infer_value_kind(&sig.get()),
                writable: sig.is_writable(),
            },
            PreviewSlotKind::SubRecord { role, .. } => FieldMeta {
                name: self.name.clone(),
                role: *role,
                value_kind: FieldValueKind::Record,
                writable: false,
            },
            PreviewSlotKind::Opaque => FieldMeta {
                name: self.name.clone(),
                role: FieldRole::Plain,
                value_kind: FieldValueKind::Unknown,
                writable: false,
            },
        })
    }
}

/// Converts a single `#[state_holder]` `pub` binding field into an interactive preview slot.
pub trait PreviewSlotConvertible {
    /// Synthesizes a preview slot with editable backing storage and zero backend dependencies.
    fn make_preview_slot(name: &str) -> PreviewFieldSlot;
}

impl<T> PreviewSlotConvertible for Signal<T>
where
    T: Default + Clone + IntoRegistryValue + TryFromRegistryValue + 'static,
{
    fn make_preview_slot(name: &str) -> PreviewFieldSlot {
        PreviewFieldSlot::make_signal::<T>(name, FieldRole::Signal)
    }
}

impl<T> PreviewSlotConvertible for ReadSignal<T>
where
    T: Default + Clone + IntoRegistryValue + TryFromRegistryValue + 'static,
{
    fn make_preview_slot(name: &str) -> PreviewFieldSlot {
        PreviewFieldSlot::make_signal::<T>(name, FieldRole::ReadSignal)
    }
}

impl<T> PreviewSlotConvertible for Computed<T>
where
    T: Default + Clone + IntoRegistryValue + TryFromRegistryValue + 'static,
{
    fn make_preview_slot(name: &str) -> PreviewFieldSlot {
        PreviewFieldSlot::make_signal::<T>(name, FieldRole::Computed)
    }
}

impl<T, E> PreviewSlotConvertible for AsyncQuery<T, E>
where
    T: Default + Clone + IntoRegistryValue + TryFromRegistryValue + 'static,
    E: 'static,
{
    fn make_preview_slot(name: &str) -> PreviewFieldSlot {
        let sub = PreviewSubRecord::from_leaves(vec![
            (
                "data",
                FieldRole::ReadSignal,
                DynSignal::from_signal(Signal::new(T::default())),
            ),
            (
                "is_loading",
                FieldRole::ReadSignal,
                DynSignal::from_signal(Signal::new(false)),
            ),
            (
                "error",
                FieldRole::ReadSignal,
                DynSignal::from_signal(Signal::new(Option::<String>::None)),
            ),
            (
                "status",
                FieldRole::ReadSignal,
                DynSignal::from_signal(Signal::new(AsyncStatus::Idle)),
            ),
        ]);
        PreviewFieldSlot {
            name: name.to_string(),
            kind: PreviewSlotKind::SubRecord {
                role: FieldRole::AsyncQuery,
                sub: Rc::new(sub),
            },
        }
    }
}

impl<T, E> PreviewSlotConvertible for AsyncCommand<T, E>
where
    T: Clone + IntoRegistryValue + TryFromRegistryValue + 'static,
    E: 'static,
{
    fn make_preview_slot(name: &str) -> PreviewFieldSlot {
        let sub = PreviewSubRecord::from_leaves(vec![
            (
                "is_pending",
                FieldRole::ReadSignal,
                DynSignal::from_signal(Signal::new(false)),
            ),
            (
                "error",
                FieldRole::ReadSignal,
                DynSignal::from_signal(Signal::new(Option::<String>::None)),
            ),
            (
                "last_value",
                FieldRole::ReadSignal,
                DynSignal::from_signal(Signal::new(Option::<T>::None)),
            ),
            (
                "status",
                FieldRole::ReadSignal,
                DynSignal::from_signal(Signal::new(AsyncStatus::Idle)),
            ),
        ]);
        PreviewFieldSlot {
            name: name.to_string(),
            kind: PreviewSlotKind::SubRecord {
                role: FieldRole::AsyncCommand,
                sub: Rc::new(sub),
            },
        }
    }
}

impl<T> PreviewSlotConvertible for AsyncWatch<T>
where
    T: Default + Clone + IntoRegistryValue + TryFromRegistryValue + 'static,
{
    fn make_preview_slot(name: &str) -> PreviewFieldSlot {
        let sub = PreviewSubRecord::from_leaves_with_primary(
            vec![
                (
                    "value",
                    FieldRole::ReadSignal,
                    DynSignal::from_signal(Signal::new(T::default())),
                ),
                (
                    "status",
                    FieldRole::ReadSignal,
                    DynSignal::from_signal(Signal::new(AsyncStatus::Ready)),
                ),
            ],
            "value",
        );
        PreviewFieldSlot {
            name: name.to_string(),
            kind: PreviewSlotKind::SubRecord {
                role: FieldRole::AsyncWatch,
                sub: Rc::new(sub),
            },
        }
    }
}

/// Autoref probe used by `#[state_holder]` `preview_registry()` codegen to construct slots
/// without requiring every field type parameter to implement conversion traits.
pub struct PreviewFieldProbe<T>(pub PhantomData<T>);

impl<T: PreviewSlotConvertible> PreviewFieldProbe<T> {
    /// Builds an interactive preview slot for a convertible [`KruiBindingField`](krui_signals::KruiBindingField).
    pub fn build_preview_slot(&self, name: &str) -> PreviewFieldSlot {
        T::make_preview_slot(name)
    }
}

/// Fallback trait used by [`PreviewFieldProbe`] when `T` does not implement [`PreviewSlotConvertible`].
pub trait PreviewFieldSlotFallback {
    /// Builds a read-only opaque placeholder slot.
    fn build_preview_slot(&self, name: &str) -> PreviewFieldSlot;
}

impl<T> PreviewFieldSlotFallback for PreviewFieldProbe<T> {
    fn build_preview_slot(&self, name: &str) -> PreviewFieldSlot {
        PreviewFieldSlot::opaque(name)
    }
}

/// Service-free standalone preview [`Registry`] synthesized from `#[state_holder]` `pub` fields.
#[derive(Clone)]
pub struct PreviewHolderRegistry {
    slots: HashMap<String, PreviewFieldSlot>,
    methods: HashMap<String, usize>,
    noop_fallback: bool,
    calls: Rc<RefCell<VecDeque<PreviewMethodCallLog>>>,
}

impl PreviewHolderRegistry {
    /// Creates a service-free preview registry from synthesized `slots` and optional `methods`.
    pub fn new(slots: Vec<PreviewFieldSlot>, methods: Vec<PreviewMethodSpec>) -> Self {
        let slot_map = slots.into_iter().map(|s| (s.name.clone(), s)).collect();
        let method_map = methods.into_iter().map(|m| (m.name, m.arg_count)).collect();
        Self {
            slots: slot_map,
            methods: method_map,
            noop_fallback: false,
            calls: Rc::new(RefCell::new(VecDeque::new())),
        }
    }

    /// Enables No-op debug logging even for method names not pre-registered in `methods`.
    pub fn with_noop_fallback(mut self, enabled: bool) -> Self {
        self.noop_fallback = enabled;
        self
    }

    /// Returns a clone of all No-op calls recorded by this preview registry.
    pub fn recorded_calls(&self) -> Vec<PreviewMethodCallLog> {
        self.calls.borrow().iter().cloned().collect()
    }

    fn check_method_arity(&self, name: &str, args: &[Value]) -> Result<(), CallError> {
        if let Some(&expected) = self.methods.get(name) {
            if args.len() != expected {
                return Err(CallError::ArityMismatch {
                    method: name.to_string(),
                    expected,
                    actual: args.len(),
                });
            }
            return Ok(());
        }
        if self.noop_fallback {
            return Ok(());
        }
        Err(CallError::UnknownMethod(name.to_string()))
    }
}

impl Registry for PreviewHolderRegistry {
    fn get(&self, path: &str) -> Option<Value> {
        let trimmed = path.trim();
        if let Some((head, tail)) = trimmed.split_once('.') {
            return match &self.slots.get(head)?.kind {
                PreviewSlotKind::SubRecord { sub, .. } => sub.get(tail),
                PreviewSlotKind::Signal { sig, .. } => match sig.get() {
                    Value::Record(sub) => sub.get(tail),
                    _ => None,
                },
                PreviewSlotKind::Opaque => None,
            };
        }
        match &self.slots.get(trimmed)?.kind {
            PreviewSlotKind::Signal { sig, .. } => Some(sig.get()),
            PreviewSlotKind::SubRecord { sub, .. } => Some(Value::Record(sub.clone())),
            PreviewSlotKind::Opaque => Some(Value::Unit),
        }
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        let trimmed = path.trim();
        if let Some((head, tail)) = trimmed.split_once('.') {
            return match &self.slots.get(head)?.kind {
                PreviewSlotKind::SubRecord { sub, .. } => sub.signal(tail),
                PreviewSlotKind::Signal { sig, .. } => match sig.get() {
                    Value::Record(sub) => sub.signal(tail),
                    _ => None,
                },
                PreviewSlotKind::Opaque => None,
            };
        }
        match &self.slots.get(trimmed)?.kind {
            PreviewSlotKind::Signal { sig, .. } => Some(sig.clone()),
            PreviewSlotKind::SubRecord {
                role: FieldRole::AsyncWatch,
                sub,
            } => sub.signal("value"),
            PreviewSlotKind::SubRecord { .. } | PreviewSlotKind::Opaque => None,
        }
    }

    fn call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        let trimmed = name.trim();
        self.check_method_arity(trimmed, args)?;
        let arg_strs: Vec<String> = args.iter().map(ToString::to_string).collect();
        let formatted = format!("[preview noop] {trimmed}({})", arg_strs.join(", "));
        let mut calls = self.calls.borrow_mut();
        if calls.len() >= MAX_PREVIEW_CALL_LOGS {
            calls.pop_front();
        }
        calls.push_back(PreviewMethodCallLog {
            name: trimmed.to_string(),
            args: arg_strs,
            formatted,
        });
        Ok(Value::Unit)
    }

    fn validate_call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        self.check_method_arity(name.trim(), args)?;
        Ok(Value::Unit)
    }

    fn list_fields(&self) -> Vec<FieldMeta> {
        let mut out: Vec<FieldMeta> = self.slots.values().map(PreviewFieldSlot::meta).collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    fn list_actions(&self) -> Vec<ActionMeta> {
        let mut out: Vec<ActionMeta> = self
            .methods
            .iter()
            .map(|(name, &arg_count)| ActionMeta {
                name: name.clone(),
                arg_count,
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }
}
