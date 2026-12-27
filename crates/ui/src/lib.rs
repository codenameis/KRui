//! Declarative `.htmlx` + `#[derive(Widget)]` / `#[derive(View)]` frontend crate.
//!
//! Connects unidirectional `Prop`/`Emit`/`Use`/`Job` components to the preserved `krui-core`
//! retained `ViewTree` and optional `krui-winit` desktop event loop.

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
#[cfg(feature = "desktop")]
mod desktop;
mod harness;
mod keyed_list;
mod ports;
mod runtime;
mod runtime_handle;
#[cfg(feature = "web-dom")]
mod web_bridge;

#[cfg(feature = "native-engine")]
pub use bridge::ViewTreeBridge;
pub use bridge::{
    AbortToken, AsyncWakeBridge, BridgeNodeId, CompletedJob, ComponentId, DispatchedEvent,
    EventKind, EventModifiers, EventTargetId, JobApplyFn, RetainedTreeBridge, UiDomEventKind,
};
pub use component::{assert_widget_node, ComponentInstance, IntoHtmlAttr, ViewRoot, WidgetNode};
#[cfg(feature = "desktop")]
pub use desktop::{launch, launch_with_title, run_headless, try_launch_with_title};
pub use harness::ManualAsyncBridge;
#[cfg(feature = "native-engine")]
pub use harness::TestHarness;
pub use ports::{Async, CancelFlag, Emit, Job, Prop, Provide, Use};
pub use runtime::{NonQuiescentCommitPolicy, TurnFlushError, TurnFlushOutcome, UiTurnDriver};
pub use runtime_handle::RuntimeHandle;
pub use ui_macros::{View, Widget};
#[cfg(feature = "web-dom")]
pub use web_bridge::WebDomTreeBridge;

/// Internal runtime namespace reserved strictly for `ui-macros` generated code.
#[doc(hidden)]
pub mod __private {
    pub use crate::bridge::{
        BridgeNodeId, CompletedJob, ComponentId, DispatchedEvent, EventKind, EventModifiers,
        EventTargetId, RetainedTreeBridge, UiDomEventKind,
    };
    pub use crate::component::{
        __port_token, assert_widget_node, merge_class_lists, ComponentInstance, IntoHtmlAttr,
        PortAccessToken, ViewRoot, WidgetNode,
    };
    pub use crate::keyed_list::{AnyListKey, KeyedListEntry, KeyedListOps, KeyedListState};
    pub use crate::ports::{Emit, Job, Prop, Provide, Use};
    pub use crate::runtime_handle::RuntimeHandle;
    #[cfg(feature = "native-engine")]
    pub use krui_core::NodeId;
}
