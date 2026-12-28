//! # `krui-web`
//!
//! Native browser DOM + pure CSS + `<canvas>` slot backend for KRui.
//! Mounts the exact same compiled `.krui` UI fragments and reactive signals onto real browser
//! elements so OS fonts, IME composition, accessibility, smooth scrolling, and 60/120Hz animations
//! run directly inside the browser engine with zero software frame buffer copies.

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
pub mod bindings;
mod bindings_paint_layout;
#[cfg(target_arch = "wasm32")]
pub mod browser_backend;
#[cfg(target_arch = "wasm32")]
mod browser_canvas2d;
#[cfg(target_arch = "wasm32")]
mod browser_canvas2d_batch;
#[cfg(target_arch = "wasm32")]
mod browser_events;
#[cfg(target_arch = "wasm32")]
mod browser_gestures;
#[cfg(target_arch = "wasm32")]
mod browser_svg;
#[cfg(target_arch = "wasm32")]
mod browser_svg_fetch;
mod canvas_raf;
pub mod control_flow;
pub mod events;
mod for_reconcile;
pub mod mock_backend;
mod mock_dispatch;
mod retained_ops;
pub mod slots;
pub(crate) mod svg_attr_policy;
pub mod tree;
pub mod ua_css;
mod ui_bridge;

pub use backend::{DomBackend, DomEventCallback, DomEventKind, DomMutation, DomNodeId, ListenerId};
#[cfg(target_arch = "wasm32")]
pub use browser_backend::BrowserDomBackend;
pub use krui_ui_types::{CanvasFillRule, CanvasLineCap, CanvasLineJoin};
pub use mock_backend::{MockDomBackend, MockDomNode, MockImeState};
pub use tree::{WebBranchMountFn, WebDomTree, WebMount, WebViewFragment};
pub use ui_bridge::WebDomTreeBridge;

#[cfg(target_arch = "wasm32")]
fn spawn_wasm_local_future(fut: std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>) {
    wasm_bindgen_futures::spawn_local(fut);
}

/// Registers the `wasm-bindgen-futures` local future executor for `krui_signals::Resource<T>`.
#[cfg(target_arch = "wasm32")]
pub fn init_wasm_resource_spawner() {
    krui_signals::register_local_future_spawner(spawn_wasm_local_future);
}
