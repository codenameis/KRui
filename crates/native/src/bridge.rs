//! Concrete [`RetainedTreeBridge`] adapter targeting `krui-core::ViewTree`.

use krui_core::ViewTree;
use krui_ui_types::{
    BridgeNodeId, DispatchedEvent, EventKind, EventModifiers, EventTargetId, RetainedTreeBridge,
    UiDomEventKind,
};
use std::cell::RefCell;
use std::rc::Rc;

/// Concrete [`RetainedTreeBridge`] adapter targeting `krui-core::ViewTree`.
///
/// Event listeners append into `events` rather than mutating component or tree state re-entrantly.
pub struct ViewTreeBridge<'a> {
    tree: &'a mut ViewTree,
    events: Rc<RefCell<Vec<DispatchedEvent>>>,
}

impl<'a> ViewTreeBridge<'a> {
    /// Creates a bridge over `tree` backed by the shared per-session `events` buffer.
    #[must_use]
    pub fn new(tree: &'a mut ViewTree, events: Rc<RefCell<Vec<DispatchedEvent>>>) -> Self {
        Self { tree, events }
    }
}

impl RetainedTreeBridge for ViewTreeBridge<'_> {
    fn register_scoped_stylesheet(&mut self, scope_key: &'static str, css: &str) {
        let _ = self.tree.register_scoped_stylesheet(scope_key, css);
    }

    fn set_managed_stylesheet(&mut self, slot_key: &'static str, css: &str) {
        let _ = self.tree.set_managed_stylesheet(slot_key, css);
    }

    fn remove_managed_stylesheet(&mut self, slot_key: &'static str) {
        let _ = self.tree.remove_managed_stylesheet(slot_key);
    }

    fn create_element(&mut self, parent: Option<BridgeNodeId>, tag: &'static str) -> BridgeNodeId {
        self.tree.create_html_element(parent, tag)
    }

    fn create_anchor(&mut self, parent: Option<BridgeNodeId>) -> BridgeNodeId {
        self.tree.create_anchor_node(parent)
    }

    fn place_nodes_before_anchor(
        &mut self,
        parent: Option<BridgeNodeId>,
        anchor: BridgeNodeId,
        nodes: &[BridgeNodeId],
    ) {
        self.tree.place_nodes_before_anchor(parent, anchor, nodes);
    }

    fn insert_before(
        &mut self,
        parent: Option<BridgeNodeId>,
        node: BridgeNodeId,
        reference: BridgeNodeId,
    ) {
        self.tree
            .place_nodes_before_anchor(parent, reference, &[node]);
    }

    fn unmount(&mut self, node: BridgeNodeId) {
        let _ = self.tree.unmount(node);
    }

    fn set_text(&mut self, node: BridgeNodeId, text: &str) {
        self.tree.set_static_text(node, text);
    }

    fn set_attr(&mut self, node: BridgeNodeId, name: &str, value: &str) {
        self.tree.set_node_attr(node, name, value);
    }

    fn remove_attr(&mut self, node: BridgeNodeId, name: &str) {
        self.tree.remove_node_attr(node, name);
    }

    fn set_classes(&mut self, node: BridgeNodeId, classes: &[&str]) {
        self.tree.set_element_classes(node, classes);
    }

    fn set_css_var(&mut self, node: BridgeNodeId, name: &str, value: &str) {
        self.tree.set_css_var(node, name, value);
    }

    fn set_disabled(&mut self, node: BridgeNodeId, disabled: bool) {
        self.tree.set_disabled(node, disabled);
    }

    fn set_event_listener(
        &mut self,
        node: BridgeNodeId,
        kind: UiDomEventKind,
        modifiers: EventModifiers,
        target: EventTargetId,
    ) {
        let queue = Rc::clone(&self.events);
        let push = move |ev: EventKind| {
            queue
                .borrow_mut()
                .push(DispatchedEvent { target, kind: ev })
        };
        let q = Rc::clone(&self.events);
        let push_ptr =
            move |ev: EventKind| q.borrow_mut().push(DispatchedEvent { target, kind: ev });
        match kind {
            UiDomEventKind::Click => {
                self.tree
                    .set_on_click_with_stop(node, modifiers.stop_propagation, move || {
                        push(EventKind::Click);
                    });
            }
            UiDomEventKind::Input => self
                .tree
                .set_on_input(node, move |val: String| push(EventKind::Input(val))),
            UiDomEventKind::Change => self
                .tree
                .set_on_change(node, move |val: String| push(EventKind::Change(val))),
            UiDomEventKind::KeyDown => self
                .tree
                .set_on_keydown_event(node, move |ev| push(EventKind::KeyDown(ev))),
            UiDomEventKind::KeyUp => self
                .tree
                .set_on_keyup_event(node, move |ev| push(EventKind::KeyUp(ev))),
            UiDomEventKind::Focus => self.tree.set_on_focus(node, move || push(EventKind::Focus)),
            UiDomEventKind::Blur => self.tree.set_on_blur(node, move || push(EventKind::Blur)),
            UiDomEventKind::Submit => self
                .tree
                .set_on_submit(node, move || push(EventKind::Submit)),
            UiDomEventKind::Reset => self.tree.set_on_reset(node, move || push(EventKind::Reset)),
            UiDomEventKind::PointerDown => self
                .tree
                .set_on_pointer_down_event(node, move |ev| push_ptr(EventKind::PointerDown(ev))),
            UiDomEventKind::PointerMove => self
                .tree
                .set_on_pointer_move_event(node, move |ev| push_ptr(EventKind::PointerMove(ev))),
            UiDomEventKind::PointerUp => self
                .tree
                .set_on_pointer_up_event(node, move |ev| push_ptr(EventKind::PointerUp(ev))),
            UiDomEventKind::PointerCancel => {
                self.tree.set_on_pointer_cancel_event(node, move |ev| {
                    push_ptr(EventKind::PointerCancel(ev))
                })
            }
            UiDomEventKind::DblClick => self
                .tree
                .set_on_dblclick_event(node, move |ev| push_ptr(EventKind::DblClick(ev))),
            UiDomEventKind::ContextMenu => self
                .tree
                .set_on_context_menu_event(node, move |ev| push_ptr(EventKind::ContextMenu(ev))),
            UiDomEventKind::Wheel => {
                let prevent = modifiers.prevent_default;
                self.tree.set_on_wheel_event(node, move |ev| {
                    push_ptr(EventKind::Wheel(ev));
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
        self.tree.set_canvas_draw_with_mode(node, mode, draw);
    }

    fn bind_external_texture(
        &mut self,
        node: BridgeNodeId,
        id: krui_ui_types::ExternalTextureId,
        width: u32,
        height: u32,
    ) {
        self.tree.mount_external_texture(node, id, width, height);
    }

    fn execute_node_command(&mut self, node: BridgeNodeId, cmd: krui_ui_types::NodeCommand) {
        match cmd {
            krui_ui_types::NodeCommand::Focus => {
                let _ = self.tree.set_focus_to_node(node);
            }
            krui_ui_types::NodeCommand::ScrollIntoView => {
                let _ = self.tree.scroll_into_view(node);
            }
            krui_ui_types::NodeCommand::SelectAll => {
                let _ = self.tree.select_all_node(node);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_tree_bridge_orders_anchor_nodes_queues_events_and_unmounts() {
        let mut tree = ViewTree::new();
        let events = Rc::new(RefCell::new(Vec::new()));
        let mut bridge = ViewTreeBridge::new(&mut tree, Rc::clone(&events));
        bridge.register_scoped_stylesheet(
            "bridge-test",
            ".bridge-root { display: flex; flex-direction: column; } \
             .item-b { width: 40px; height: 20px; background: #ff0000; } \
             .item-a { width: 40px; height: 20px; background: #0000ff; }",
        );

        let root = bridge.create_element(None, "div");
        bridge.set_attr(root, "id", "bridge-root");
        bridge.set_classes(root, &["bridge-root"]);
        let btn = bridge.create_element(Some(root), "button");
        bridge.set_classes(btn, &["primary"]);
        let anchor = bridge.create_anchor(Some(root));
        let item_a = bridge.create_element(Some(root), "span");
        bridge.set_classes(item_a, &["item-a"]);
        let item_b = bridge.create_element(Some(root), "span");
        bridge.set_classes(item_b, &["item-b"]);
        bridge.place_nodes_before_anchor(Some(root), anchor, &[item_b, item_a]);
        let input = bridge.create_element(Some(root), "input");

        let root_target = EventTargetId(1);
        let btn_target = EventTargetId(2);
        let input_target = EventTargetId(3);
        bridge.set_event_listener(
            root,
            UiDomEventKind::Click,
            EventModifiers::default(),
            root_target,
        );
        bridge.set_event_listener(
            btn,
            UiDomEventKind::Click,
            EventModifiers {
                stop_propagation: true,
                prevent_default: false,
            },
            btn_target,
        );
        bridge.set_event_listener(
            input,
            UiDomEventKind::Input,
            EventModifiers::default(),
            input_target,
        );

        assert!(bridge.tree.dispatch_click_node(btn));
        assert!(bridge.tree.set_focus_to_node(input));
        assert!(bridge.tree.dispatch_text_input("hello"));
        assert_eq!(
            bridge.drain_events(),
            vec![
                DispatchedEvent {
                    target: btn_target,
                    kind: EventKind::Click,
                },
                DispatchedEvent {
                    target: input_target,
                    kind: EventKind::Input("hello".into()),
                },
            ]
        );
        assert_eq!(bridge.tree.find_nodes_by_class("primary"), vec![btn]);
        assert_eq!(bridge.tree.find_by_id("bridge-root"), Some(root));
        assert_eq!(bridge.tree.node_count(), 5);
        assert_eq!(bridge.tree.retained_node_count(), 6);

        let (scene, _) = bridge.tree.build_paint_scene(320, 200);
        let find_y = |r: u8, b: u8| {
            scene.primitives.iter().find_map(|p| match p {
                krui_scene::DrawPrimitive::StyledBox {
                    rect,
                    background_color,
                    ..
                } if background_color.r == r && background_color.b == b => Some(rect.y),
                _ => None,
            })
        };
        let y_b = find_y(255, 0).expect("item-b painted");
        let y_a = find_y(0, 255).expect("item-a painted");
        assert!(
            y_b < y_a,
            "expected item_b ({y_b}) before item_a ({y_a}) via place_nodes_before_anchor"
        );

        bridge.unmount(root);
        assert_eq!(bridge.tree.find_by_id("bridge-root"), None);
        assert_eq!(bridge.tree.node_count(), 0);
        assert_eq!(bridge.tree.retained_node_count(), 0);
    }
}
