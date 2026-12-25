//! Concrete [`RetainedTreeBridge`] adapter targeting `krui_web::WebDomTree`.

use crate::bridge::{
    AsyncWakeBridge, BridgeNodeId, DispatchedEvent, EventKind, EventModifiers, EventTargetId,
    RetainedTreeBridge, UiDomEventKind,
};
use krui_web::{DomNodeId, WebDomTree};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Maps `krui_web::DomNodeId` onto `BridgeNodeId` using generation `0`.
#[inline]
const fn to_bridge_id(id: DomNodeId) -> BridgeNodeId {
    BridgeNodeId::new(id.0, 0)
}

/// Maps `BridgeNodeId` back onto `krui_web::DomNodeId`.
#[inline]
const fn to_dom_id(id: BridgeNodeId) -> DomNodeId {
    DomNodeId(id.index)
}

/// Concrete [`RetainedTreeBridge`] mounting `.htmlx` `Widget`/`View` trees onto `krui_web::WebDomTree`.
pub struct WebDomTreeBridge<'a> {
    tree: &'a mut WebDomTree,
    events: Rc<RefCell<Vec<DispatchedEvent>>>,
    wake: Option<Arc<dyn AsyncWakeBridge>>,
}

impl<'a> WebDomTreeBridge<'a> {
    /// Creates a bridge over `tree` backed by the shared per-session `events` buffer.
    #[must_use]
    pub fn new(tree: &'a mut WebDomTree, events: Rc<RefCell<Vec<DispatchedEvent>>>) -> Self {
        Self {
            tree,
            events,
            wake: None,
        }
    }

    /// Creates a bridge that wakes the host event loop (`AsyncWakeBridge::wake_ui`) on DOM events.
    #[must_use]
    pub fn with_wake(
        tree: &'a mut WebDomTree,
        events: Rc<RefCell<Vec<DispatchedEvent>>>,
        wake: Arc<dyn AsyncWakeBridge>,
    ) -> Self {
        Self {
            tree,
            events,
            wake: Some(wake),
        }
    }
}

fn push_and_wake(
    queue: &Rc<RefCell<Vec<DispatchedEvent>>>,
    wake: &Option<Arc<dyn AsyncWakeBridge>>,
    event: DispatchedEvent,
) {
    queue.borrow_mut().push(event);
    if let Some(w) = wake {
        w.wake_ui();
    }
}

impl RetainedTreeBridge for WebDomTreeBridge<'_> {
    fn register_scoped_stylesheet(&mut self, scope_key: &'static str, css: &str) {
        let _ = self.tree.register_scoped_stylesheet(scope_key, css);
    }

    fn create_element(&mut self, parent: Option<BridgeNodeId>, tag: &'static str) -> BridgeNodeId {
        to_bridge_id(self.tree.create_html_element(parent.map(to_dom_id), tag))
    }

    fn create_anchor(&mut self, parent: Option<BridgeNodeId>) -> BridgeNodeId {
        to_bridge_id(self.tree.create_anchor_node(parent.map(to_dom_id)))
    }

    fn place_nodes_before_anchor(
        &mut self,
        parent: Option<BridgeNodeId>,
        anchor: BridgeNodeId,
        nodes: &[BridgeNodeId],
    ) {
        let dom_nodes: Vec<DomNodeId> = nodes.iter().copied().map(to_dom_id).collect();
        self.tree.place_dom_nodes_before_anchor(
            parent.map(to_dom_id),
            to_dom_id(anchor),
            &dom_nodes,
        );
    }

    fn unmount(&mut self, node: BridgeNodeId) {
        self.tree.unmount_dom_node(to_dom_id(node));
    }

    fn set_text(&mut self, node: BridgeNodeId, text: &str) {
        self.tree.set_static_text(to_dom_id(node), text);
    }

    fn set_attr(&mut self, node: BridgeNodeId, name: &str, value: &str) {
        self.tree.set_node_attr(to_dom_id(node), name, value);
    }

    fn remove_attr(&mut self, node: BridgeNodeId, name: &str) {
        self.tree.remove_node_attr(to_dom_id(node), name);
    }

    fn set_classes(&mut self, node: BridgeNodeId, classes: &[&str]) {
        self.tree.set_element_classes(to_dom_id(node), classes);
    }

    fn set_css_var(&mut self, node: BridgeNodeId, name: &str, value: &str) {
        self.tree.set_css_var(to_dom_id(node), name, value);
    }

    fn set_disabled(&mut self, node: BridgeNodeId, disabled: bool) {
        self.tree.set_disabled(to_dom_id(node), disabled);
    }

    fn set_event_listener(
        &mut self,
        node: BridgeNodeId,
        kind: UiDomEventKind,
        modifiers: EventModifiers,
        target: EventTargetId,
    ) {
        let dom_id = to_dom_id(node);
        let notify = |ev: EventKind| {
            let queue = Rc::clone(&self.events);
            let wake = self.wake.clone();
            move || {
                push_and_wake(
                    &queue,
                    &wake,
                    DispatchedEvent {
                        target,
                        kind: ev.clone(),
                    },
                )
            }
        };
        let text = |mk: fn(String) -> EventKind| {
            let queue = Rc::clone(&self.events);
            let wake = self.wake.clone();
            move |val: String| {
                push_and_wake(
                    &queue,
                    &wake,
                    DispatchedEvent {
                        target,
                        kind: mk(val),
                    },
                )
            }
        };
        match kind {
            UiDomEventKind::Click => self.tree.set_on_click_with_stop(
                dom_id,
                modifiers.stop_propagation,
                notify(EventKind::Click),
            ),
            UiDomEventKind::Input => self.tree.set_on_input(dom_id, text(EventKind::Input)),
            UiDomEventKind::Change => self.tree.set_on_change(dom_id, text(EventKind::Change)),
            UiDomEventKind::KeyDown => self.tree.set_on_keydown(dom_id, text(EventKind::KeyDown)),
            UiDomEventKind::Focus => self.tree.set_on_focus(dom_id, notify(EventKind::Focus)),
            UiDomEventKind::Blur => self.tree.set_on_blur(dom_id, notify(EventKind::Blur)),
            UiDomEventKind::Submit => self.tree.set_on_submit(dom_id, notify(EventKind::Submit)),
            UiDomEventKind::Reset => self.tree.set_on_reset(dom_id, notify(EventKind::Reset)),
        }
    }

    fn drain_events(&mut self) -> Vec<DispatchedEvent> {
        let mut guard = self.events.borrow_mut();
        std::mem::take(&mut *guard)
    }
}
