//! Concrete [`RetainedTreeBridge`] adapter targeting [`WebDomTree`].

use crate::{DomNodeId, WebDomTree};
use krui_ui_types::{
    BridgeNodeId, DispatchedEvent, EventKind, EventModifiers, EventTargetId, RetainedTreeBridge,
    UiDomEventKind, UiWaker,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

#[inline]
const fn to_bridge_id(id: DomNodeId) -> BridgeNodeId {
    BridgeNodeId::new(id.0, 0)
}

#[inline]
const fn to_dom_id(id: BridgeNodeId) -> DomNodeId {
    DomNodeId(id.index)
}

/// Concrete [`RetainedTreeBridge`] mounting declarative frontend trees onto [`WebDomTree`].
pub struct WebDomTreeBridge<'a> {
    tree: &'a mut WebDomTree,
    events: Rc<RefCell<Vec<DispatchedEvent>>>,
    waker: Option<Arc<dyn UiWaker>>,
}

impl<'a> WebDomTreeBridge<'a> {
    /// Creates a bridge over `tree` backed by the shared per-session `events` buffer.
    #[must_use]
    pub fn new(tree: &'a mut WebDomTree, events: Rc<RefCell<Vec<DispatchedEvent>>>) -> Self {
        Self {
            tree,
            events,
            waker: None,
        }
    }

    /// Creates a bridge that wakes the host event loop (`UiWaker::wake`) on DOM events.
    #[must_use]
    pub fn with_waker(
        tree: &'a mut WebDomTree,
        events: Rc<RefCell<Vec<DispatchedEvent>>>,
        waker: Arc<dyn UiWaker>,
    ) -> Self {
        Self {
            tree,
            events,
            waker: Some(waker),
        }
    }
}

struct BridgeEmitter {
    queue: Rc<RefCell<Vec<DispatchedEvent>>>,
    waker: Option<Arc<dyn UiWaker>>,
    alive: Rc<std::cell::Cell<bool>>,
    target: EventTargetId,
}

impl BridgeEmitter {
    fn emit(&self, kind: EventKind) {
        push_and_wake(
            &self.queue,
            &self.waker,
            &self.alive,
            DispatchedEvent {
                target: self.target,
                kind,
            },
        );
    }

    fn cloned(&self) -> Self {
        Self {
            queue: Rc::clone(&self.queue),
            waker: self.waker.clone(),
            alive: Rc::clone(&self.alive),
            target: self.target,
        }
    }

    fn notify(&self, kind: EventKind) -> impl Fn() + 'static {
        let me = self.cloned();
        move || me.emit(kind.clone())
    }

    fn text(&self, mk: fn(String) -> EventKind) -> impl Fn(String) + 'static {
        let me = self.cloned();
        move |val| me.emit(mk(val))
    }

    fn key(
        &self,
        mk: fn(krui_ui_types::KeyEvent) -> EventKind,
    ) -> impl Fn(krui_ui_types::KeyEvent) + 'static {
        let me = self.cloned();
        move |ev| me.emit(mk(ev))
    }

    fn ptr(
        &self,
        mk: fn(krui_ui_types::PointerEvent) -> EventKind,
    ) -> impl Fn(krui_ui_types::PointerEvent) + 'static {
        let me = self.cloned();
        move |ev| me.emit(mk(ev))
    }
}

fn push_and_wake(
    queue: &Rc<RefCell<Vec<DispatchedEvent>>>,
    waker: &Option<Arc<dyn UiWaker>>,
    alive: &std::cell::Cell<bool>,
    event: DispatchedEvent,
) {
    if !alive.get() {
        return;
    }
    queue.borrow_mut().push(event);
    if let Some(w) = waker {
        w.wake();
    }
}

impl RetainedTreeBridge for WebDomTreeBridge<'_> {
    fn register_scoped_stylesheet(&mut self, scope_key: &'static str, css: &str) {
        let _ = self.tree.register_scoped_stylesheet(scope_key, css);
    }

    fn set_managed_stylesheet(&mut self, slot_key: &'static str, css: &str) {
        self.tree.set_managed_stylesheet(slot_key, css);
    }

    fn remove_managed_stylesheet(&mut self, slot_key: &'static str) {
        self.tree.remove_managed_stylesheet(slot_key);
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

    fn insert_before(
        &mut self,
        parent: Option<BridgeNodeId>,
        node: BridgeNodeId,
        reference: BridgeNodeId,
    ) {
        let _ = self.tree.insert_node_in_tree(
            parent.map(to_dom_id),
            to_dom_id(node),
            Some(to_dom_id(reference)),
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
        let alive = self
            .tree
            .inner
            .borrow()
            .nodes
            .get(&dom_id)
            .map(|m| Rc::clone(&m.alive))
            .unwrap_or_else(|| Rc::new(std::cell::Cell::new(false)));
        let emitter = BridgeEmitter {
            queue: Rc::clone(&self.events),
            waker: self.waker.clone(),
            alive,
            target,
        };
        match kind {
            UiDomEventKind::Click => self.tree.set_on_click_with_stop(
                dom_id,
                modifiers.stop_propagation,
                emitter.notify(EventKind::Click),
            ),
            UiDomEventKind::Input => self
                .tree
                .set_on_input(dom_id, emitter.text(EventKind::Input)),
            UiDomEventKind::Change => self
                .tree
                .set_on_change(dom_id, emitter.text(EventKind::Change)),
            UiDomEventKind::KeyDown => self
                .tree
                .set_on_keydown_event(dom_id, emitter.key(EventKind::KeyDown)),
            UiDomEventKind::KeyUp => self
                .tree
                .set_on_keyup_event(dom_id, emitter.key(EventKind::KeyUp)),
            UiDomEventKind::Focus => self
                .tree
                .set_on_focus(dom_id, emitter.notify(EventKind::Focus)),
            UiDomEventKind::Blur => self
                .tree
                .set_on_blur(dom_id, emitter.notify(EventKind::Blur)),
            UiDomEventKind::Submit => self
                .tree
                .set_on_submit(dom_id, emitter.notify(EventKind::Submit)),
            UiDomEventKind::Reset => self
                .tree
                .set_on_reset(dom_id, emitter.notify(EventKind::Reset)),
            UiDomEventKind::PointerDown => self
                .tree
                .set_on_pointer_down(dom_id, emitter.ptr(EventKind::PointerDown)),
            UiDomEventKind::PointerMove => self
                .tree
                .set_on_pointer_move(dom_id, emitter.ptr(EventKind::PointerMove)),
            UiDomEventKind::PointerUp => self
                .tree
                .set_on_pointer_up(dom_id, emitter.ptr(EventKind::PointerUp)),
            UiDomEventKind::PointerCancel => self
                .tree
                .set_on_pointer_cancel(dom_id, emitter.ptr(EventKind::PointerCancel)),
            UiDomEventKind::DblClick => self
                .tree
                .set_on_dblclick(dom_id, emitter.ptr(EventKind::DblClick)),
            UiDomEventKind::ContextMenu => self.tree.set_on_context_menu_with_prevent(
                dom_id,
                modifiers.prevent_default,
                emitter.ptr(EventKind::ContextMenu),
            ),
            UiDomEventKind::Wheel => {
                let prevent = modifiers.prevent_default;
                self.tree.set_on_wheel(dom_id, move |ev| {
                    emitter.emit(EventKind::Wheel(ev));
                    prevent
                });
            }
        }
    }

    fn drain_events(&mut self) -> Vec<DispatchedEvent> {
        let mut guard = self.events.borrow_mut();
        std::mem::take(&mut *guard)
    }

    fn bind_canvas(
        &mut self,
        node: BridgeNodeId,
        mode: krui_ui_types::CanvasRedrawMode,
        draw: krui_ui_types::CanvasDraw,
    ) {
        self.tree
            .set_canvas_draw_with_mode(to_dom_id(node), mode, draw);
    }

    fn instantiate_static(
        &mut self,
        parent: Option<BridgeNodeId>,
        template_id: &'static str,
    ) -> Option<BridgeNodeId> {
        self.tree
            .instantiate_static(parent.map(to_dom_id), template_id)
            .map(to_bridge_id)
    }

    fn execute_node_command(&mut self, node: BridgeNodeId, cmd: krui_ui_types::NodeCommand) {
        let dom_id = to_dom_id(node);
        self.tree
            .run_backend_unborrowed(|backend| backend.execute_node_command(dom_id, cmd));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MockDomBackend;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct CountingWaker(AtomicU64);

    impl UiWaker for CountingWaker {
        fn wake(&self) {
            self.0.fetch_add(1, Ordering::AcqRel);
        }
    }

    #[test]
    fn web_dom_bridge_queues_events_wakes_and_cleans_up_listeners() {
        let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
        let events = Rc::new(RefCell::new(Vec::new()));
        let waker = Arc::new(CountingWaker(AtomicU64::new(0)));
        let mut bridge = WebDomTreeBridge::with_waker(&mut tree, Rc::clone(&events), waker.clone());

        let root = bridge.create_element(None, "div");
        let btn = bridge.create_element(Some(root), "button");
        bridge.set_attr(btn, "id", "action");
        let anchor = bridge.create_anchor(Some(root));
        let item_a = bridge.create_element(Some(root), "span");
        let item_b = bridge.create_element(Some(root), "span");
        bridge.place_nodes_before_anchor(Some(root), anchor, &[item_b, item_a]);
        let target = EventTargetId(7);
        bridge.set_event_listener(
            btn,
            UiDomEventKind::Click,
            EventModifiers::default(),
            target,
        );

        let btn_dom = bridge.tree.with_backend_ref(|b| {
            let mock = b
                .as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend");
            assert_eq!(
                mock.children_of(to_dom_id(root)),
                vec![
                    to_dom_id(btn),
                    to_dom_id(item_b),
                    to_dom_id(item_a),
                    to_dom_id(anchor)
                ]
            );
            mock.find_by_html_id("action").expect("action button")
        });
        bridge.tree.with_backend_mut(|b| {
            let mock = b
                .as_any_mut()
                .and_then(|a| a.downcast_mut::<MockDomBackend>())
                .expect("MockDomBackend");
            mock.dispatch_click(btn_dom);
        });

        assert_eq!(waker.0.load(Ordering::Acquire), 1);
        assert_eq!(
            bridge.drain_events(),
            vec![DispatchedEvent {
                target,
                kind: EventKind::Click,
            }]
        );

        bridge.unmount(root);
        let active_listeners = bridge.tree.with_backend_ref(|b| {
            b.as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend")
                .active_listener_count()
        });
        assert_eq!(active_listeners, 0);
    }
}
