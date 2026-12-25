//! Shared `.htmlx` + `Widget`/`View` showcase components and pure-CSS benchmark services
//! used by both desktop (`krui-showcase`) and WebAssembly (`krui-showcase-wasm`) entrypoints.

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

pub mod stress_bench;
pub mod ui;

use crate::stress_bench::{LocalStressBenchService, StressBenchService};
use crate::ui::pages::main_page::{ControlItem, ItemService};
use ::ui::{Async, Provide, Use};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

/// In-memory demo item service producing numbered control items asynchronously.
pub struct RemoteItemService {
    next_id: AtomicU64,
}

impl RemoteItemService {
    /// Creates a new item service starting at ID 1.
    #[must_use]
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
        }
    }
}

impl Default for RemoteItemService {
    fn default() -> Self {
        Self::new()
    }
}

impl ItemService for RemoteItemService {
    fn fetch_next_item(&self) -> Async<Result<ControlItem, String>> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        Async::new(async move {
            Ok(ControlItem {
                id,
                title: format!("사용자 컨트롤 #{id}"),
                message: format!("{id}번 컨트롤을 눌러 출력된 메시지입니다."),
            })
        })
    }
}

/// Root dependency-injection context shared across desktop and WebAssembly showcase hosts.
pub struct ShowcaseApp {
    items: Use<dyn ItemService>,
    stress: Use<dyn StressBenchService>,
}

impl ShowcaseApp {
    /// Builds the default showcase service graph.
    #[must_use]
    pub fn new() -> Self {
        Self {
            items: Use::from_arc(Arc::new(RemoteItemService::new())),
            stress: Use::from_arc(Arc::new(LocalStressBenchService)),
        }
    }
}

impl Default for ShowcaseApp {
    fn default() -> Self {
        Self::new()
    }
}

impl Provide<dyn ItemService> for ShowcaseApp {
    fn provide(&self) -> Use<dyn ItemService> {
        self.items.clone()
    }
}

impl Provide<dyn StressBenchService> for ShowcaseApp {
    fn provide(&self) -> Use<dyn StressBenchService> {
        self.stress.clone()
    }
}
