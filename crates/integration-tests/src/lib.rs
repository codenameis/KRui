//! Workspace integration-test support crate (`publish = false`).
//!
//! Hosts `.htmlx` compile-fail guards, end-to-end `krui_native::TestHarness` tests, and pure engine tests
//! outside the root `krui` crate so `wasm32` `web-dom` dependency graphs stay clean.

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

use std::path::{Path, PathBuf};

/// Returns the KRui workspace root directory (`crates/integration-tests/../..`).
pub fn workspace_root() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .map_or_else(|| manifest_dir.to_path_buf(), Path::to_path_buf)
}
