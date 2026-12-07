//! Preview-only helper constructors wrapping plain-`impl` methods in [`MethodOverlayRegistry`]
//! for pure-`.krui` live preview parity (`#[cfg(all(feature = "preview", debug_assertions, not(target_arch = "wasm32")))]`).

use krui::__private::ui_types::MethodOverlayRegistry;
use krui::{ActionMeta, CallError, Registry, RegistryRef, TryFromRegistryValue, Value};
use std::rc::Rc;

/// Builds a [`MethodOverlayRegistry`] wrapping `state` with arity-validated action dispatch.
pub(in crate::features) fn overlay_methods<S: Registry + Clone + 'static>(
    state: S,
    specs: &[(&'static str, usize)],
    dispatch: impl Fn(&S, &str, &[Value]) -> Option<Result<Value, CallError>> + 'static,
) -> RegistryRef {
    let actions: Vec<ActionMeta> = specs
        .iter()
        .map(|(name, arg_count)| ActionMeta {
            name: (*name).to_string(),
            arg_count: *arg_count,
        })
        .collect();
    let specs_owned: Vec<(&'static str, usize)> = specs.to_vec();
    let st_call = state.clone();
    let overlay = MethodOverlayRegistry::new(
        Rc::new(state),
        actions,
        move |name, args| dispatch(&st_call, name, args),
        move |name, args| {
            let (_, expected) = specs_owned.iter().find(|(n, _)| *n == name)?;
            if args.len() != *expected {
                return Some(Err(CallError::ArityMismatch {
                    method: name.to_string(),
                    expected: *expected,
                    actual: args.len(),
                }));
            }
            Some(Ok(Value::Unit))
        },
    );
    Rc::new(overlay)
}

/// Validates a zero-argument action call.
pub(in crate::features) fn expect_unit(name: &str, args: &[Value]) -> Result<(), CallError> {
    if !args.is_empty() {
        return Err(CallError::ArityMismatch {
            method: name.to_string(),
            expected: 0,
            actual: args.len(),
        });
    }
    Ok(())
}

/// Validates and extracts one typed argument from a live preview call.
pub(in crate::features) fn expect_arg<T: TryFromRegistryValue>(
    name: &str,
    args: &[Value],
) -> Result<T, CallError> {
    if args.len() != 1 {
        return Err(CallError::ArityMismatch {
            method: name.to_string(),
            expected: 1,
            actual: args.len(),
        });
    }
    T::try_from_registry_value(&args[0]).ok_or_else(|| CallError::TypeMismatch {
        method: name.to_string(),
        arg_index: 0,
        expected: std::any::type_name::<T>(),
        actual: format!("{:?}", args[0]),
    })
}
