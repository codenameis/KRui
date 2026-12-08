//! Plain-`impl` hot-patch method overlay (`MethodOverlayRegistry`) for live preview reloads.

use super::{ActionMeta, CallError, DynSignal, FieldMeta, Registry, RegistryRef, Value};
use std::rc::Rc;

type OverlayDispatchFn = Rc<dyn Fn(&str, &[Value]) -> Option<Result<Value, CallError>>>;

/// Wraps an existing [`RegistryRef`] with plain-`impl` methods scanned at macro expansion time so
/// hot-patch reloads can bind to previously unreferenced `pub fn(&self, ...)` methods.
pub struct MethodOverlayRegistry {
    base: RegistryRef,
    actions: Vec<ActionMeta>,
    dispatch: OverlayDispatchFn,
    validate: OverlayDispatchFn,
}

impl MethodOverlayRegistry {
    /// Creates a new overlay wrapping `base` with scanned `actions`, `dispatch`, and `validate`.
    pub fn new(
        base: RegistryRef,
        actions: Vec<ActionMeta>,
        dispatch: impl Fn(&str, &[Value]) -> Option<Result<Value, CallError>> + 'static,
        validate: impl Fn(&str, &[Value]) -> Option<Result<Value, CallError>> + 'static,
    ) -> Self {
        Self {
            base,
            actions,
            dispatch: Rc::new(dispatch),
            validate: Rc::new(validate),
        }
    }
}

impl Registry for MethodOverlayRegistry {
    fn get(&self, path: &str) -> Option<Value> {
        self.base.get(path)
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        self.base.signal(path)
    }

    fn list_fields(&self) -> Vec<FieldMeta> {
        self.base.list_fields()
    }

    fn set_field_value(&self, path: &str, value: Value) -> Result<(), CallError> {
        self.base.set_field_value(path, value)
    }

    fn list_actions(&self) -> Vec<ActionMeta> {
        let mut out = self.actions.clone();
        for act in self.base.list_actions() {
            if !out.iter().any(|existing| existing.name == act.name) {
                out.push(act);
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    fn primary_value(&self) -> Option<Value> {
        self.base.primary_value()
    }

    fn call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        let trimmed = name.trim();
        if let Some((head, tail)) = trimmed.split_once('.') {
            if let Some(Value::Record(sub)) = self.base.get(head) {
                return sub.call(tail, args);
            }
        }
        if let Some(res) = (self.dispatch)(trimmed, args) {
            return res;
        }
        self.base.call(trimmed, args)
    }

    fn validate_call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        let trimmed = name.trim();
        if let Some((head, tail)) = trimmed.split_once('.') {
            if let Some(Value::Record(sub)) = self.base.get(head) {
                return sub.validate_call(tail, args);
            }
        }
        if let Some(res) = (self.validate)(trimmed, args) {
            return res;
        }
        self.base.validate_call(trimmed, args)
    }
}
