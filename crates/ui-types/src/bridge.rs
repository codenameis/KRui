//! Engine-neutral retained node identifiers, event types, and [`RetainedTreeBridge`] contract.

/// Generational identifier for a retained node inside `ViewTree`.
///
/// Accessing a `ViewTree` with a stale `NodeId` (whose slot was unmounted or replaced)
/// safely returns `None` or is ignored without panicking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId {
    pub index: u32,
    pub generation: u32,
}

impl NodeId {
    /// Creates a new `NodeId` from `index` and `generation`.
    #[must_use]
    pub const fn new(index: u32, generation: u32) -> Self {
        Self { index, generation }
    }
}

/// Engine-neutral node handle alias used by [`RetainedTreeBridge`].
pub type BridgeNodeId = NodeId;

/// Offset added to `NodeId` indices when generating `accesskit` node IDs (`1` is reserved for root window).
pub const A11Y_ID_OFFSET: u64 = 10;

/// Strongly-typed wrapper around an `accesskit` 64-bit node identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct A11yId(pub u64);

impl From<NodeId> for A11yId {
    fn from(node_id: NodeId) -> Self {
        let high = (node_id.generation as u64) << 32;
        let low = (node_id.index as u64) + A11Y_ID_OFFSET;
        Self(high | low)
    }
}

impl TryFrom<A11yId> for NodeId {
    type Error = ();

    fn try_from(a11y_id: A11yId) -> Result<Self, Self::Error> {
        let generation = (a11y_id.0 >> 32) as u32;
        let low = a11y_id.0 & 0xFFFF_FFFF;
        if low >= A11Y_ID_OFFSET {
            Ok(Self {
                index: (low - A11Y_ID_OFFSET) as u32,
                generation,
            })
        } else {
            Err(())
        }
    }
}

impl TryFrom<u64> for NodeId {
    type Error = ();

    fn try_from(raw_ak_id: u64) -> Result<Self, Self::Error> {
        Self::try_from(A11yId(raw_ak_id))
    }
}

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
    KeyUp,
    Focus,
    Blur,
    Submit,
    Reset,
    PointerDown,
    PointerMove,
    PointerUp,
    PointerCancel,
    Wheel,
    DblClick,
    ContextMenu,
}

/// Event registration modifiers passed alongside [`UiDomEventKind`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EventModifiers {
    pub stop_propagation: bool,
    pub prevent_default: bool,
}

/// Normalized UI event payload buffered during retained-tree dispatch to avoid re-entrant borrows.
#[derive(Clone, Debug, PartialEq)]
pub enum EventKind {
    Click,
    Input(String),
    Change(String),
    KeyDown(crate::KeyEvent),
    KeyUp(crate::KeyEvent),
    Focus,
    Blur,
    Submit,
    Reset,
    PointerDown(crate::PointerEvent),
    PointerMove(crate::PointerEvent),
    PointerUp(crate::PointerEvent),
    PointerCancel(crate::PointerEvent),
    DblClick(crate::PointerEvent),
    ContextMenu(crate::PointerEvent),
    Wheel(crate::WheelEvent),
}

/// Buffered DOM event awaiting frontend turn execution.
#[derive(Clone, Debug, PartialEq)]
pub struct DispatchedEvent {
    pub target: EventTargetId,
    pub kind: EventKind,
}

/// Imperative command queued via `ui::NodeRef` and executed after turn reconciliation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeCommand {
    Focus,
    ScrollIntoView,
    SelectAll,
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
    /// Moves or inserts a single `node` immediately before `reference` (`W2` minimal DOM moves).
    fn insert_before(
        &mut self,
        parent: Option<BridgeNodeId>,
        node: BridgeNodeId,
        reference: BridgeNodeId,
    ) {
        self.place_nodes_before_anchor(parent, reference, &[node]);
    }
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

    /// Binds a 2D `<canvas>` drawing callback and redraw policy onto `node` (`I5`).
    fn bind_canvas(
        &mut self,
        _node: BridgeNodeId,
        _mode: crate::CanvasRedrawMode,
        _draw: crate::CanvasDraw,
    ) {
    }

    /// Binds a host-owned external GPU texture slot onto `node` (`I5`).
    fn bind_external_texture(
        &mut self,
        _node: BridgeNodeId,
        _id: crate::ExternalTextureId,
        _width: u32,
        _height: u32,
    ) {
    }

    /// Registers or replaces a runtime-managed stylesheet identified by `slot_key`.
    fn set_managed_stylesheet(&mut self, _slot_key: &'static str, _css: &str) {}

    /// Removes a runtime-managed stylesheet previously installed under `slot_key`.
    fn remove_managed_stylesheet(&mut self, _slot_key: &'static str) {}

    /// Executes a turn-deferred imperative command queued through `ui::NodeRef`.
    fn execute_node_command(&mut self, _node: BridgeNodeId, _cmd: NodeCommand) {}

    /// Clones a pre-registered static template subtree under `parent` if supported (`I5` / `W6`).
    fn instantiate_static(
        &mut self,
        _parent: Option<BridgeNodeId>,
        _template_id: &'static str,
    ) -> Option<BridgeNodeId> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_id_a11y_id_round_trips_and_rejects_reserved_ids() {
        let id = NodeId::new(42, 7);
        let a11y_id = A11yId::from(id);
        assert_eq!(a11y_id.0, (7_u64 << 32) | (42 + A11Y_ID_OFFSET));
        assert_eq!(NodeId::try_from(a11y_id), Ok(id));
        assert_eq!(NodeId::try_from(a11y_id.0), Ok(id));

        assert_eq!(NodeId::try_from(0_u64), Err(()));
        assert_eq!(NodeId::try_from(1_u64), Err(()));
        assert_eq!(NodeId::try_from(A11Y_ID_OFFSET - 1), Err(()));
        assert_eq!(NodeId::try_from(A11Y_ID_OFFSET), Ok(NodeId::new(0, 0)));
    }
}
