//! Write-only imperative command handle bound via `.htmlx` `ref="name"`.

use krui_ui_types::{BridgeNodeId, NodeCommand, RetainedTreeBridge};

/// Write-only handle for issuing turn-ordered imperative DOM commands (`focus`,
/// `scroll_into_view`, `select_all`) without exposing synchronous layout reads.
#[derive(Debug, Default)]
pub struct NodeRef {
    node: Option<BridgeNodeId>,
    pending: Vec<NodeCommand>,
}

impl NodeRef {
    /// Queues a focus transfer onto the referenced element after the next reconcile step.
    pub fn focus(&mut self) {
        self.pending.push(NodeCommand::Focus);
    }

    /// Queues scrolling ancestor containers so the referenced element becomes visible.
    pub fn scroll_into_view(&mut self) {
        self.pending.push(NodeCommand::ScrollIntoView);
    }

    /// Queues selecting all text inside the referenced input or selectable element.
    pub fn select_all(&mut self) {
        self.pending.push(NodeCommand::SelectAll);
    }

    /// Binds this handle to its mounted element node (`ui-macros` generated glue).
    #[doc(hidden)]
    #[inline]
    pub fn __bind(&mut self, node: BridgeNodeId) {
        self.node = Some(node);
    }

    /// Clears this handle if it still references `expected` (`ui-macros` generated glue).
    #[doc(hidden)]
    #[inline]
    pub fn __unbind(&mut self, expected: BridgeNodeId) {
        if self.node == Some(expected) {
            self.node = None;
        }
    }

    /// Always drains queued commands, executing them only while mounted (`ui-macros` glue).
    #[doc(hidden)]
    pub fn __flush_commands(&mut self, tree: &mut dyn RetainedTreeBridge) {
        let commands = std::mem::take(&mut self.pending);
        if let Some(node) = self.node {
            for cmd in commands {
                tree.execute_node_command(node, cmd);
            }
        }
    }
}
