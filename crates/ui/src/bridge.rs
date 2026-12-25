//! Engine bridge contracts (`RetainedTreeBridge`, `AsyncWakeBridge`) and `ViewTreeBridge`.

#[cfg(feature = "native-engine")]
use krui_core::{NodeId, ViewTree};
use std::any::Any;
#[cfg(feature = "native-engine")]
use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
#[cfg(feature = "native-engine")]
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Engine-neutral generational node handle used by [`RetainedTreeBridge`] so `web-dom` builds
/// never depend on `krui-core`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BridgeNodeId {
    pub index: u32,
    pub generation: u32,
}

impl BridgeNodeId {
    #[must_use]
    pub const fn new(index: u32, generation: u32) -> Self {
        Self { index, generation }
    }
}

#[cfg(feature = "native-engine")]
impl From<NodeId> for BridgeNodeId {
    #[inline]
    fn from(id: NodeId) -> Self {
        Self::new(id.index, id.generation)
    }
}

#[cfg(feature = "native-engine")]
impl From<BridgeNodeId> for NodeId {
    #[inline]
    fn from(id: BridgeNodeId) -> Self {
        Self::new(id.index, id.generation)
    }
}

/// Stable unique identifier assigned to each mounted component instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ComponentId(pub u64);

/// Unique listener token mapping retained DOM events back to a component handler arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EventTargetId(pub u64);

/// Normalized DOM event category accepted by [`RetainedTreeBridge::set_event_listener`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UiDomEventKind {
    Click,
    Input,
    Change,
    KeyDown,
    Focus,
    Blur,
    Submit,
    Reset,
}

/// Event registration modifiers passed alongside [`UiDomEventKind`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EventModifiers {
    pub stop_propagation: bool,
}

/// Normalized UI event payload buffered during retained-tree dispatch to avoid re-entrant borrows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventKind {
    Click,
    Input(String),
    Change(String),
    KeyDown(String),
    Focus,
    Blur,
    Submit,
    Reset,
}

/// Buffered DOM event awaiting frontend turn execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DispatchedEvent {
    pub target: EventTargetId,
    pub kind: EventKind,
}

/// Type-erased UI-thread callback executed for a completed background [`crate::Job`].
pub type JobApplyFn = Box<dyn FnOnce(&mut dyn Any) + Send>;

/// Type-erased completion envelope queued by background tasks for execution on the UI thread.
pub struct CompletedJob {
    pub owner_id: ComponentId,
    pub slot_id: u32,
    pub generation: u64,
    pub apply: JobApplyFn,
}

/// Cooperative + runtime cancellation handle owned by a [`crate::Job`].
pub struct AbortToken {
    cancelled: Arc<AtomicBool>,
    abort_fn: Option<Box<dyn FnOnce() + Send>>,
}

impl AbortToken {
    /// Creates an abort token from a shared cancellation flag and optional runtime abort hook.
    #[must_use]
    pub fn new(cancelled: Arc<AtomicBool>, abort_fn: Option<Box<dyn FnOnce() + Send>>) -> Self {
        Self {
            cancelled,
            abort_fn,
        }
    }

    /// Marks the task cancelled and triggers its underlying runtime abort hook if present.
    pub fn cancel(mut self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(abort) = self.abort_fn.take() {
            abort();
        }
    }
}

/// Runtime contract for spawning `Async<T>` work and waking an idle UI event loop on completion.
pub trait AsyncWakeBridge: Send + Sync {
    /// Spawns a future tied to `cancelled` and returns an [`AbortToken`] for immediate cancellation.
    fn spawn_task(
        &self,
        task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>,
        cancelled: Arc<AtomicBool>,
    ) -> AbortToken;

    /// Wakes the main UI event loop so queued [`CompletedJob`] callbacks run on the UI thread.
    fn wake_ui(&self);
}

/// Retained UI tree mutation contract decoupling generated component code from concrete engines.
pub trait RetainedTreeBridge {
    fn register_scoped_stylesheet(&mut self, scope_key: &'static str, css: &str);
    fn create_element(&mut self, parent: Option<BridgeNodeId>, tag: &'static str) -> BridgeNodeId;
    fn create_anchor(&mut self, parent: Option<BridgeNodeId>) -> BridgeNodeId;
    fn place_nodes_before_anchor(
        &mut self,
        parent: Option<BridgeNodeId>,
        anchor: BridgeNodeId,
        nodes: &[BridgeNodeId],
    );
    fn unmount(&mut self, node: BridgeNodeId);
    fn set_text(&mut self, node: BridgeNodeId, text: &str);
    fn set_attr(&mut self, node: BridgeNodeId, name: &str, value: &str);
    fn remove_attr(&mut self, node: BridgeNodeId, name: &str);
    fn set_classes(&mut self, node: BridgeNodeId, classes: &[&str]);
    fn set_css_var(&mut self, node: BridgeNodeId, name: &str, value: &str);
    fn set_disabled(&mut self, node: BridgeNodeId, disabled: bool);
    fn set_event_listener(
        &mut self,
        node: BridgeNodeId,
        kind: UiDomEventKind,
        modifiers: EventModifiers,
        target: EventTargetId,
    );
    fn drain_events(&mut self) -> Vec<DispatchedEvent>;
}

/// Concrete [`RetainedTreeBridge`] adapter targeting `krui-core::ViewTree`.
///
/// Event listeners append into `events` rather than mutating component or tree state re-entrantly.
#[cfg(feature = "native-engine")]
pub struct ViewTreeBridge<'a> {
    tree: &'a mut ViewTree,
    events: Rc<RefCell<Vec<DispatchedEvent>>>,
}

#[cfg(feature = "native-engine")]
impl<'a> ViewTreeBridge<'a> {
    /// Creates a bridge over `tree` backed by the shared per-session `events` buffer.
    #[must_use]
    pub fn new(tree: &'a mut ViewTree, events: Rc<RefCell<Vec<DispatchedEvent>>>) -> Self {
        Self { tree, events }
    }
}

#[cfg(feature = "native-engine")]
impl RetainedTreeBridge for ViewTreeBridge<'_> {
    fn register_scoped_stylesheet(&mut self, scope_key: &'static str, css: &str) {
        let _ = self.tree.register_scoped_stylesheet(scope_key, css);
    }

    fn create_element(&mut self, parent: Option<BridgeNodeId>, tag: &'static str) -> BridgeNodeId {
        self.tree
            .create_html_element(parent.map(Into::into), tag)
            .into()
    }

    fn create_anchor(&mut self, parent: Option<BridgeNodeId>) -> BridgeNodeId {
        self.tree.create_anchor_node(parent.map(Into::into)).into()
    }

    fn place_nodes_before_anchor(
        &mut self,
        parent: Option<BridgeNodeId>,
        anchor: BridgeNodeId,
        nodes: &[BridgeNodeId],
    ) {
        let native: Vec<NodeId> = nodes.iter().copied().map(Into::into).collect();
        self.tree
            .place_nodes_before_anchor(parent.map(Into::into), anchor.into(), &native);
    }

    fn unmount(&mut self, node: BridgeNodeId) {
        let _ = self.tree.unmount(node.into());
    }

    fn set_text(&mut self, node: BridgeNodeId, text: &str) {
        self.tree.set_static_text(node.into(), text);
    }

    fn set_attr(&mut self, node: BridgeNodeId, name: &str, value: &str) {
        self.tree.set_node_attr(node.into(), name, value);
    }

    fn remove_attr(&mut self, node: BridgeNodeId, name: &str) {
        self.tree.remove_node_attr(node.into(), name);
    }

    fn set_classes(&mut self, node: BridgeNodeId, classes: &[&str]) {
        self.tree.set_element_classes(node.into(), classes);
    }

    fn set_css_var(&mut self, node: BridgeNodeId, name: &str, value: &str) {
        self.tree.set_css_var(node.into(), name, value);
    }

    fn set_disabled(&mut self, node: BridgeNodeId, disabled: bool) {
        self.tree.set_disabled(node.into(), disabled);
    }

    fn set_event_listener(
        &mut self,
        node: BridgeNodeId,
        kind: UiDomEventKind,
        modifiers: EventModifiers,
        target: EventTargetId,
    ) {
        let node: NodeId = node.into();
        let queue = Rc::clone(&self.events);
        match kind {
            UiDomEventKind::Click => {
                self.tree
                    .set_on_click_with_stop(node, modifiers.stop_propagation, move || {
                        queue.borrow_mut().push(DispatchedEvent {
                            target,
                            kind: EventKind::Click,
                        });
                    });
            }
            UiDomEventKind::Input => self.tree.set_on_input(node, move |val: String| {
                queue.borrow_mut().push(DispatchedEvent {
                    target,
                    kind: EventKind::Input(val),
                });
            }),
            UiDomEventKind::Change => self.tree.set_on_change(node, move |val: String| {
                queue.borrow_mut().push(DispatchedEvent {
                    target,
                    kind: EventKind::Change(val),
                });
            }),
            UiDomEventKind::KeyDown => self.tree.set_on_keydown(node, move |key: String| {
                queue.borrow_mut().push(DispatchedEvent {
                    target,
                    kind: EventKind::KeyDown(key),
                });
            }),
            UiDomEventKind::Focus => self.tree.set_on_focus(node, move || {
                queue.borrow_mut().push(DispatchedEvent {
                    target,
                    kind: EventKind::Focus,
                });
            }),
            UiDomEventKind::Blur => self.tree.set_on_blur(node, move || {
                queue.borrow_mut().push(DispatchedEvent {
                    target,
                    kind: EventKind::Blur,
                });
            }),
            UiDomEventKind::Submit => self.tree.set_on_submit(node, move || {
                queue.borrow_mut().push(DispatchedEvent {
                    target,
                    kind: EventKind::Submit,
                });
            }),
            UiDomEventKind::Reset => self.tree.set_on_reset(node, move || {
                queue.borrow_mut().push(DispatchedEvent {
                    target,
                    kind: EventKind::Reset,
                });
            }),
        }
    }

    fn drain_events(&mut self) -> Vec<DispatchedEvent> {
        let mut guard = self.events.borrow_mut();
        std::mem::take(&mut *guard)
    }
}
