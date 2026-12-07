//! Legacy state-holder dependency extraction helpers (`FromAppState`, `AppStateExt`).
//!
//! New Slim `#[state_holder]` types prefer explicit constructor injection (`State::new(service)`)
//! and `use_service` inside feature assembly entry points (`features/*/mod.rs`).

use krui_ui_types::AllowFromAppState;

/// Compile-time sub-state extraction trait (modeled after `axum::extract::FromRef`).
///
/// Allows a `#[state_holder]` or sub-service to extract its required dependencies from a
/// strongly-typed application state struct (`AppState`) with **100% compile-time verification**
/// and zero `dyn Any`.
pub trait FromAppState<T> {
    /// Extracts or constructs `Self` from the strongly-typed application state `app_state`.
    fn from_app_state(app_state: &T) -> Self;
}

impl<T: Clone> FromAppState<T> for T {
    fn from_app_state(app_state: &T) -> Self {
        app_state.clone()
    }
}

/// Extension helper on any strongly-typed `AppState` struct to construct `#[state_holder]`
/// services with compile-time type safety while keeping `#[component]` isolated via `AllowFromAppState`.
pub trait AppStateExt {
    /// Constructs a `#[state_holder]` or extracts a sub-service `VM` whose dependencies are
    /// satisfied at compile time by `Self`.
    fn build<VM: FromAppState<Self> + AllowFromAppState>(&self) -> VM
    where
        Self: Sized,
    {
        VM::from_app_state(self)
    }
}

impl<S> AppStateExt for S {}
