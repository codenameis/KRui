//! Developer CLI library powering `krui serve --panel` for VS Code `.htmlx` Live Preview.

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

pub mod args;
pub mod lsp_json;
pub mod lsp_server;
pub mod panel_bridge;
pub mod panel_codec;
pub mod panel_json;
pub mod panel_studio;
pub mod panel_studio_json;
