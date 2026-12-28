//! Safe JNI + Kotlin host bridge and lifecycle controller for KRui on Android (`#![deny(unsafe_code)]`,
//! with 7 `#[no_mangle]` C-ABI export attributes in `jni_entrypoints` and zero `unsafe {}` blocks).
//!
//! Handle tables are owned by a single dedicated worker thread (`owner`) so JNI calls from any
//! Android thread (UI, Render, Binder, Input) access sessions and widget hosts safely.
//! Framebuffers are rendered offscreen into CPU `ARGB_8888` arrays for `KruiView.kt`; direct
//! `ANativeWindow` / Vulkan swapchain binding is not implemented in this crate.

#![deny(
    unsafe_code,
    unsafe_op_in_unsafe_fn,
    clippy::undocumented_unsafe_blocks,
    clippy::multiple_unsafe_ops_per_block,
    clippy::missing_safety_doc,
    clippy::cast_ptr_alignment,
    clippy::ptr_as_ptr
)]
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

mod factories;
pub mod ime_bridge;
mod input_translate;
pub mod jni_entrypoints;
mod owner;
pub mod session;
pub mod wear_host;
pub mod widget_host;

pub use factories::{
    set_android_app_factory, set_android_widget_factory, AndroidAppFactory, AndroidWidgetFactory,
};
pub use ime_bridge::{
    composing_cursor_bytes, compute_utf8_delete_surrounding, editor_action_from_android_code,
    input_kind_to_android_code, touch_phase_from_android_action, AndroidTextInputHost,
};
pub use owner::{
    create_registered_session, create_registered_widget_host, destroy_registered_session,
    destroy_registered_widget_host, register_session_with, register_widget_host_with,
    with_registered_session, with_registered_widget_host,
};
pub use session::AndroidSession;
pub use wear_host::{WearDisplayMode, WearHostConfig, WearHostState, WearRenderBackend};
pub use widget_host::{AndroidWidgetHost, WIDGET_ACTION_INCREMENT, WIDGET_ACTION_RESET};
