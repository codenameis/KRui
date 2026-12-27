//! # `krui-assets`
//!
//! Host-side [`AssetLoader`] implementations kept outside Sans-IO `krui-core`:
//! - [`FsAssetLoader`] & [`CompositeAssetLoader`] (non-`wasm32`)
//! - [`HttpAssetLoader`] (`http` feature, non-`wasm32`)
//! - [`validate_external_file_path`] (non-`wasm32`)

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

#[cfg(not(target_arch = "wasm32"))]
mod fs_loader;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
mod http;

#[cfg(not(target_arch = "wasm32"))]
pub use fs_loader::{
    validate_external_file_path, CompositeAssetLoader, FsAssetLoader, DEFAULT_MAX_LOCAL_ASSET_BYTES,
};
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use http::HttpAssetLoader;
pub use krui_ui_types::{is_data_uri, is_remote_url, AssetLoader};
