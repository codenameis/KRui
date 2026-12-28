//! Executor-neutral native composition crate connecting `ui` components to `krui-core::ViewTree`.
//!
//! Hosts [`ViewTreeBridge`] and optional [`TestHarness`] (`test-harness` feature). Host contract
//! integration (`krui-host-api` / `HostedApp`) will attach here in the next architectural step.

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

mod bridge;
#[cfg(feature = "test-harness")]
mod harness;

pub use bridge::ViewTreeBridge;
#[cfg(feature = "test-harness")]
pub use harness::TestHarness;
