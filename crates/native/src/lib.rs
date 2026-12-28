//! Executor-neutral native composition crate connecting `ui` components to `krui-core::CoreApp`.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

mod app;
mod bridge;
#[cfg(feature = "test-harness")]
mod harness;

pub use app::{NativeApp, NativeAppBuilder};
pub use bridge::ViewTreeBridge;
#[cfg(feature = "test-harness")]
pub use harness::TestHarness;
