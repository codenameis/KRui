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
mod hot_path_counters;
mod view_tree;

pub use app_widget::collect_widget_hotspots;
pub use core_app::CoreApp;
pub use core_widget_app::{CoreWidgetApp, WIDGET_ACTION_INCREMENT, WIDGET_ACTION_RESET};
pub use hot_path_counters::{
    CoreHotPathSnapshot, core_hot_path_counters, reset_core_hot_path_counters,
};
pub use view_tree::dom::inspect::NodeInspectSnapshot;
pub use view_tree::{
    BranchMountFn, CARET_RIGHT_MARGIN, ColdPriority, ColdQueueStats, ElementAttrs,
    ElementRoleFlags, FocusOrigin, HoveredCursorKind, ImeState, TOUCH_SLOP_PX, TextEditSnapshot,
    ViewFragment, ViewTree, caret_rect, key_name_for_keydown, route_key, route_key_with_repeat,
};
