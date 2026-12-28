//! Backend-neutral declarative `.htmlx` + `#[derive(Widget)]` / `#[derive(View)]` frontend crate.
//!
//! Connects unidirectional `Prop`/`Emit`/`Use`/`Job` components to any [`RetainedTreeBridge`]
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
mod ports;
mod runtime;
mod runtime_handle;

pub use bridge::{
    AbortToken, AsyncWakeBridge, BridgeNodeId, CompletedJob, ComponentId, DispatchedEvent,
    EventKind, EventModifiers, EventTargetId, JobApplyFn, NodeId, RetainedTreeBridge,
    UiDomEventKind,
};
pub use component::{assert_widget_node, ComponentInstance, IntoHtmlAttr, ViewRoot, WidgetNode};
#[cfg(feature = "test-harness")]
pub use harness::ManualAsyncBridge;
pub use ports::{Async, CancelFlag, Emit, Job, Prop, Provide, Use};
pub use runtime::{NonQuiescentCommitPolicy, TurnFlushError, TurnFlushOutcome, UiTurnDriver};
pub use runtime_handle::RuntimeHandle;
pub use ui_macros::{View, Widget};

/// Internal runtime namespace reserved strictly for `ui-macros` generated code.
#[doc(hidden)]
pub mod __private {
    pub use crate::bridge::{
        BridgeNodeId, CompletedJob, ComponentId, DispatchedEvent, EventKind, EventModifiers,
        EventTargetId, NodeId, RetainedTreeBridge, UiDomEventKind,
    };
    pub use crate::component::{
        __port_token, assert_widget_node, merge_class_lists, ComponentInstance, IntoHtmlAttr,
        PortAccessToken, ViewRoot, WidgetNode,
    };
    pub use crate::keyed_list::{AnyListKey, KeyedListEntry, KeyedListOps, KeyedListState};
    pub use crate::ports::{Emit, Job, Prop, Provide, Use};
    pub use crate::runtime_handle::RuntimeHandle;
}
