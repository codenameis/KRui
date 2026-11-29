//! Workspace integration-test support crate (`publish = false`).
//!
//! Keeps native-only `[dev-dependencies]` (`krui-cli`, `krui-compiler`, `krui-preview`,
//! `krui-engine-host`, `syn`) out of the root `krui` crate so `wasm32` `web-dom` dependency
//! graphs stay strictly clean.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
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

/// Returns the `crates/integration-tests` crate directory containing `tests/fixtures/`.
pub fn integration_tests_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}
