//! Shared 4-page multi-theme showcase entrypoint used by desktop and WebAssembly hosts.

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

pub mod ui;

/// Root application context shared across desktop and WebAssembly showcase hosts.
#[derive(Debug, Default)]
pub struct ShowcaseApp;

impl ShowcaseApp {
    /// Creates a new default showcase context.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}
