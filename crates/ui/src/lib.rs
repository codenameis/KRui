//! Backend-neutral declarative `.htmlx` + `#[derive(Widget)]` / `#[derive(View)]` frontend crate.
//!
//! Connects unidirectional `Prop`/`Emit`/`Use`/`Job` components to any [`krui_ui_types::RetainedTreeBridge`]
//! implementation without depending on concrete engine, windowing, or async runtime crates.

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

mod bridge;
mod component;
#[cfg(any(feature = "test-harness", test))]
mod harness;
mod keyed_list;
mod node_ref;
mod ports;
mod runtime;
mod runtime_handle;
mod stylesheet_slot;

pub use bridge::{AbortToken, AsyncWakeBridge, CompletedJob, ComponentId, JobApplyFn};
pub use component::{
    ComponentInstance, IntoHtmlAttr, RootViewHasNoEmit, SlotAnchor, ViewRoot, WidgetNode,
    assert_widget_node,
};
#[cfg(feature = "test-harness")]
pub use harness::ManualAsyncBridge;
pub use node_ref::NodeRef;
pub use ports::{Async, CancelFlag, Emit, Job, Prop, Provide, Use};
pub use runtime::{
    NonQuiescentCommitPolicy, TurnFlushError, TurnFlushOutcome, UiTurnDriver,
    reset_turn_diff_visits, turn_diff_visits,
};
pub use runtime_handle::RuntimeHandle;
pub use stylesheet_slot::{DefaultStylesheet, NoDefaultStylesheet, StylesheetSlot};
pub use ui_macros::{View, Widget};

/// Internal runtime namespace reserved strictly for `ui-macros` generated code.
#[doc(hidden)]
pub mod __private {
    pub use crate::bridge::{CompletedJob, ComponentId};
    pub use crate::component::{
        __port_token, AutoBindCheckedSlot, AutoBindFallback, AutoBindValueSlot, ComponentInstance,
        IntoHtmlAttr, KeyStringEvent, OneArgEvent, PortAccessToken, RootViewHasNoEmit, SlotAnchor,
        StaticElSpec, UiEventDispatch, ViewRoot, WidgetNode, ZeroArgEvent, assert_widget_node,
        dispatch_event_handler, merge_class_lists, mount_component_classes, mount_static_el,
        push_dyn_classes, sync_attr, sync_bind_checked, sync_bind_value, sync_classes_with,
        sync_css_var, sync_disabled, sync_element_classes, sync_root_external_classes, sync_text,
    };
    pub use crate::keyed_list::{AnyListKey, KeyedListEntry, KeyedListOps, KeyedListState};
    pub use crate::ports::{Emit, Job, Prop, Provide, StaticStrPropTarget, Use};
    pub use crate::runtime::__record_turn_diff_visit;
    pub use crate::runtime_handle::RuntimeHandle;
    pub use krui_ui_types::{
        BridgeNodeId, CanvasDraw, CanvasRedrawMode, DispatchedEvent, EventKind, EventModifiers,
        EventTargetId, ExternalTextureId, KeyEvent, NodeCommand, NodeId, PointerEvent, RedrawToken,
        RetainedTreeBridge, UiDomEventKind, WheelEvent,
    };
}
