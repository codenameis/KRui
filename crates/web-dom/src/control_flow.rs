//! Reactive `<if>`/`<else-if>`/`<else>` control-flow reconciliation anchored at DOM comments.

use crate::backend::DomNodeId;
use crate::tree::{WebBranchMountFn, WebDomTree};
use krui_signals::{untracked, Effect, Scope};
use krui_ui_reactive::control_flow::{
    reconcile_if_branch, AnchorTarget, IfBranchHost, IfBranchState,
};
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) struct WebDomReconcileHost<'a>(pub(crate) &'a mut WebDomTree);

impl IfBranchHost for WebDomReconcileHost<'_> {
    type NodeId = DomNodeId;

    fn unmount_branch(&mut self, scope: Option<Scope>, nodes: Vec<Self::NodeId>) {
        if let Some(s) = scope {
            s.dispose();
        }
        for old_id in nodes {
            self.0.remove_subtree(old_id);
        }
    }

    fn commit_branch(
        &mut self,
        target: AnchorTarget<Self::NodeId>,
        nodes: &[Self::NodeId],
        _scope: Scope,
    ) {
        self.0
            .place_nodes_before_anchor(target.parent, target.anchor, nodes);
    }

    fn clear_branch_empty(&mut self, target: AnchorTarget<Self::NodeId>) {
        self.0.clear_anchor_mounted(target.anchor);
    }
}

impl WebDomTree {
    /// Mounts a standalone `<if>` control-flow anchor under `parent` and attaches reactive branches.
    pub fn mount_if(
        &mut self,
        parent: Option<DomNodeId>,
        branch_fn: impl Fn() -> Option<usize> + 'static,
        branches: Vec<WebBranchMountFn>,
    ) -> DomNodeId {
        let anchor = self.inner.borrow_mut().backend.create_comment("if");
        self.record_created_node(anchor, parent, false, None);
        self.inner.borrow_mut().backend.append_child(parent, anchor);
        self.attach_if_to_anchor(parent, anchor, branch_fn, branches)
    }

    /// Attaches conditional reactive branches immediately before an existing `anchor` comment node.
    pub fn attach_if_to_anchor(
        &mut self,
        parent: Option<DomNodeId>,
        anchor: DomNodeId,
        branch_fn: impl Fn() -> Option<usize> + 'static,
        branches: Vec<WebBranchMountFn>,
    ) -> DomNodeId {
        let tree = self.clone();
        let branches_rc = Rc::new(branches);
        let state = Rc::new(RefCell::new(IfBranchState::<DomNodeId>::new()));
        let cleanup_state = Rc::clone(&state);
        self.set_anchor_cleanup(anchor, move || {
            let scope = cleanup_state.borrow_mut().take_scope_for_dispose();
            if let Some(s) = scope {
                s.dispose();
            }
        });
        let parent_scope = Scope::current();
        let target = AnchorTarget::new(parent, anchor);
        let effect = Effect::new(move || {
            let next_branch = branch_fn();
            if !tree.has_node(anchor) {
                return;
            }
            untracked(|| {
                parent_scope.run(|| {
                    let mut tree_mut = tree.clone();
                    let mut host = WebDomReconcileHost(&mut tree_mut);
                    let next_entry = next_branch.and_then(|idx| {
                        branches_rc
                            .get(idx)
                            .map(|rc| (idx, move |h: &mut WebDomReconcileHost<'_>, p| rc(h.0, p)))
                    });
                    reconcile_if_branch(
                        &mut host,
                        target,
                        &state,
                        next_entry.as_ref().map(|(idx, f)| (*idx, f)),
                    );
                });
            });
        });
        self.track_node_effect(anchor, effect);
        anchor
    }
}
