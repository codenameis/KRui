//! # `krui-core`
//!
//! Platform-agnostic core of KRui (`ViewTree`, layout integration, pointer/keyboard/IME event
//! dispatch, accessibility tree updates, and `PaintScene` assembly).
//!
//! Has **zero dependencies on `winit` or `wgpu`** so game engines, VR hosts, and mobile shells
//! can embed KRui directly by feeding input events and consuming `PaintScene`.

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

mod app_widget;
mod core_app;
mod core_widget_app;
mod view_tree;

pub use app_widget::collect_widget_hotspots;
pub use core_app::CoreApp;
pub use core_widget_app::{CoreWidgetApp, WIDGET_ACTION_INCREMENT, WIDGET_ACTION_RESET};
pub use view_tree::{
    BranchMountFn, CARET_RIGHT_MARGIN, DirectiveContext, ElementAttrs, ElementHandle,
    ElementRoleFlags, FocusOrigin, HoveredCursorKind, ImeState, Navigator, RouteEntryMeta, Router,
    RouterOutlet, TOUCH_SLOP_PX, TextEditSnapshot, ViewFragment, ViewTree, caret_rect,
    create_router, key_name_for_keydown, route_key, route_key_with_repeat, use_navigator,
};
