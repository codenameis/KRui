//! # `krui-patterns`
//!
//! Compile-time type-safe reactive architecture helpers for KRui:
//! - `#[state_holder]` (`FromAppState`, `AppStateExt`) for business/service state and `Callback<T>`.
//! - `#[component]` / `#[krui_fn]` / `#[on_frame]` for prop-isolated UI components.
//! - `ClickActionResult` for unifying inline event expressions.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod mvc;
pub mod mvvm;

pub use krui_macros::{component, krui_fn, on_frame, state_holder};
pub use krui_signals::Callback;
pub use mvc::ClickActionResult;
pub use mvvm::{AppStateExt, FromAppState};
