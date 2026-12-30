//! # `krui-web`
//!
//! Browser DOM + pure CSS + `<canvas>` slot backend for KRui.
//! Mounts compiled `.htmlx` UI trees onto real browser elements so OS fonts, IME composition,
//! accessibility, smooth scrolling, and compositor animations run directly inside the browser
//! engine with zero software frame buffer copies and zero `krui-signals` / `krui-ui-reactive` deps.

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

pub mod backend;
pub mod batched_backend;
pub mod bindings;
#[cfg(target_arch = "wasm32")]
pub mod browser_backend;
#[cfg(target_arch = "wasm32")]
mod browser_canvas2d;
#[cfg(target_arch = "wasm32")]
mod browser_events;
#[cfg(target_arch = "wasm32")]
pub mod browser_launch;
#[cfg(target_arch = "wasm32")]
mod browser_svg;
#[cfg(target_arch = "wasm32")]
mod browser_svg_fetch;
mod canvas_raf;
pub mod canvas_stream;
pub mod events;
pub mod mock_backend;
mod mock_dispatch;
mod retained_ops;
pub(crate) mod svg_attr_policy;
pub mod tree;
pub mod ua_css;
mod ui_bridge;

pub use backend::{DomBackend, DomEventCallback, DomEventKind, DomMutation, DomNodeId, ListenerId};
pub use batched_backend::{BatchedDomBackend, StringInternTable};
#[cfg(target_arch = "wasm32")]
pub use browser_backend::BrowserDomBackend;
pub use mock_backend::{MockDomBackend, MockDomNode, MockImeState};
pub use tree::StaticTemplateSpec;
pub use tree::WebDomTree;
pub use ui_bridge::WebDomTreeBridge;
